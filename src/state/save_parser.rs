use super::zip_reader::extract_zip_entry;
use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WarSummary {
    pub name: String,
    pub attacker_id: Option<String>,
    pub defender_id: Option<String>,
    pub attacker_score: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SaveGameState {
    pub file_path: String,
    pub modified_at: Option<String>,
    pub save_format: String,
    pub is_ironman: bool,
    pub game_version: Option<String>,
    pub date: Option<String>,
    pub player_name: Option<String>,
    pub primary_title: Option<String>,
    pub house_name: Option<String>,
    pub player_char_id: Option<String>,
    pub gold: Option<f64>,
    pub prestige: Option<f64>,
    pub piety: Option<f64>,
    pub stress: Option<f64>,
    pub health: Option<f64>,
    pub skills: Option<[i32; 6]>,
    pub domain_titles: Vec<String>,
    pub active_wars: Vec<WarSummary>,
    pub notes: Vec<String>,
}

pub fn load_latest_save(saves_dir: &Path) -> Result<Option<SaveGameState>> {
    if !saves_dir.exists() {
        return Ok(None);
    }
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in fs::read_dir(saves_dir).with_context(|| {
        format!("Impossible de lire le dossier des sauvegardes {}", saves_dir.display())
    })? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("ck3")) == Some(true) {
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                        best = Some((mtime, path));
                    }
                }
            }
        }
    }

    let Some((mtime, path)) = best else {
        return Ok(None);
    };
    let bytes = fs::read(&path)
        .with_context(|| format!("Impossible de lire la sauvegarde {}", path.display()))?;
    let mut state = parse_ck3_save_bytes(&bytes, &path.display().to_string());
    let dt: DateTime<Local> = mtime.into();
    state.modified_at = Some(dt.format("%Y-%m-%d %H:%M:%S").to_string());
    Ok(Some(state))
}

pub fn parse_ck3_save_bytes(bytes: &[u8], file_label: &str) -> SaveGameState {
    let mut state = SaveGameState {
        file_path: file_label.to_string(),
        save_format: "unknown".to_string(),
        ..Default::default()
    };

    // Inspecter la première ligne d'en-tête (SAV01xx...)
    let header_len = bytes.len().min(512 * 1024);
    let head_text = String::from_utf8_lossy(&bytes[..header_len]);
    let first_line = head_text.lines().next().unwrap_or("");
    if first_line.starts_with("SAV") {
        state.save_format = first_line.to_string();
    }

    // Extraire les métadonnées texte présentes en tête de presque toutes les sauvegardes CK3.
    if let Some(meta_block) = extract_block(&head_text, "meta_data=") {
        state.date = extract_scalar(&meta_block, "meta_date");
        state.player_name = extract_quoted_or_scalar(&meta_block, "meta_player_name");
        state.primary_title = extract_quoted_or_scalar(&meta_block, "meta_title_name");
        state.house_name = extract_quoted_or_scalar(&meta_block, "meta_house_name");
        state.game_version = extract_quoted_or_scalar(&meta_block, "version")
            .or_else(|| extract_quoted_or_scalar(&meta_block, "save_game_version"));
        if let Some(iron) = extract_scalar(&meta_block, "ironman") {
            state.is_ironman = iron.eq_ignore_ascii_case("yes");
        }
    }

    // Déterminer où se trouve le gamestate texte.
    let has_zip = bytes.windows(4).any(|w| w == [0x50, 0x4b, 0x03, 0x04]);
    let gamestate_text = if has_zip {
        match extract_zip_entry(bytes, "gamestate") {
            Ok(txt) => {
                state.save_format = format!("{} (zip)", state.save_format);
                Some(txt)
            }
            Err(e) => {
                state.notes.push(format!("Archive ZIP non extraite: {e}"));
                None
            }
        }
    } else if bytes.windows(10).any(|w| w == b"currently_") || head_text.contains("gamestate") || head_text.contains("date=") {
        // Probablement une sauvegarde décompressée (-debug_mode).
        Some(String::from_utf8_lossy(bytes).into_owned())
    } else {
        None
    };

    if let Some(gs) = gamestate_text {
        // Vérifier si le gamestate extrait est binaire (Ironman).
        let is_binary = gs.bytes().take(64).filter(|&b| b == 0 || b < 0x09).count() > 2;
        if is_binary {
            state.is_ironman = true;
            state.save_format = format!("{} (binaire/ironman)", state.save_format);
            state.notes.push(
                "Sauvegarde au format binaire (Ironman/compressé) : seules les métadonnées sont lisibles. Utilise le mod ck3_ai_bridge pour la télémétrie en direct."
                    .to_string(),
            );
        } else {
            parse_plaintext_gamestate(&gs, &mut state);
        }
    } else {
        state.notes.push(
            "Gamestate complet non lisible en texte. Lance CK3 avec -debug_mode (sauvegardes non compressées) ou active le mod compagnon ck3_ai_bridge."
                .to_string(),
        );
    }

    state
}

