use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct OllamaClient {
    base_url: String,
    http: reqwest::Client,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TagsResponse {
    #[serde(default)]
    pub models: Vec<OllamaModelInfo>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OllamaModelInfo {
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub details: Option<OllamaModelDetails>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct OllamaModelDetails {
    #[serde(default)]
    pub family: Option<String>,
    #[serde(default)]
    pub parameter_size: Option<String>,
    #[serde(default)]
    pub quantization_level: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: content.into(),
            images: None,
            tool_calls: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            images: None,
            tool_calls: None,
        }
    }

    pub fn user_with_image(content: impl Into<String>, base64_png: String) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            images: Some(vec![base64_png]),
            tool_calls: None,
        }
    }

    pub fn assistant(content: impl Into<String>, tool_calls: Option<Vec<ToolCall>>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            images: None,
            tool_calls,
        }
    }

    pub fn tool(content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            images: None,
            tool_calls: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub function: ToolCallFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallFunction {
    pub name: String,
    #[serde(default)]
    pub arguments: Value,
}

impl ToolCallFunction {
    /// Convertit `arguments` en objet JSON même si le modèle l'a renvoyé en chaîne JSON.
    pub fn parsed_args(&self) -> Value {
        match &self.arguments {
            Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Object(Default::default())),
            Value::Null => Value::Object(Default::default()),
            other => other.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatOptions {
    pub temperature: f32,
    pub num_ctx: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<ChatOptions>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChatResponse {
    pub message: ChatMessage,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub error: Option<String>,
}

impl OllamaClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(300))
            .build()
            .context("Impossible d'initialiser le client HTTP local pour Ollama")?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub async fn list_models(&self) -> Result<Vec<OllamaModelInfo>> {
        let url = format!("{}/api/tags", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("Ollama injoignable sur {url}. Lance `ollama serve`."))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            anyhow::bail!("Ollama /api/tags HTTP {status}: {body}");
        }
        let parsed: TagsResponse = resp
            .json()
            .await
            .context("Réponse JSON invalide depuis Ollama /api/tags")?;
        Ok(parsed.models)
    }

    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatResponse> {
        let url = format!("{}/api/chat", self.base_url);
        let resp = self
            .http
            .post(&url)
            .json(req)
            .send()
            .await
            .with_context(|| format!("Erreur d'appel vers Ollama {url}"))?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            anyhow::bail!("Ollama /api/chat HTTP {status}: {body}");
        }
        let parsed: ChatResponse = serde_json::from_str(&body)
            .with_context(|| format!("Réponse /api/chat illisible: {body}"))?;
        if let Some(err) = &parsed.error {
            anyhow::bail!("Ollama erreur: {err}");
        }
        Ok(parsed)
    }

    pub fn is_tools_unsupported_error(err: &str) -> bool {
        let lower = err.to_ascii_lowercase();
        lower.contains("does not support tools")
            || lower.contains("tool calling is not supported")
            || lower.contains("tools are not supported")
    }
}

/// Détecte heuristiquement si un modèle Ollama est capable de vision (images).
pub fn looks_like_vision_model(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.contains("llava")
        || l.contains("-vl")
        || l.contains("qwen2.5vl")
        || l.contains("qwen3-vl")
        || l.contains("vision")
        || l.contains("minicpm-v")
        || l.contains("gemma3")
        || l.contains("moondream")
}

/// Extrait des blocs d'action JSON fallback (` ```ck3-action ... ``` `) pour les modèles sans tool-calling natif.
pub fn extract_fallback_action_blocks(text: &str) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let marker = "```ck3-action";
    let mut rest = text;
    while let Some(start) = rest.find(marker) {
        let after = &rest[start + marker.len()..];
        if let Some(end) = after.find("```") {
            let block = after[..end].trim();
            if let Ok(val) = serde_json::from_str::<Value>(block) {
                if let Some(name) = val.get("tool").or_else(|| val.get("name")).and_then(|v| v.as_str()) {
                    let args = val
                        .get("arguments")
                        .or_else(|| val.get("args"))
                        .cloned()
                        .unwrap_or_else(|| Value::Object(Default::default()));
                    out.push((name.to_string(), args));
                }
            }
            rest = &after[end + 3..];
        } else {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fallback_action_extraction() {
        let msg = "Je te conseille de mettre en pause.\n```ck3-action\n{\"tool\":\"toggle_pause\",\"arguments\":{}}\n```\nOn analyse ensuite.";
        let actions = extract_fallback_action_blocks(msg);
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].0, "toggle_pause");
    }

    #[test]
    fn test_vision_model_heuristic() {
        assert!(looks_like_vision_model("llava:13b"));
        assert!(looks_like_vision_model("qwen2.5vl:7b"));
        assert!(looks_like_vision_model("gemma3:12b"));
        assert!(!looks_like_vision_model("qwen2.5:14b"));
    }
}
