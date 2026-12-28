mod actions;
mod advisor;
mod config;
mod ollama;
mod state;
mod tools;
mod web;
mod win32;

use advisor::AdvisorSession;
use anyhow::{bail, Context, Result};
use clap::Parser;
use config::{Config, ConsoleKey, ExecutionMode};
use ollama::{looks_like_vision_model, OllamaClient};
use state::GameState;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(
    name = "ck3-ai-agent",
    about = "Agent IA hors-ligne (Ollama) en Rust pour discuter stratégie et agir sur Crusader Kings III (solo)."
)]
struct Cli {
    /// URL locale d'Ollama.
    #[arg(long, default_value = "http://127.0.0.1:11434")]
    ollama_url: String,

    /// Modèle Ollama (si absent, sélection automatique du meilleur modèle installé).
    #[arg(short, long)]
    model: Option<String>,

    /// Modèle vision optionnel pour analyser les captures d'écran (ex: llava, qwen2.5vl).
    #[arg(long)]
    vision_model: Option<String>,

    /// Dossier utilisateur Crusader Kings III (auto-détecté sinon).
    #[arg(long)]
    ck3_dir: Option<PathBuf>,

    /// Mode d'exécution : confirm | auto | dry-run
    #[arg(long, default_value = "confirm")]
    mode: String,

    /// Touche de console debug CK3 : azerty | qwerty | oem5 | f12
    #[arg(long, default_value = "azerty")]
    console_key: String,

    /// Nombre max d'appels d'outils enchaînés par tour.
    #[arg(long, default_value_t = 6)]
    max_tool_steps: usize,

    /// Température de génération Ollama.
    #[arg(long, default_value_t = 0.4)]
    temperature: f32,

    /// Taille de contexte Ollama (num_ctx).
    #[arg(long, default_value_t = 8192)]
    num_ctx: u32,

    /// Envoie une seule question puis quitte.
    #[arg(long)]
    oneshot: Option<String>,

    /// Lance un diagnostic (Ollama, dossier CK3, fenêtre, sauvegarde) puis quitte.
    #[arg(long)]
    check: bool,

    /// Installe le mod compagnon `ck3_ai_bridge` dans `<CK3_DIR>/mod/` puis quitte.
    #[arg(long)]
    install_mod: bool,

    /// Lance l'interface web locale dans le navigateur via http://127.0.0.1:<port>/.
    #[arg(long)]
    web: bool,

    /// Port de l'interface web (bind loopback uniquement).
    #[arg(long, default_value_t = 3030)]
    web_port: u16,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let execution_mode = ExecutionMode::from_str_lossy(&cli.mode)
        .with_context(|| format!("Mode invalide '{}' (attendu: confirm, auto, dry-run)", cli.mode))?;
    let console_key = ConsoleKey::from_str_lossy(&cli.console_key).with_context(|| {
        format!(
            "Touche console invalide '{}' (attendu: azerty, qwerty, oem5, f12)",
            cli.console_key
        )
    })?;

    let ck3_dir = Config::detect_ck3_dir(cli.ck3_dir);
    let data_dir = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".ck3_ai_data");

    let mut config = Config {
        ollama_url: cli.ollama_url,
        model: cli.model.unwrap_or_default(),
        vision_model: cli.vision_model,
        ck3_dir,
        execution_mode,
        console_key,
        max_tool_steps: cli.max_tool_steps.clamp(1, 20),
        temperature: cli.temperature,
        num_ctx: cli.num_ctx,
        data_dir,
    };

    if cli.install_mod {
        install_companion_mod(&config)?;
        return Ok(());
    }

    let client = OllamaClient::new(&config.ollama_url)?;

    if cli.check {
        run_diagnostics(&client, &config).await;
        return Ok(());
    }

    // Détection automatique du modèle Ollama local.
    let installed_models = match client.list_models().await {
        Ok(list) => list,
        Err(e) => {
            eprintln!("[Attention] {e}");
            Vec::new()
        }
    };

    if config.model.is_empty() {
        config.model = pick_default_model(&installed_models)
            .unwrap_or_else(|| "qwen2.5:14b".to_string());
    }
    if config.vision_model.is_none() {
        config.vision_model = installed_models
            .iter()
            .find(|m| looks_like_vision_model(&m.name))
            .map(|m| m.name.clone());
    }

    let state = GameState::collect(&config);
    let mut session = AdvisorSession::new(&state);

    if cli.web {
        let session = AdvisorSession::new(&state);
        let runtime = tokio::runtime::Handle::current();
        return tokio::task::spawn_blocking(move || {
            web::serve(config, client, session, cli.web_port, runtime)
        })
        .await
        .context("Le serveur web s'est arrêté anormalement")?;
    }

    if let Some(question) = cli.oneshot {
        let reply = session.send_turn(&client, &config, &question, None).await?;
        println!("{reply}");
        return Ok(());
    }

    print_banner(&config, &installed_models.len(), &state);

    loop {
        print!("\nToi > ");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            break;
        }
        let input = line.trim();
        if input.is_empty() {
            continue;
        }

        if input.starts_with('/') {
            match handle_slash_command(input, &client, &mut config, &mut session).await {
                Ok(should_quit) => {
                    if should_quit {
                        println!("À bientôt, mon souverain !");
                        break;
                    }
                }
                Err(e) => eprintln!("[Erreur commande] {e}"),
            }
            continue;
        }

        print!("[Réflexion avec {}...]", config.model);
        let _ = io::stdout().flush();
        match session.send_turn(&client, &config, input, None).await {
            Ok(reply) => {
                println!("\r[IA] {reply}");
            }
            Err(e) => {
                eprintln!("\n[Erreur Ollama] {e}");
            }
        }
    }

    Ok(())
}

