//! Petite interface HTTP locale pour piloter et consulter l'agent depuis un navigateur.
use crate::actions;
use crate::advisor::AdvisorSession;
use crate::config::{Config, ExecutionMode};
use crate::ollama::OllamaClient;
use crate::state::GameState;
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use tokio::runtime::Handle;

const MAX_BODY: usize = 64 * 1024;
const HTML: &str = include_str!("../static/web.html");

struct WebState {
    config: Config,
    client: OllamaClient,
    session: AdvisorSession,
}

#[derive(Deserialize)]
struct ChatInput {
    message: String,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum ActionInput {
    TogglePause,
    SetSpeed { direction: String, steps: u32 },
    OpenPanel { panel: String },
}

/// Écoute strictement sur IPv4 loopback; les actions du navigateur nécessitent un clic explicite.
pub fn serve(config: Config, client: OllamaClient, session: AdvisorSession, port: u16, runtime: Handle) -> Result<()> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .with_context(|| format!("Impossible d'écouter sur 127.0.0.1:{port}"))?;
    let address = listener.local_addr()?;
    println!("Interface CK3 disponible à http://{address}/ (arrêt: Ctrl+C)");
    let shared = Arc::new(Mutex::new(WebState { config, client, session }));
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let state = Arc::clone(&shared);
                let rt = runtime.clone();
                thread::spawn(move || {
                    if let Err(error) = handle_connection(stream, state, rt, address.port()) {
                        eprintln!("[Web] {error:#}");
                    }
                });
            }
            Err(error) => eprintln!("[Web] Connexion ignorée: {error}"),
        }
    }
    Ok(())
}

