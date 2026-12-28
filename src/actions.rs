use crate::config::{Config, ExecutionMode};
use crate::win32;
use anyhow::{bail, Context, Result};
use chrono::Local;
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct ActionResult {
    pub action: String,
    pub ok: bool,
    pub dry_run: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
struct AuditEntry {
    timestamp: String,
    mode: String,
    action: String,
    details: String,
    ok: bool,
}

pub fn append_audit(config: &Config, action: &str, details: &str, ok: bool) {
    if let Some(parent) = config.audit_log_path().parent() {
        let _ = fs::create_dir_all(parent);
    }
    let entry = AuditEntry {
        timestamp: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        mode: config.execution_mode.as_label().to_string(),
        action: action.to_string(),
        details: details.to_string(),
        ok,
    };
    if let Ok(line) = serde_json::to_string(&entry) {
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(config.audit_log_path())
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Valide un script Paradox avant écriture dans `run/ck3_ai_action.txt`.
pub fn validate_paradox_script(script: &str) -> Result<()> {
    let trimmed = script.trim();
    if trimmed.is_empty() {
        bail!("Script Paradox vide.");
    }
    if trimmed.len() > 32_000 {
        bail!("Script Paradox trop long (> 32 Ko).");
    }
    let mut depth = 0i32;
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in trimmed.chars() {
        if in_quotes {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        match ch {
            '"' => in_quotes = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    bail!("Accolade fermante '}}' inattendue dans le script Paradox.");
                }
            }
            _ => {}
        }
    }
    if in_quotes {
        bail!("Guillemet non fermé dans le script Paradox.");
    }
    if depth != 0 {
        bail!("Accolades non équilibrées dans le script Paradox (solde: {depth}).");
    }
    Ok(())
}

pub fn toggle_pause(config: &Config) -> Result<ActionResult> {
    send_key(config, "space", "Basculer pause / lecture (Espace)")
}

pub fn set_game_speed(config: &Config, direction: &str, steps: u32) -> Result<ActionResult> {
    let key = match direction.trim().to_ascii_lowercase().as_str() {
        "faster" | "up" | "plus" | "+" | "accelerer" => "plus",
        "slower" | "down" | "minus" | "-" | "ralentir" => "minus",
        other => bail!("Direction invalide '{other}' (utilise 'faster' ou 'slower')."),
    };
    let steps = steps.clamp(1, 5);
    if config.execution_mode == ExecutionMode::DryRun {
        let msg = format!("[DRY-RUN] Vitesse du jeu: {steps}x touche '{key}'.");
        append_audit(config, "set_game_speed", &msg, true);
        return Ok(ActionResult {
            action: "set_game_speed".to_string(),
            ok: true,
            dry_run: true,
            message: msg,
        });
    }
    let Some((hwnd, title)) = win32::find_ck3_window() else {
        let msg = "Fenêtre Crusader Kings III introuvable.".to_string();
        append_audit(config, "set_game_speed", &msg, false);
        return Ok(ActionResult {
            action: "set_game_speed".to_string(),
            ok: false,
            dry_run: false,
            message: msg,
        });
    };
    win32::focus_window(hwnd)?;
    for _ in 0..steps {
        win32::tap_named_key(key)?;
        thread::sleep(Duration::from_millis(80));
    }
    let msg = format!("Vitesse ajustée ({steps}x '{key}') sur '{title}'.");
    append_audit(config, "set_game_speed", &msg, true);
    Ok(ActionResult {
        action: "set_game_speed".to_string(),
        ok: true,
        dry_run: false,
        message: msg,
    })
}

pub fn open_panel(config: &Config, panel: &str) -> Result<ActionResult> {
    let (key, label) = match panel.trim().to_ascii_lowercase().as_str() {
        "character" | "personnage" | "ruler" | "souverain" => ("c", "Fiche personnage"),
        "realm" | "royaume" | "domaine" => ("f2", "Royaume / Domaine"),
        "military" | "militaire" | "armee" | "army" => ("f3", "Militaire / Armées"),
        "council" | "conseil" => ("f4", "Conseil"),
        "court" | "cour" => ("f5", "Cour royale"),
        "intrigue" | "complot" | "schemes" => ("f6", "Intrigue"),
        "factions" | "faction" => ("f7", "Factions"),
        "decisions" | "decision" => ("f8", "Décisions"),
        "culture" => ("f9", "Culture"),
        "faith" | "foi" | "religion" => ("f10", "Foi"),
        other => bail!("Panneau CK3 inconnu: '{other}'"),
    };
    send_key(config, key, &format!("Ouvrir panneau {label} ({key})"))
}

pub fn send_key(config: &Config, key: &str, desc: &str) -> Result<ActionResult> {
    if config.execution_mode == ExecutionMode::DryRun {
        let msg = format!("[DRY-RUN] Touche '{key}' -> {desc}");
        append_audit(config, "send_key", &msg, true);
        return Ok(ActionResult {
            action: "send_key".to_string(),
            ok: true,
            dry_run: true,
            message: msg,
        });
    }
    let Some((hwnd, title)) = win32::find_ck3_window() else {
        let msg = "Fenêtre Crusader Kings III introuvable. Lance d'abord le jeu.".to_string();
        append_audit(config, "send_key", &msg, false);
        return Ok(ActionResult {
            action: "send_key".to_string(),
            ok: false,
            dry_run: false,
            message: msg,
        });
    };
    win32::focus_window(hwnd)?;
    win32::tap_named_key(key)?;
    let msg = format!("{desc} exécuté sur '{title}'.");
    append_audit(config, "send_key", &msg, true);
    Ok(ActionResult {
        action: "send_key".to_string(),
        ok: true,
        dry_run: false,
        message: msg,
    })
}

pub fn click_screen(config: &Config, nx: f64, ny: f64, right_click: bool) -> Result<ActionResult> {
    let btn = if right_click { "droit" } else { "gauche" };
    if config.execution_mode == ExecutionMode::DryRun {
        let msg = format!("[DRY-RUN] Clic {btn} aux coordonnées normalisées ({nx:.3}, {ny:.3}).");
        append_audit(config, "click_screen", &msg, true);
        return Ok(ActionResult {
            action: "click_screen".to_string(),
            ok: true,
            dry_run: true,
            message: msg,
        });
    }
    let Some((hwnd, title)) = win32::find_ck3_window() else {
        let msg = "Fenêtre Crusader Kings III introuvable.".to_string();
        append_audit(config, "click_screen", &msg, false);
        return Ok(ActionResult {
            action: "click_screen".to_string(),
            ok: false,
            dry_run: false,
            message: msg,
        });
    };
    let (x, y) = win32::click_normalized(hwnd, nx, ny, right_click)?;
    let msg = format!("Clic {btn} en ({x}, {y}) [norm {nx:.3}, {ny:.3}] sur '{title}'.");
    append_audit(config, "click_screen", &msg, true);
    Ok(ActionResult {
        action: "click_screen".to_string(),
        ok: true,
        dry_run: false,
        message: msg,
    })
}

/// Écrit un script Paradox dans `<CK3_DIR>/run/ck3_ai_action.txt` puis l'exécute
/// dans la console debug de CK3 (`-debug_mode`).
pub fn run_ck3_script(config: &Config, script: &str, reason: &str) -> Result<ActionResult> {
    validate_paradox_script(script)?;

    let run_dir = config.run_dir();
    let script_path = config.action_script_path();

    if config.execution_mode == ExecutionMode::DryRun {
        let msg = format!(
            "[DRY-RUN] Script CK3 validé ({reason}) -> serait écrit dans {}:\n{script}",
            script_path.display()
        );
        append_audit(config, "run_ck3_script", reason, true);
        return Ok(ActionResult {
            action: "run_ck3_script".to_string(),
            ok: true,
            dry_run: true,
            message: msg,
        });
    }

    fs::create_dir_all(&run_dir)
        .with_context(|| format!("Impossible de créer {}", run_dir.display()))?;
    fs::write(&script_path, script)
        .with_context(|| format!("Impossible d'écrire {}", script_path.display()))?;

    let Some((hwnd, title)) = win32::find_ck3_window() else {
        let msg = format!(
            "Script écrit dans {} mais fenêtre CK3 introuvable. Tape manuellement `run ck3_ai_action.txt` dans la console.",
            script_path.display()
        );
        append_audit(config, "run_ck3_script", &msg, false);
        return Ok(ActionResult {
            action: "run_ck3_script".to_string(),
            ok: false,
            dry_run: false,
            message: msg,
        });
    };

    win32::focus_window(hwnd)?;
    win32::tap_console_key(config.console_key)?;
    thread::sleep(Duration::from_millis(220));
    win32::type_unicode_text("run ck3_ai_action.txt")?;
    thread::sleep(Duration::from_millis(90));
    win32::tap_named_key("enter")?;
    thread::sleep(Duration::from_millis(220));
    win32::tap_console_key(config.console_key)?;

    let msg = format!(
        "Script exécuté via console ({}) sur '{title}' : {reason} ({})",
        config.console_key.as_label(),
        script_path.display()
    );
    append_audit(config, "run_ck3_script", &msg, true);
    Ok(ActionResult {
        action: "run_ck3_script".to_string(),
        ok: true,
        dry_run: false,
        message: msg,
    })
}

/// Demande au mod compagnon `ck3_ai_bridge` d'exporter immédiatement l'état vers `logs/debug.log`.
pub fn trigger_state_export(config: &Config) -> Result<ActionResult> {
    let script = "# Export immédiat vers logs/debug.log\nck3_ai_dump_state_effect = yes\n";
    run_ck3_script(config, script, "Export télémétrie en direct")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_paradox_script_ok() {
        assert!(validate_paradox_script("add_gold = 100\n").is_ok());
        assert!(validate_paradox_script("if = { limit = { gold < 50 } add_gold = 100 }").is_ok());
    }

    #[test]
    fn test_validate_paradox_script_unbalanced() {
        assert!(validate_paradox_script("if = { add_gold = 100").is_err());
        assert!(validate_paradox_script("}").is_err());
        assert!(validate_paradox_script("").is_err());
    }
}
