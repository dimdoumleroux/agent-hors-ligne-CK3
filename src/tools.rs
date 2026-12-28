use crate::actions;
use crate::config::{Config, ExecutionMode};
use crate::state::GameState;
use crate::win32;
use anyhow::{bail, Result};
use chrono::Local;
use serde_json::{json, Value};
use std::io::{self, Write};

pub struct ToolExecution {
    pub content: String,
    pub captured_image_b64: Option<String>,
}

/// Retourne la liste des outils au format JSON Schema compatible Ollama `/api/chat`.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({"type":"function","function":{"name":"inspect_game_state","description":"Relit l'état actuel de la partie CK3 depuis logs/debug.log (mod ck3_ai_bridge) et la dernière sauvegarde .ck3.","parameters":{"type":"object","properties":{},"required":[]}}}),
        json!({"type":"function","function":{"name":"trigger_state_export","description":"Déclenche l'export immédiat de la télémétrie live via le mod ck3_ai_bridge et la console debug CK3 (-debug_mode).","parameters":{"type":"object","properties":{},"required":[]}}}),
        json!({"type":"function","function":{"name":"capture_game_screen","description":"Prend une capture d'écran de la fenêtre Crusader Kings III pour observer l'interface actuelle.","parameters":{"type":"object","properties":{},"required":[]}}}),
        json!({"type":"function","function":{"name":"toggle_pause","description":"Met le jeu en pause ou relance le temps en envoyant Espace à la fenêtre CK3.","parameters":{"type":"object","properties":{},"required":[]}}}),
        json!({"type":"function","function":{"name":"set_game_speed","description":"Ajuste la vitesse du jeu Crusader Kings III.","parameters":{"type":"object","properties":{"direction":{"type":"string","enum":["faster","slower"],"description":"faster pour accélérer, slower pour ralentir."},"steps":{"type":"integer","minimum":1,"maximum":5,"description":"Nombre de crans (1 à 5)."}},"required":["direction"]}}}),
        json!({"type":"function","function":{"name":"open_panel","description":"Ouvre un panneau d'interface CK3 via son raccourci clavier.","parameters":{"type":"object","properties":{"panel":{"type":"string","enum":["character","realm","military","council","court","intrigue","factions","decisions","culture","faith"],"description":"Nom du panneau CK3 à ouvrir."}},"required":["panel"]}}}),
        json!({"type":"function","function":{"name":"send_key","description":"Envoie une touche clavier ou un raccourci à la fenêtre CK3 (ex: escape, space, enter, c, f3).","parameters":{"type":"object","properties":{"key":{"type":"string","description":"Nom de la touche."},"reason":{"type":"string","description":"Courte explication de l'action."}},"required":["key"]}}}),
        json!({"type":"function","function":{"name":"click_screen","description":"Clique dans la fenêtre CK3 aux coordonnées normalisées (0.0 à 1.0).","parameters":{"type":"object","properties":{"x":{"type":"number","minimum":0,"maximum":1,"description":"Abscisse normalisée 0.0 (gauche) à 1.0 (droite)."},"y":{"type":"number","minimum":0,"maximum":1,"description":"Ordonnée normalisée 0.0 (haut) à 1.0 (bas)."},"right_click":{"type":"boolean","description":"true pour clic droit, false pour clic gauche."},"reason":{"type":"string","description":"Pourquoi cliquer ici."}},"required":["x","y"]}}}),
        json!({"type":"function","function":{"name":"run_ck3_script","description":"Écrit un script d'effets Paradox dans run/ck3_ai_action.txt et l'exécute via la console debug CK3 (-debug_mode). À réserver aux parties solo sur demande ou validation du joueur.","parameters":{"type":"object","properties":{"script":{"type":"string","description":"Effets Paradox valides."},"reason":{"type":"string","description":"Explication stratégique claire de cet effet."}},"required":["script","reason"]}}}),
        json!({"type":"function","function":{"name":"propose_plan","description":"Présente un plan stratégique structuré au joueur sans modifier le jeu.","parameters":{"type":"object","properties":{"goal":{"type":"string","description":"Objectif principal."},"steps":{"type":"array","items":{"type":"string"},"description":"Étapes concrètes recommandées."},"risks":{"type":"string","description":"Principaux risques à surveiller."}},"required":["goal","steps"]}}}),
    ]
}

fn is_mutating_tool(name: &str) -> bool {
    !matches!(name, "inspect_game_state" | "capture_game_screen" | "propose_plan")
}

fn ask_user_confirmation(prompt: &str) -> bool {
    print!("\n[CONFIRMATION] {prompt}\nExécuter sur CK3 ? [o/N] : ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "o" | "oui" | "y" | "yes")
}

fn required_string<'a>(args: &'a Value, field: &str, max_len: usize) -> Result<&'a str> {
    let value = args.get(field).and_then(Value::as_str).map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("Argument '{field}' requis et doit être une chaîne non vide."))?;
    if value.len() > max_len {
        bail!("Argument '{field}' dépasse la taille maximale de {max_len} octets.");
    }
    Ok(value)
}