fn handle_connection(
    stream: TcpStream,
    shared: Arc<Mutex<WebState>>,
    runtime: Handle,
    port: u16,
) -> Result<()> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(std::time::Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let mut content_length = 0usize;
    let mut host = String::new();
    let mut origin: Option<String> = None;
    let mut fetch_site: Option<String> = None;
    let mut content_type = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().context("Content-Length invalide")?;
            }
            if key.eq_ignore_ascii_case("host") {
                host = value.trim().to_ascii_lowercase();
            }
            if key.eq_ignore_ascii_case("origin") {
                origin = Some(value.trim().to_ascii_lowercase());
            }
            if key.eq_ignore_ascii_case("sec-fetch-site") {
                fetch_site = Some(value.trim().to_ascii_lowercase());
            }
            if key.eq_ignore_ascii_case("content-type") {
                content_type = value.trim().to_ascii_lowercase();
            }
            if key.eq_ignore_ascii_case("transfer-encoding") {
                return respond(stream, 400, "application/json", r#"{"error":"Transfer-Encoding interdit."}"#);
            }
        }
    }
    let valid_host = host == format!("127.0.0.1:{port}");
    if !valid_host {
        return respond_json(stream, 403, json!({"error":"Host non autorisé."}));
    }
    let allowed_origin = format!("http://{host}");
    if origin.as_deref().is_some_and(|value| value != allowed_origin)
        || fetch_site
            .as_deref()
            .is_some_and(|value| value != "same-origin" && value != "none")
    {
        return respond_json(stream, 403, json!({"error":"Requête inter-origine refusée."}));
    }
    if method == "POST" && !content_type.starts_with("application/json") {
        return respond_json(stream, 415, json!({"error":"Les requêtes POST doivent être en JSON."}));
    }
    if content_length > MAX_BODY {
        return respond(stream, 413, "application/json", r#"{"error":"Requête trop volumineuse (limite 64 Ko)."}"#);
    }
    let mut body = vec![0; content_length];
    reader.read_exact(&mut body).context("Corps HTTP incomplet")?;

    match (method, path) {
        ("GET", "/") => respond(stream, 200, "text/html; charset=utf-8", HTML),
        ("GET", "/api/state") => {
            let guard = shared.lock().map_err(|_| anyhow::anyhow!("État web indisponible"))?;
            let state = GameState::collect(&guard.config);
            respond_json(stream, 200, json!({"state": state}))
        }
        ("GET", "/api/models") => {
            let guard = shared.lock().map_err(|_| anyhow::anyhow!("État web indisponible"))?;
            let models = runtime.block_on(guard.client.list_models());
            match models {
                Ok(models) => respond_json(
                    stream,
                    200,
                    json!({"active": guard.config.model, "models": models.iter().map(|m| &m.name).collect::<Vec<_>>() }),
                ),
                Err(e) => respond_json(stream, 503, json!({"error": e.to_string()})),
            }
        }
        ("POST", "/api/chat") => {
            let input: ChatInput = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => return respond_json(stream, 400, json!({"error":"JSON de conversation invalide."})),
            };
            let message = input.message.trim();
            if message.is_empty() || message.len() > 8_000 {
                return respond_json(stream, 400, json!({"error":"Le message doit contenir de 1 à 8000 octets."}));
            }
            let mut guard = shared.lock().map_err(|_| anyhow::anyhow!("État web indisponible"))?;
            // Les outils proposés par le modèle restent en simulation dans cette route. Les commandes
            // qui affectent le jeu sont accessibles uniquement via les boutons/action POST explicites.
            let mut safe_config = guard.config.clone();
            safe_config.execution_mode = ExecutionMode::DryRun;
            let client = guard.client.clone();
            let result = runtime.block_on(guard.session.send_turn(&client, &safe_config, message, None));
            match result {
                Ok(reply) => respond_json(stream, 200, json!({"reply": reply})),
                Err(e) => respond_json(stream, 502, json!({"error": e.to_string()})),
            }
        }
        ("POST", "/api/action") => {
            let input: ActionInput = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => return respond_json(stream, 400, json!({"error":"Action JSON invalide ou non autorisée."})),
            };
            let guard = shared.lock().map_err(|_| anyhow::anyhow!("État web indisponible"))?;
            let mut action_config = guard.config.clone();
            // Un appui volontaire sur un bouton de commande est la confirmation explicite côté interface.
            action_config.execution_mode = ExecutionMode::Auto;
            let result = match input {
                ActionInput::TogglePause => actions::toggle_pause(&action_config),
                ActionInput::SetSpeed { direction, steps } if (1..=5).contains(&steps) && matches!(direction.as_str(), "faster" | "slower") => actions::set_game_speed(&action_config, &direction, steps),
                ActionInput::SetSpeed { .. } => return respond_json(stream, 400, json!({"error":"Vitesse invalide: direction faster/slower et steps entre 1 et 5."})),
                ActionInput::OpenPanel { panel } if valid_panel(&panel) => actions::open_panel(&action_config, &panel),
                ActionInput::OpenPanel { .. } => return respond_json(stream, 400, json!({"error":"Panneau CK3 non pris en charge."})),
            };
            match result {
                Ok(result) => respond_json(stream, 200, json!({"ok":result.ok,"dry_run":result.dry_run,"message":result.message})),
                Err(e) => respond_json(stream, 400, json!({"error":e.to_string()})),
            }
        }
        _ => respond_json(stream, 404, json!({"error":"Route inconnue."})),
    }
}

fn valid_panel(panel: &str) -> bool {
    matches!(panel, "character" | "realm" | "military" | "council" | "court" | "intrigue" | "factions" | "decisions" | "culture" | "faith")
}

fn respond_json(stream: TcpStream, status: u16, value: Value) -> Result<()> {
    let body = serde_json::to_string(&value)?;
    respond(stream, status, "application/json; charset=utf-8", &body)
}

fn respond(mut stream: TcpStream, status: u16, content_type: &str, body: &str) -> Result<()> {
    let reason = match status { 200 => "OK", 400 => "Bad Request", 404 => "Not Found", 413 => "Payload Too Large", 502 => "Bad Gateway", 503 => "Service Unavailable", _ => "Error" };
    write!(stream, "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_panels_to_known_ck3_ui() {
        assert!(valid_panel("military"));
        assert!(!valid_panel("../../etc/passwd"));
        assert!(!valid_panel("run_ck3_script"));
    }
    #[test]
    fn action_schema_rejects_unknown_commands() {
        assert!(serde_json::from_str::<ActionInput>(r#"{"action":"run_ck3_script","script":"add_gold = 1"}"#).is_err());
        assert!(serde_json::from_str::<ActionInput>(r#"{"action":"toggle_pause"}"#).is_ok());
    }
}
