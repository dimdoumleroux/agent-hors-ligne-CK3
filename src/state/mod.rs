pub mod debug_log;
pub mod save_parser;
pub mod zip_reader;

use crate::config::Config;
use debug_log::{load_live_telemetry, LiveTelemetry};
use save_parser::{load_latest_save, SaveGameState};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameState {
    pub live: Option<LiveTelemetry>,
    pub save: Option<SaveGameState>,
    pub warnings: Vec<String>,
}

impl GameState {
    pub fn collect(config: &Config) -> Self {
        let mut state = Self::default();

        match load_live_telemetry(&config.debug_log_path()) {
            Ok(live) => state.live = live,
            Err(e) => state.warnings.push(format!("Télémétrie debug.log: {e}")),
        }

        match load_latest_save(&config.saves_dir()) {
            Ok(save) => state.save = save,
            Err(e) => state.warnings.push(format!("Lecture sauvegarde: {e}")),
        }

        state
    }

    pub fn to_prompt_summary(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "=== ÉTAT ACTUEL CRUSADER KINGS III ===");

        if let Some(live) = &self.live {
            let _ = writeln!(out, "[Source LIVE: mod ck3_ai_bridge -> {}]", live.source_file);
            for (k, v) in &live.fields {
                let _ = writeln!(out, "- {k}: {v}");
            }
            if !live.recent_events.is_empty() {
                let _ = writeln!(out, "Événements récents:");
                for ev in &live.recent_events {
                    let _ = writeln!(out, "  * {ev}");
                }
            }
        } else {
            let _ = writeln!(
                out,
                "[Source LIVE absente : installe le mod `ck3_ai_bridge` et lance CK3 avec `-debug_mode` pour la télémétrie en direct]"
            );
        }

        if let Some(save) = &self.save {
            let _ = writeln!(out, "\n[Dernière sauvegarde: {}]", save.file_path);
            if let Some(m) = &save.modified_at {
                let _ = writeln!(out, "- Enregistrée le: {m}");
            }
            let _ = writeln!(
                out,
                "- Format: {} (Ironman: {})",
                save.save_format,
                if save.is_ironman { "oui" } else { "non" }
            );
            if let Some(v) = &save.date {
                let _ = writeln!(out, "- Date en jeu: {v}");
            }
            if let Some(v) = &save.player_name {
                let _ = writeln!(out, "- Souverain: {v}");
            }
            if let Some(v) = &save.primary_title {
                let _ = writeln!(out, "- Titre principal: {v}");
            }
            if let Some(v) = &save.house_name {
                let _ = writeln!(out, "- Maison / Dynastie: {v}");
            }
            if let Some(v) = &save.player_char_id {
                let _ = writeln!(out, "- ID personnage joueur: {v}");
            }
            if let Some(v) = save.gold {
                let _ = writeln!(out, "- Or: {v:.1}");
            }
            if let Some(v) = save.prestige {
                let _ = writeln!(out, "- Prestige: {v:.1}");
            }
            if let Some(v) = save.piety {
                let _ = writeln!(out, "- Piété: {v:.1}");
            }
            if let Some(v) = save.stress {
                let _ = writeln!(out, "- Stress: {v:.0}");
            }
            if let Some(v) = save.health {
                let _ = writeln!(out, "- Santé: {v:.2}");
            }
            if let Some([d, m, s, i, l, p]) = save.skills {
                let _ = writeln!(
                    out,
                    "- Compétences: Dip {d} | Mar {m} | Int {s} | Man {i} | Éru {l} | Prou {p}"
                );
            }
            if !save.domain_titles.is_empty() {
                let _ = writeln!(out, "- Nombre de titres du domaine: {}", save.domain_titles.len());
            }
            if !save.active_wars.is_empty() {
                let _ = writeln!(out, "- Guerres actives ({}):", save.active_wars.len());
                for w in &save.active_wars {
                    let score = w
                        .attacker_score
                        .map(|s| format!(" (score attaquant: {s:.0}%)"))
                        .unwrap_or_default();
                    let _ = writeln!(out, "  * {}{score}", w.name);
                }
            }
            for note in &save.notes {
                let _ = writeln!(out, "  ! {note}");
            }
        } else {
            let _ = writeln!(out, "\n[Aucune sauvegarde .ck3 trouvée dans `save games/`]");
        }

        for w in &self.warnings {
            let _ = writeln!(out, "[Avertissement] {w}");
        }

        out
    }
}