fn pick_default_model(models: &[ollama::OllamaModelInfo]) -> Option<String> {
    let preferred = [
        "qwen3",
        "qwen2.5",
        "llama3.1",
        "llama3.2",
        "mistral-nemo",
        "mistral",
        "gemma3",
        "gemma2",
        "deepseek",
    ];
    for pref in preferred {
        if let Some(found) = models
            .iter()
            .find(|m| m.name.to_ascii_lowercase().contains(pref))
        {
            return Some(found.name.clone());
        }
    }
    models.first().map(|m| m.name.clone())
}

fn print_banner(config: &Config, model_count: &usize, state: &GameState) {
    let win_status = match win32::find_ck3_window() {
        Some((_, t)) => format!("trouvée ({t})"),
        None => "non détectée (lance CK3)".to_string(),
    };
    println!("============================================================");
    println!("  CK3 AI Agent (Rust + Ollama hors-ligne) — Partie Solo");
    println!("============================================================");
    println!("  Modèle Ollama : {} ({model_count} installé(s))", config.model);
    if let Some(vm) = &config.vision_model {
        println!("  Modèle Vision : {vm}");
    }
    println!("  Mode actions  : {}", config.execution_mode.as_label());
    println!("  Touche console: {}", config.console_key.as_label());
    println!("  Dossier CK3   : {} (existe: {})", config.ck3_dir.display(), config.ck3_dir_exists());
    println!("  Fenêtre CK3   : {win_status}");
    println!(
        "  Télémétrie    : live={} | save={}",
        if state.live.is_some() { "OK" } else { "absente" },
        if state.save.is_some() { "OK" } else { "absente" }
    );
    println!("  Tape /aide pour les commandes, /quit pour quitter.");
    println!("============================================================");
}

async fn run_diagnostics(client: &OllamaClient, config: &Config) {
    println!("=== DIAGNOSTIC CK3 AI AGENT ===");
    println!("Dossier CK3 : {} (existe={})", config.ck3_dir.display(), config.ck3_dir_exists());
    println!("Dossier saves : {} (existe={})", config.saves_dir().display(), config.saves_dir().exists());
    println!("debug.log : {} (existe={})", config.debug_log_path().display(), config.debug_log_path().exists());
    match win32::find_ck3_window() {
        Some((_, t)) => println!("Fenêtre CK3 : DÉTECTÉE -> '{t}'"),
        None => println!("Fenêtre CK3 : non trouvée"),
    }
    match client.list_models().await {
        Ok(models) => {
            println!("Ollama ({}) : OK — {} modèle(s) :", client.base_url(), models.len());
            for m in models {
                println!("  - {}", m.name);
            }
        }
        Err(e) => println!("Ollama ({}) : ERREUR -> {e}", client.base_url()),
    }
    let state = GameState::collect(config);
    println!("\n{}", state.to_prompt_summary());
}