fn parse_plaintext_gamestate(gs: &str, state: &mut SaveGameState) {
    if state.date.is_none() {
        state.date = extract_top_level_scalar(gs, "date=");
    }

    // Identifier le personnage joueur courant.
    if let Some(played_block) = extract_block(gs, "currently_played_characters=") {
        let first_id = played_block
            .split_whitespace()
            .find(|tok| tok.chars().all(|c| c.is_ascii_digit()) && !tok.is_empty());
        if let Some(id) = first_id {
            state.player_char_id = Some(id.to_string());
        }
    }
    if state.player_char_id.is_none() {
        if let Some(pc_block) = extract_block(gs, "played_character=") {
            state.player_char_id = extract_scalar(&pc_block, "character");
        }
    }

    // Extraire les stats du souverain depuis `living={ <id>={ ... } }`.
    if let Some(player_id) = state.player_char_id.clone() {
        let marker = format!("\n\t{player_id}=");
        let alt_marker = format!("\n{player_id}=");
        let search_start = gs.find("living={").unwrap_or(0);
        let slice = &gs[search_start..];
        let char_block = extract_block(slice, &marker)
            .or_else(|| extract_block(slice, &alt_marker))
            .or_else(|| extract_block(slice, &format!("{player_id}={{")));
        if let Some(cb) = char_block {
            if state.player_name.is_none() {
                state.player_name = extract_quoted_or_scalar(&cb, "first_name");
            }
            if let Some(skill_blk) = extract_block(&cb, "skill=") {
                let nums: Vec<i32> = skill_blk
                    .split_whitespace()
                    .filter_map(|t| t.parse::<i32>().ok())
                    .collect();
                if nums.len() >= 6 {
                    state.skills = Some([nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]]);
                }
            }
            state.health = extract_scalar(&cb, "health").and_then(|s| s.parse().ok());
            if let Some(alive) = extract_block(&cb, "alive_data=") {
                state.gold = extract_currency_value(&alive, "gold");
                state.prestige = extract_currency_value(&alive, "prestige");
                state.piety = extract_currency_value(&alive, "piety");
                state.stress = extract_scalar(&alive, "stress").and_then(|s| s.parse().ok());
            } else {
                state.gold = extract_currency_value(&cb, "gold");
                state.prestige = extract_currency_value(&cb, "prestige");
                state.piety = extract_currency_value(&cb, "piety");
                state.stress = extract_scalar(&cb, "stress").and_then(|s| s.parse().ok());
            }
            if let Some(domain_blk) = extract_block(&cb, "domain=") {
                state.domain_titles = domain_blk
                    .split_whitespace()
                    .filter(|t| t.chars().all(|c| c.is_ascii_digit()))
                    .take(24)
                    .map(|s| s.to_string())
                    .collect();
            }
        }
    }

    // Extraire les guerres actives impliquant le joueur.
    if let Some(player_id) = state.player_char_id.clone() {
        if let Some(wars_blk) = extract_block(gs, "active_wars=") {
            extract_player_wars(&wars_blk, &player_id, &mut state.active_wars);
        }
    }
}

fn extract_player_wars(wars_blk: &str, player_id: &str, out: &mut Vec<WarSummary>) {
    // Chaque guerre active a un bloc indenté `{ name="..." attacker={ ... } defender={ ... } }`.
    let bytes = wars_blk.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && out.len() < 12 {
        if let Some(rel) = wars_blk[i..].find("name=") {
            let abs = i + rel;
            // Chercher le bloc englobant le plus proche.
            let window_start = wars_blk[..abs].rfind('{').unwrap_or(0);
            if let Some(block) = read_braced_block(&wars_blk[window_start..]) {
                let is_involved = block.contains(&format!(" {player_id} "))
                    || block.contains(&format!(" {player_id}\n"))
                    || block.contains(&format!("={player_id}\n"))
                    || block.contains(&format!("={player_id} "));
                if is_involved {
                    let name = extract_quoted_or_scalar(&block, "name")
                        .unwrap_or_else(|| "Guerre active".to_string());
                    let attacker_score = extract_scalar(&block, "attacker_score")
                        .and_then(|s| s.parse::<f64>().ok());
                    out.push(WarSummary {
                        name,
                        attacker_id: None,
                        defender_id: None,
                        attacker_score,
                    });
                }
                i = window_start + block.len().max(1);
                continue;
            }
            i = abs + 5;
        } else {
            break;
        }
    }
}

