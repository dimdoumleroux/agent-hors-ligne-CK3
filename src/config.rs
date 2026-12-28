use std::env;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionMode {
    /// Demande confirmation utilisateur avant chaque action sur le jeu.
    Confirm,
    /// Exécute directement les actions proposées par l'IA (mode pilote automatique).
    Auto,
    /// Simule sans jamais toucher à la fenêtre CK3 ni aux scripts.
    DryRun,
}

impl ExecutionMode {
    pub fn as_label(&self) -> &'static str {
        match self {
            ExecutionMode::Confirm => "confirmation",
            ExecutionMode::Auto => "automatique",
            ExecutionMode::DryRun => "simulation (dry-run)",
        }
    }

    pub fn from_str_lossy(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "confirm" | "confirmation" | "ask" => Some(Self::Confirm),
            "auto" | "autopilot" | "automatique" => Some(Self::Auto),
            "dry-run" | "dryrun" | "sim" | "simulation" => Some(Self::DryRun),
            _ => None,
        }
    }
}

/// Touche utilisée pour ouvrir/fermer la console debug CK3 (-debug_mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleKey {
    /// Touche OEM_3 (`~` / `` ` `` en QWERTY).
    Oem3,
    /// Touche `²` sur clavier français AZERTY (scancode 0x29 / OEM_7).
    AzertySquare,
    /// Touche `§` / OEM_5.
    Oem5,
    /// Touche F12 (si remappée).
    F12,
}

impl ConsoleKey {
    pub fn from_str_lossy(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "grave" | "tilde" | "oem3" | "`" | "~" | "qwerty" => Some(Self::Oem3),
            "azerty" | "square" | "2" | "²" | "oem7" | "fr" => Some(Self::AzertySquare),
            "oem5" | "backslash" | "\\" => Some(Self::Oem5),
            "f12" => Some(Self::F12),
            _ => None,
        }
    }

    pub fn as_label(&self) -> &'static str {
        match self {
            ConsoleKey::Oem3 => "QWERTY (` / ~, scan 0x29)",
            ConsoleKey::AzertySquare => "AZERTY (², scan 0x29)",
            ConsoleKey::Oem5 => "OEM5 (\\ / §)",
            ConsoleKey::F12 => "F12",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub ollama_url: String,
    pub model: String,
    pub vision_model: Option<String>,
    pub ck3_dir: PathBuf,
    pub execution_mode: ExecutionMode,
    pub console_key: ConsoleKey,
    pub max_tool_steps: usize,
    pub temperature: f32,
    pub num_ctx: u32,
    pub data_dir: PathBuf,
}

impl Config {
    pub fn detect_ck3_dir(override_dir: Option<PathBuf>) -> PathBuf {
        if let Some(p) = override_dir {
            return p;
        }
        if let Ok(env_dir) = env::var("CK3_DIR") {
            let p = PathBuf::from(env_dir);
            if !p.as_os_str().is_empty() {
                return p;
            }
        }
        if let Some(home) = env::var_os("USERPROFILE") {
            let home = PathBuf::from(home);
            let candidates = [
                home.join("OneDrive")
                    .join("Documents")
                    .join("Paradox Interactive")
                    .join("Crusader Kings III"),
                home.join("Documents")
                    .join("Paradox Interactive")
                    .join("Crusader Kings III"),
            ];
            for cand in &candidates {
                if cand.exists() {
                    return cand.clone();
                }
            }
            return candidates[1].clone();
        }
        PathBuf::from("Crusader Kings III")
    }

    pub fn saves_dir(&self) -> PathBuf {
        self.ck3_dir.join("save games")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.ck3_dir.join("logs")
    }

    pub fn debug_log_path(&self) -> PathBuf {
        self.logs_dir().join("debug.log")
    }

    pub fn run_dir(&self) -> PathBuf {
        self.ck3_dir.join("run")
    }

    pub fn action_script_path(&self) -> PathBuf {
        self.run_dir().join("ck3_ai_action.txt")
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.ck3_dir.join("mod")
    }

    pub fn screenshots_dir(&self) -> PathBuf {
        self.data_dir.join("screenshots")
    }

    pub fn audit_log_path(&self) -> PathBuf {
        self.data_dir.join("actions_audit.jsonl")
    }

    pub fn ck3_dir_exists(&self) -> bool {
        Path::new(&self.ck3_dir).exists()
    }
}
