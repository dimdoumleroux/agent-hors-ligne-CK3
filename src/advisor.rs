use crate::config::Config;
use crate::ollama::{
    extract_fallback_action_blocks, looks_like_vision_model, ChatMessage, ChatOptions, ChatRequest,
    OllamaClient,
};
use crate::state::GameState;
use crate::tools::{dispatch_tool, tool_definitions};
use anyhow::Result;

pub fn build_system_prompt(state: &GameState, use_fallback_blocks: bool) -> String {
    let mut prompt = format!(
        r#"Tu es un grand conseiller stratégique expert de **Crusader Kings III** (partie solo), fonctionnant 100% hors-ligne via Ollama.
Tu parles toujours en français clair, concis, tactique et collaboratif.

Ton double rôle :
1. **Discuter stratégie** avec le joueur pour maximiser ses chances de victoire : économie du domaine, succession (partition/primogéniture), gestion des vassaux et factions, alliances matrimoniales, guerres (casus belli, terrain, hommes d'armes, siège), stress, réformes culturelles/religieuses et intrigues.
2. **Agir directement sur le jeu** lorsque c'est utile ou demandé par le joueur grâce à tes outils :
   - Lire l'état réel (`inspect_game_state`, `trigger_state_export`),
   - Observer l'écran (`capture_game_screen`),
   - Contrôler le jeu (`toggle_pause`, `set_game_speed`, `open_panel`, `send_key`, `click_screen`),
   - Exécuter des scripts Paradox en solo via `-debug_mode` (`run_ck3_script`).

Règles importantes :
- Appuie tes conseils sur l'état RÉEL ci-dessous. N'invente jamais de chiffres (or, troupes, guerres) s'ils ne sont pas dans les données lues ; propose sinon de rafraîchir (`/state`, `/export`) ou demande au joueur.
- Explique brièvement le *pourquoi* d'une action avant d'exécuter un outil qui modifie la partie.
- Ne modifie pas la partie de façon abusive (triche or/prestige) sauf si le joueur te le demande explicitement.
- Privilégie la discussion avec des options claires (Option A / Option B + recommandation) et des actions concrètes.

{}
"#,
        state.to_prompt_summary()
    );

    if use_fallback_blocks {
        prompt.push_str(
            r#"
Note : Ton modèle n'utilise pas les tool-calls natifs. Pour proposer une action directe sur CK3, insère un bloc :
```ck3-action
{"tool": "open_panel", "arguments": {"panel": "military"}}
```
"#,
        );
    }

    prompt
}

pub struct AdvisorSession {
    pub history: Vec<ChatMessage>,
    pub use_native_tools: bool,
}

impl AdvisorSession {
    pub fn new(state: &GameState) -> Self {
        Self {
            history: vec![ChatMessage::system(build_system_prompt(state, false))],
            use_native_tools: true,
        }
    }

    pub fn refresh_system_state(&mut self, state: &GameState) {
        let sys = ChatMessage::system(build_system_prompt(state, !self.use_native_tools));
        if let Some(first) = self.history.first_mut() {
            if first.role == "system" {
                *first = sys;
                return;
            }
        }
        self.history.insert(0, sys);
    }

    /// Garde un historique borné (system + derniers messages) pour éviter de saturer le contexte local.
    fn trim_history(&mut self, max_messages: usize) {
        if self.history.len() > max_messages + 1 {
            let excess = self.history.len() - (max_messages + 1);
            self.history.drain(1..1 + excess);
        }
    }

    pub async fn send_turn(
        &mut self,
        client: &OllamaClient,
        config: &Config,
        user_text: &str,
        attached_image_b64: Option<String>,
    ) -> Result<String> {
        let user_msg = if let Some(b64) = attached_image_b64 {
            ChatMessage::user_with_image(user_text, b64)
        } else {
            ChatMessage::user(user_text)
        };
        self.history.push(user_msg);
        self.trim_history(24);

        let tools = tool_definitions();
        let mut last_reply = String::new();

        for step in 0..config.max_tool_steps {
            let req = ChatRequest {
                model: config.model.clone(),
                messages: self.history.clone(),
                stream: false,
                tools: if self.use_native_tools {
                    Some(tools.clone())
                } else {
                    None
                },
                options: Some(ChatOptions {
                    temperature: config.temperature,
                    num_ctx: config.num_ctx,
                }),
            };

            let resp = match client.chat(&req).await {
                Ok(r) => r,
                Err(e) if self.use_native_tools && OllamaClient::is_tools_unsupported_error(&e.to_string()) => {
                    eprintln!(
                        "[Info] Le modèle `{}` ne gère pas le tool-calling natif : bascule en mode blocs `ck3-action`.",
                        config.model
                    );
                    self.use_native_tools = false;
                    let state = GameState::collect(config);
                    self.refresh_system_state(&state);
                    continue;
                }
                Err(e) => return Err(e),
            };

            let msg = resp.message;
            let native_calls = msg.tool_calls.clone().unwrap_or_default();

            if !native_calls.is_empty() {
                if !msg.content.trim().is_empty() {
                    println!("\n[IA] {}\n", msg.content.trim());
                }
                self.history
                    .push(ChatMessage::assistant(msg.content.clone(), Some(native_calls.clone())));

                for tc in native_calls {
                    let name = tc.function.name.clone();
                    let args = tc.function.parsed_args();
                    println!("[Outil -> {name}]");
                    let exec = dispatch_tool(config, &name, &args)?;
                    println!("  -> {}", exec.content.lines().next().unwrap_or("OK"));
                    self.history.push(ChatMessage::tool(exec.content));

                    // Si une capture a été faite et que le modèle courant gère la vision, on l'attache.
                    if let Some(b64) = exec.captured_image_b64 {
                        if looks_like_vision_model(&config.model) {
                            self.history.push(ChatMessage::user_with_image(
                                "Voici la capture d'écran de CK3 demandée. Analyse ce qui est visible à l'écran.",
                                b64,
                            ));
                        } else if let Some(vm) = &config.vision_model {
                            let analysis = analyze_image_with_vision_model(client, vm, b64).await?;
                            self.history.push(ChatMessage::user(format!(
                                "[Analyse visuelle par {vm}]\n{analysis}"
                            )));
                        }
                    }
                }
                if step + 1 == config.max_tool_steps {
                    last_reply = "Limite d'enchaînement d'outils atteinte pour ce tour.".to_string();
                }
                continue;
            }

            // Fallback : blocs ```ck3-action {...} ``` pour les modèles sans tool-calling natif.
            let fallback_calls = if !self.use_native_tools {
                extract_fallback_action_blocks(&msg.content)
            } else {
                Vec::new()
            };

            if !fallback_calls.is_empty() {
                println!("\n[IA] {}\n", msg.content.trim());
                self.history
                    .push(ChatMessage::assistant(msg.content.clone(), None));
                let mut summaries = Vec::new();
                for (name, args) in fallback_calls {
                    println!("[Outil fallback -> {name}]");
                    let exec = dispatch_tool(config, &name, &args)?;
                    println!("  -> {}", exec.content.lines().next().unwrap_or("OK"));
                    summaries.push(format!("- {name}: {}", exec.content));
                }
                self.history.push(ChatMessage::user(format!(
                    "Résultat des actions demandées :\n{}",
                    summaries.join("\n")
                )));
                continue;
            }

            last_reply = msg.content.clone();
            self.history.push(ChatMessage::assistant(msg.content, None));
            break;
        }

        Ok(last_reply)
    }
}

async fn analyze_image_with_vision_model(
    client: &OllamaClient,
    vision_model: &str,
    b64_png: String,
) -> Result<String> {
    let req = ChatRequest {
        model: vision_model.to_string(),
        messages: vec![
            ChatMessage::system(
                "Tu décris factuellement une capture d'écran de Crusader Kings III en français (ressources en haut, événements ou fenêtres ouvertes, guerres, alertes, boutons importants).",
            ),
            ChatMessage::user_with_image(
                "Que vois-tu sur cet écran de CK3 ? Donne les informations clés utiles pour décider.",
                b64_png,
            ),
        ],
        stream: false,
        tools: None,
        options: Some(ChatOptions {
            temperature: 0.2,
            num_ctx: 4096,
        }),
    };
    let resp = client.chat(&req).await?;
    Ok(resp.message.content)
}