fn validate_tool_args(name: &str, args: &Value) -> Result<()> {
    if !args.is_object() {
        bail!("Les arguments de l'outil '{name}' doivent être un objet JSON.");
    }
    match name {
        "inspect_game_state" | "trigger_state_export" | "capture_game_screen" | "toggle_pause" => {}
        "set_game_speed" => {
            let direction = required_string(args, "direction", 16)?;
            if !matches!(direction, "faster" | "slower") {
                bail!("Direction invalide '{direction}' (valeurs permises : faster, slower).");
            }
            if let Some(steps) = args.get("steps") {
                let steps = steps.as_u64().ok_or_else(|| anyhow::anyhow!("'steps' doit être un entier positif."))?;
                if !(1..=5).contains(&steps) {
                    bail!("'steps' doit être compris entre 1 et 5.");
                }
            }
        }
        "open_panel" => {
            let panel = required_string(args, "panel", 32)?;
            if !["character", "realm", "military", "council", "court", "intrigue", "factions", "decisions", "culture", "faith"].contains(&panel) {
                bail!("Panneau CK3 non pris en charge : '{panel}'.");
            }
        }
        "send_key" => {
            let key = required_string(args, "key", 32)?;
            if args.get("reason").is_some() {
                required_string(args, "reason", 256)?;
            }
            if !["escape", "space", "enter", "tab", "c", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "plus", "minus", "up", "down", "left", "right", "home", "end", "pageup", "pagedown"].contains(&key.to_ascii_lowercase().as_str()) {
                bail!("Touche non autorisée : '{key}'.");
            }
        }
        "click_screen" => {
            for field in ["x", "y"] {
                let value = args.get(field).and_then(Value::as_f64)
                    .ok_or_else(|| anyhow::anyhow!("'{field}' doit être un nombre fini entre 0 et 1."))?;
                if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                    bail!("'{field}' doit être compris entre 0 et 1.");
                }
            }
            if let Some(right) = args.get("right_click") {
                if !right.is_boolean() { bail!("'right_click' doit être un booléen."); }
            }
            if args.get("reason").is_some() { required_string(args, "reason", 256)?; }
        }
        "run_ck3_script" => {
            let script = required_string(args, "script", 32_000)?;
            actions::validate_paradox_script(script)?;
            required_string(args, "reason", 512)?;
        }
        "propose_plan" => {
            required_string(args, "goal", 512)?;
            let steps = args.get("steps").and_then(Value::as_array)
                .ok_or_else(|| anyhow::anyhow!("'steps' doit être une liste de chaînes."))?;
            if steps.is_empty() || steps.len() > 20 || steps.iter().any(|step| step.as_str().is_none_or(|s| s.trim().is_empty() || s.len() > 512)) {
                bail!("'steps' doit contenir de 1 à 20 chaînes non vides de 512 octets maximum.");
            }
            if args.get("risks").is_some() { required_string(args, "risks", 1024)?; }
        }
        _ => bail!("Outil inconnu : '{name}'."),
    }
    Ok(())
}

pub fn describe_tool_call(name: &str, args: &Value) -> String {
    match name {
        "toggle_pause" => "Mettre en pause / reprendre (touche Espace)".to_string(),
        "set_game_speed" => format!("Changer vitesse: {} ({}x)", args.get("direction").and_then(Value::as_str).unwrap_or("?"), args.get("steps").and_then(Value::as_u64).unwrap_or(1)),
        "open_panel" => format!("Ouvrir panneau CK3: {}", args.get("panel").and_then(Value::as_str).unwrap_or("?")),
        "send_key" => format!("Envoyer touche '{}' ({})", args.get("key").and_then(Value::as_str).unwrap_or("?"), args.get("reason").and_then(Value::as_str).unwrap_or("sans description")),
        "click_screen" => format!("Clic {} en ({:.3}, {:.3}) - {}", if args.get("right_click").and_then(Value::as_bool).unwrap_or(false) { "droit" } else { "gauche" }, args.get("x").and_then(Value::as_f64).unwrap_or(0.5), args.get("y").and_then(Value::as_f64).unwrap_or(0.5), args.get("reason").and_then(Value::as_str).unwrap_or("action UI")),
        "run_ck3_script" => format!("Exécuter script Paradox ({}):\n{}", args.get("reason").and_then(Value::as_str).unwrap_or("script"), args.get("script").and_then(Value::as_str).unwrap_or("")),
        "trigger_state_export" => "Déclencher l'export live via `ck3_ai_dump_state_effect = yes`".to_string(),
        other => format!("Outil `{other}` avec args {args}"),
    }
}

