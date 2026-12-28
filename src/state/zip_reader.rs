use anyhow::{bail, Context, Result};
use flate2::read::DeflateDecoder;
use std::io::Read;

const SIG_LOCAL_HEADER: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];
const SIG_CENTRAL_DIR: [u8; 4] = [0x50, 0x4b, 0x01, 0x02];
const SIG_EOCD: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];

/// Extrait un fichier texte (ex: `gamestate`) d'une archive ZIP éventuellement préfixée
/// (comme les sauvegardes `.ck3` de Crusader Kings III commençant par `SAV...` et `meta_data={}`).
pub fn extract_zip_entry(data: &[u8], target_name: &str) -> Result<String> {
    // 1. Chemin principal : End of Central Directory (gère les archives préfixées par CK3).
    if let Some(res) = try_extract_via_central_dir(data, target_name) {
        return res;
    }

    // 2. Repli : balayage direct des en-têtes locaux PK\x03\x04.
    if let Some(res) = try_extract_via_local_headers(data, target_name) {
        return res;
    }

    bail!("Entrée ZIP '{target_name}' introuvable dans la sauvegarde CK3.")
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let b = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let b = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn try_extract_via_central_dir(data: &[u8], target_name: &str) -> Option<Result<String>> {
    let search_start = data.len().saturating_sub(65_557);
    let mut eocd_pos = None;
    for i in (search_start..=data.len().saturating_sub(22)).rev() {
        if data[i..i + 4] == SIG_EOCD {
            eocd_pos = Some(i);
            break;
        }
    }
    let eocd = eocd_pos?;
    let total_entries = read_u16_le(data, eocd + 10)? as usize;
    let cd_size = read_u32_le(data, eocd + 12)? as usize;
    let cd_offset = read_u32_le(data, eocd + 16)? as usize;

    // Dans CK3, l'archive ZIP peut être précédée d'un en-tête texte `SAV...meta_data={...}`.
    let cd_start = eocd.checked_sub(cd_size)?;
    let archive_base = if cd_start >= cd_offset {
        cd_start - cd_offset
    } else {
        0
    };

    let mut pos = cd_start;
    for _ in 0..total_entries {
        if pos + 46 > data.len() || data[pos..pos + 4] != SIG_CENTRAL_DIR {
            break;
        }
        let method = read_u16_le(data, pos + 10)?;
        let comp_size = read_u32_le(data, pos + 20)? as usize;
        let name_len = read_u16_le(data, pos + 28)? as usize;
        let extra_len = read_u16_le(data, pos + 30)? as usize;
        let comment_len = read_u16_le(data, pos + 32)? as usize;
        let local_offset = read_u32_le(data, pos + 42)? as usize;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        if name_end > data.len() {
            break;
        }
        let name = std::str::from_utf8(&data[name_start..name_end]).unwrap_or("");
        if name == target_name {
            let lh = archive_base + local_offset;
            return Some(decompress_at_local_header(data, lh, method, comp_size));
        }
        pos = name_end + extra_len + comment_len;
    }
    None
}

fn try_extract_via_local_headers(data: &[u8], target_name: &str) -> Option<Result<String>> {
    let mut i = 0usize;
    while i + 30 <= data.len() {
        if data[i..i + 4] == SIG_LOCAL_HEADER {
            let method = read_u16_le(data, i + 8)?;
            let comp_size = read_u32_le(data, i + 18)? as usize;
            let name_len = read_u16_le(data, i + 26)? as usize;
            let name_start = i + 30;
            let name_end = name_start + name_len;
            if name_end <= data.len() {
                let name = std::str::from_utf8(&data[name_start..name_end]).unwrap_or("");
                if name == target_name {
                    return Some(decompress_at_local_header(data, i, method, comp_size));
                }
            }
        }
        i += 1;
    }
    None
}

fn decompress_at_local_header(
    data: &[u8],
    lh: usize,
    fallback_method: u16,
    fallback_comp_size: usize,
) -> Result<String> {
    if lh + 30 > data.len() || data[lh..lh + 4] != SIG_LOCAL_HEADER {
        bail!("En-tête local ZIP invalide à l'offset {lh}");
    }
    let method = read_u16_le(data, lh + 8).unwrap_or(fallback_method);
    let local_comp_size = read_u32_le(data, lh + 18).unwrap_or(0) as usize;
    let comp_size = if fallback_comp_size > 0 {
        fallback_comp_size
    } else {
        local_comp_size
    };
    let name_len = read_u16_le(data, lh + 26).context("name_len manquant")? as usize;
    let extra_len = read_u16_le(data, lh + 28).context("extra_len manquant")? as usize;
    let payload_start = lh + 30 + name_len + extra_len;
    if payload_start >= data.len() {
        bail!("Payload ZIP hors limites");
    }

    let slice = if comp_size > 0 && payload_start + comp_size <= data.len() {
        &data[payload_start..payload_start + comp_size]
    } else {
        &data[payload_start..]
    };

    let bytes = match method {
        0 => slice.to_vec(),
        8 => {
            let mut decoder = DeflateDecoder::new(slice);
            // Limite de sécurité mémoire (128 Mo) pour éviter une décompression runaway.
            let mut out = Vec::new();
            decoder
                .take(128 * 1024 * 1024)
                .read_to_end(&mut out)
                .context("Échec de décompression DEFLATE du gamestate CK3")?;
            out
        }
        other => bail!("Méthode de compression ZIP non supportée: {other}"),
    };

    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn test_extract_prefixed_zip_gamestate() {
        let mut buf = b"SAV0102000000000000\nmeta_data={\n\tmeta_date=1066.9.15\n}\n".to_vec();
        let archive_base = buf.len();
        let payload = b"date=1066.9.15\nplayer={ name=\"Guillaume\" }\n";
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(payload).unwrap();
        let comp = enc.finish().unwrap();
        let name = b"gamestate";

        // Local header
        buf.extend_from_slice(&SIG_LOCAL_HEADER);
        buf.extend_from_slice(&20u16.to_le_bytes()); // version
        buf.extend_from_slice(&0u16.to_le_bytes()); // flags
        buf.extend_from_slice(&8u16.to_le_bytes()); // deflate
        buf.extend_from_slice(&0u32.to_le_bytes()); // time/date
        buf.extend_from_slice(&0u32.to_le_bytes()); // crc
        buf.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes()); // extra
        buf.extend_from_slice(name);
        buf.extend_from_slice(&comp);

        let cd_offset = (buf.len() - archive_base) as u32;
        let cd_start = buf.len();
        buf.extend_from_slice(&SIG_CENTRAL_DIR);
        buf.extend_from_slice(&20u16.to_le_bytes());
        buf.extend_from_slice(&20u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&8u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // local header offset relative to archive_base
        buf.extend_from_slice(name);
        let cd_size = (buf.len() - cd_start) as u32;

        // EOCD
        buf.extend_from_slice(&SIG_EOCD);
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&cd_size.to_le_bytes());
        buf.extend_from_slice(&cd_offset.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());

        let extracted = extract_zip_entry(&buf, "gamestate").unwrap();
        assert_eq!(extracted, String::from_utf8_lossy(payload));
    }
}