async fn handle_slash_command(
    input: &str,
    client: &OllamaClient,
    config: &mut Config,
    session: &mut AdvisorSession,
) -> Result<bool> {
    let mut parts = input.splitn(2, ' ');
    let cmd = parts.next().unwrap_or("").to_ascii_lowercase();
    let arg = parts.next().unwrap_or("").trim();

    match cmd.as_str() {
        "/quit" | "/exit" | "/q" => return Ok(true),
        "/aide" | "/help" => {
            println!("Commandes disponibles :");
            println!("  /etat | /state                 Recharger et afficher l'état de la partie");
            println!("  /export                        Exécuter l'export live via le mod + console debug");
            println!("  /scan                          Capturer l'écran CK3 et demander une analyse");
            println!("  /models                        Lister les modèles Ollama locaux");
            println!("  /model <nom>                   Changer de modèle Ollama");
            println!("  /mode <confirm|auto|dry-run>   Changer le mode d'action sur CK3");
            println!("  /console <azerty|qwerty|oem5|f12> Configurer la touche de console debug");
            println!("  /install-mod                   Installer le mod compagnon ck3_ai_bridge");
            println!("  /audit                         Afficher les 10 dernières actions");
            println!("  /reset                         Réinitialiser la conversation");
            println!("  /quit                          Quitter");
        }
        "/etat" | "/state" => {
            let st = GameState::collect(config);
            println!("{}", st.to_prompt_summary());
            session.refresh_system_state(&st);
        }
        "/export" => {
            let res = actions::trigger_state_export(config)?;
            println!("{}", res.message);
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            let st = GameState::collect(config);
            session.refresh_system_state(&st);
            println!("{}", st.to_prompt_summary());
        }
        "/scan" => {
            let Some((hwnd, title)) = win32::find_ck3_window() else {
                println!("Fenêtre Crusader Kings III introuvable.");
                return Ok(false);
            };
            let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
            let path = config.screenshots_dir().join(format!("ck3_{ts}.png"));
            let (w, h, b64) = win32::capture_window_png(hwnd, &path)?;
            println!("Capture '{title}' ({w}x{h}) -> {}", path.display());
            if looks_like_vision_model(&config.model) {
                let reply = session
                    .send_turn(
                        client,
                        config,
                        "Analyse cette capture d'écran de CK3 et dis-moi les meilleures décisions à prendre.",
                        Some(b64),
                    )
                    .await?;
                println!("\n[IA] {reply}");
            } else {
                println!(
                    "Modèle courant '{}' non-vision. Utilise `/model <modèle-vision>` (ex: llava, qwen2.5vl) ou --vision-model.",
                    config.model
                );
            }
        }
        "/models" => {
            let models = client.list_models().await?;
            println!("Modèles Ollama disponibles sur {} :", client.base_url());
            for m in models {
                let mark = if m.name == config.model { " (actif)" } else { "" };
                let gb = m.size as f64 / (1024.0 * 1024.0 * 1024.0);
                println!("  - {} [{gb:.1} Go]{mark}", m.name);
            }
        }
        "/model" => {
            if arg.is_empty() {
                println!("Modèle actuel : {}", config.model);
            } else {
                config.model = arg.to_string();
                session.use_native_tools = true;
                println!("Modèle changé -> {}", config.model);
            }
        }
        "/mode" => {
            if let Some(m) = ExecutionMode::from_str_lossy(arg) {
                config.execution_mode = m;
                println!("Mode d'exécution -> {}", m.as_label());
            } else {
                println!(
                    "Mode actuel : {} (choix : confirm | auto | dry-run)",
                    config.execution_mode.as_label()
                );
            }
        }
        "/console" => {
            if let Some(k) = ConsoleKey::from_str_lossy(arg) {
                config.console_key = k;
                println!("Touche console -> {}", k.as_label());
            } else {
                println!(
                    "Touche console actuelle : {} (choix : azerty | qwerty | oem5 | f12)",
                    config.console_key.as_label()
                );
            }
        }
        "/install-mod" => install_companion_mod(config)?,
        "/audit" => {
            let p = config.audit_log_path();
            if p.exists() {
                let txt = fs::read_to_string(&p)?;
                let lines: Vec<&str> = txt.lines().collect();
                let start = lines.len().saturating_sub(10);
                println!("Dernières actions ({}) :", p.display());
                for l in &lines[start..] {
                    println!("  {l}");
                }
            } else {
                println!("Aucune action enregistrée pour le moment.");
            }
        }
        "/reset" => {
            let st = GameState::collect(config);
            *session = AdvisorSession::new(&st);
            println!("Conversation réinitialisée avec l'état actuel de la partie.");
        }
        _ => println!("Commande inconnue '{cmd}'. Tape /aide."),
    }

    Ok(false)
}

fn install_companion_mod(config: &Config) -> Result<()> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let candidates = [
        std::env::current_dir().unwrap_or_default().join("ck3_mod"),
        exe_dir
            .as_ref()
            .map(|d| d.join("ck3_mod"))
            .unwrap_or_default(),
        exe_dir
            .as_ref()
            .and_then(|d| d.parent().and_then(|p| p.parent()).map(|r| r.join("ck3_mod")))
            .unwrap_or_default(),
    ];

    let Some(src_root) = candidates.iter().find(|p| p.join("ck3_ai_bridge.mod").exists()) else {
        bail!("Dossier source `ck3_mod/` introuvable. Lance la commande depuis la racine du projet.");
    };

    let mods_dir = config.mods_dir();
    fs::create_dir_all(&mods_dir)
        .with_context(|| format!("Impossible de créer {}", mods_dir.display()))?;

    let dst_mod_file = mods_dir.join("ck3_ai_bridge.mod");
    let dst_mod_dir = mods_dir.join("ck3_ai_bridge");

    fs::copy(src_root.join("ck3_ai_bridge.mod"), &dst_mod_file)?;
    copy_dir_recursive(&src_root.join("ck3_ai_bridge"), &dst_mod_dir)?;

    println!("Mod compagnon installé dans :");
    println!("  - {}", dst_mod_file.display());
    println!("  - {}", dst_mod_dir.display());
    println!("Active 'CK3 AI Bridge' dans le launcher Paradox et ajoute `-debug_mode` aux options de lancement.");
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}