fn extract_currency_value(block: &str, key: &str) -> Option<f64> {
    // Dans CK3, gold/prestige/piety peut être soit un nombre simple `gold=123.4`
    // soit un bloc `{ currency=123.4 accumulated=456.7 }`.
    let needle = format!("{key}=");
    let pos = find_key_pos(block, &needle)?;
    let rest = block[pos + needle.len()..].trim_start();
    if rest.starts_with('{') {
        let inner = read_braced_block(rest)?;
        extract_scalar(&inner, "currency")
            .or_else(|| extract_scalar(&inner, "value"))
            .and_then(|s| s.parse::<f64>().ok())
    } else {
        let token = rest
            .split(|c: char| c.is_whitespace() || c == '}' || c == '{')
            .next()?;
        token.parse::<f64>().ok()
    }
}

fn extract_top_level_scalar(text: &str, key_eq: &str) -> Option<String> {
    for line in text.lines().take(200) {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix(key_eq) {
            return Some(rest.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn extract_block(text: &str, key_marker: &str) -> Option<String> {
    let idx = text.find(key_marker)?;
    let rest = &text[idx + key_marker.len()..];
    let brace = rest.find('{')?;
    // Vérifier qu'on ne traverse pas une autre valeur avant `{` (sauf espaces).
    if rest[..brace].chars().any(|c| !c.is_whitespace()) {
        return None;
    }
    read_braced_block(&rest[brace..])
}

fn read_braced_block(s: &str) -> Option<String> {
    let mut depth = 0i32;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut started = false;
    let mut start_idx = 0usize;
    for (i, ch) in s.char_indices() {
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
            '{' => {
                if !started {
                    started = true;
                    start_idx = i + 1;
                }
                depth += 1;
            }
            '}' => {
                depth -= 1;
                if started && depth == 0 {
                    return Some(s[start_idx..i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

fn find_key_pos(text: &str, needle: &str) -> Option<usize> {
    let mut offset = 0usize;
    while let Some(rel) = text[offset..].find(needle) {
        let abs = offset + rel;
        let ok_prev = abs == 0
            || matches!(
                text.as_bytes()[abs - 1],
                b' ' | b'\t' | b'\n' | b'\r' | b'{'
            );
        if ok_prev {
            return Some(abs);
        }
        offset = abs + needle.len();
    }
    None
}

fn extract_scalar(block: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let pos = find_key_pos(block, &needle)?;
    let rest = block[pos + needle.len()..].trim_start();
    if rest.starts_with('{') {
        return None;
    }
    let val = rest
        .split(|c: char| c.is_whitespace() || c == '}' || c == '{')
        .next()?;
    if val.is_empty() {
        None
    } else {
        Some(val.trim_matches('"').to_string())
    }
}

fn extract_quoted_or_scalar(block: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let pos = find_key_pos(block, &needle)?;
    let rest = block[pos + needle.len()..].trim_start();
    if let Some(after_q) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut escaped = false;
        for ch in after_q.chars() {
            if escaped {
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return Some(out);
            } else {
                out.push(ch);
            }
        }
        None
    } else {
        extract_scalar(block, key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_plaintext_ck3_save() {
        let sample = r#"SAV0100000000000000
meta_data={
	save_game_version="1.13.1"
	meta_date=1066.9.15
	meta_player_name="Duc Guillaume"
	meta_title_name="Duché de Normandie"
	meta_house_name="de Normandie"
	ironman=no
}
currently_played_characters={ 140 }
living={
	140={
		first_name="Guillaume"
		skill={ 9 14 10 8 7 15 }
		health=5.2
		alive_data={
			gold={ currency=185.5 }
			prestige={ currency=420.0 }
			piety={ currency=110.2 }
			stress=18
			domain={ 12 13 14 }
		}
	}
}
"#;
        let state = parse_ck3_save_bytes(sample.as_bytes(), "test.ck3");
        assert_eq!(state.date.as_deref(), Some("1066.9.15"));
        assert_eq!(state.player_name.as_deref(), Some("Duc Guillaume"));
        assert_eq!(state.primary_title.as_deref(), Some("Duché de Normandie"));
        assert_eq!(state.player_char_id.as_deref(), Some("140"));
        assert_eq!(state.gold, Some(185.5));
        assert_eq!(state.prestige, Some(420.0));
        assert_eq!(state.piety, Some(110.2));
        assert_eq!(state.stress, Some(18.0));
        assert_eq!(state.skills, Some([9, 14, 10, 8, 7, 15]));
        assert_eq!(state.domain_titles.len(), 3);
    }
}