pub fn dispatch_tool(config: &Config, name: &str, args: &Value) -> Result<ToolExecution> {
    validate_tool_args(name, args)?;
    if is_mutating_tool(name) && config.execution_mode == ExecutionMode::Confirm {
        let desc = describe_tool_call(name, args);
        if !ask_user_confirmation(&desc) {
            actions::append_audit(config, name, "Refusé par le joueur", false);
            return Ok(ToolExecution {
                content: "Action annulée par le joueur. Continue la discussion ou propose une alternative.".to_string(),
                captured_image_b64: None,
            });
        }
    }

    match name {
        "inspect_game_state" => {
            let st = GameState::collect(config);
            Ok(ToolExecution { content: st.to_prompt_summary(), captured_image_b64: None })
        }
        "trigger_state_export" => {
            let res = actions::trigger_state_export(config)?;
            Ok(ToolExecution { content: res.message, captured_image_b64: None })
        }
        "capture_game_screen" => {
            let Some((hwnd, title)) = win32::find_ck3_window() else {
                return Ok(ToolExecution { content: "Impossible de capturer l'écran : fenêtre Crusader Kings III introuvable.".to_string(), captured_image_b64: None });
            };
            let ts = Local::now().format("%Y%m%d_%H%M%S");
            let path = config.screenshots_dir().join(format!("ck3_{ts}.png"));
            match win32::capture_window_png(hwnd, &path) {
                Ok((w, h, b64)) => Ok(ToolExecution { content: format!("Capture de '{title}' enregistrée ({w}x{h}) -> {}", path.display()), captured_image_b64: Some(b64) }),
                Err(e) => Ok(ToolExecution { content: format!("Échec capture d'écran: {e}"), captured_image_b64: None }),
            }
        }
        "toggle_pause" => {
            let res = actions::toggle_pause(config)?;
            Ok(ToolExecution { content: res.message, captured_image_b64: None })
        }
        "set_game_speed" => {
            let dir = required_string(args, "direction", 16)?;
            let steps = args.get("steps").and_then(Value::as_u64).unwrap_or(1) as u32;
            let res = actions::set_game_speed(config, dir, steps)?;
            Ok(ToolExecution { content: res.message, captured_image_b64: None })
        }
        "open_panel" => {
            let panel = required_string(args, "panel", 32)?;
            let res = actions::open_panel(config, panel)?;
            Ok(ToolExecution { content: res.message, captured_image_b64: None })
        }
        "send_key" => {
            let key = required_string(args, "key", 32)?;
            let reason = args.get("reason").and_then(Value::as_str).unwrap_or("Touche clavier");
            let res = actions::send_key(config, key, reason)?;
            Ok(ToolExecution { content: res.message, captured_image_b64: None })
        }
        "click_screen" => {
            let x = args["x"].as_f64().expect("validated x");
            let y = args["y"].as_f64().expect("validated y");
            let right = args.get("right_click").and_then(Value::as_bool).unwrap_or(false);
            let res = actions::click_screen(config, x, y, right)?;
            Ok(ToolExecution { content: res.message, captured_image_b64: None })
        }
        "run_ck3_script" => {
            let script = required_string(args, "script", 32_000)?;
            let reason = required_string(args, "reason", 512)?;
            let res = actions::run_ck3_script(config, script, reason)?;
            Ok(ToolExecution { content: res.message, captured_image_b64: None })
        }
        "propose_plan" => {
            let goal = required_string(args, "goal", 512)?;
            let steps = args["steps"].as_array().expect("validated steps")
                .iter().enumerate().map(|(i, s)| format!("{}. {}", i + 1, s.as_str().expect("validated step")))
                .collect::<Vec<_>>().join("\n");
            let risks = args.get("risks").and_then(Value::as_str).unwrap_or("À évaluer.");
            let formatted = format!("Plan stratégique — {goal}\n{steps}\nRisques : {risks}");
            println!("\n{formatted}\n");
            Ok(ToolExecution { content: format!("Plan présenté au joueur : {goal}"), captured_image_b64: None })
        }
        _ => unreachable!("tool name validated before dispatch"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_required_arguments_and_bounds() {
        assert!(validate_tool_args("set_game_speed", &json!({"direction":"faster","steps":5})).is_ok());
        assert!(validate_tool_args("set_game_speed", &json!({"direction":"faster","steps":6})).is_err());
        assert!(validate_tool_args("set_game_speed", &json!({"direction":"up"})).is_err());
        assert!(validate_tool_args("click_screen", &json!({"x":0.5,"y":1.1})).is_err());
        assert!(validate_tool_args("click_screen", &json!({"x":0.5,"y":0.5})).is_ok());
        assert!(validate_tool_args("run_ck3_script", &json!({"script":"}" ,"reason":"test"})).is_err());
        assert!(validate_tool_args("open_panel", &json!({"panel":"military"})).is_ok());
        assert!(validate_tool_args("open_panel", &json!({"panel":"console"})).is_err());
    }
}
