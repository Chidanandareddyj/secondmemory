mod claims;
pub mod quota;
pub mod schema;

use crate::domain::{Episode, EpisodeSummary, ModelEntry, OpenRouterModel};

#[cfg(test)]
use crate::domain::THIN_TEXT_CHARS;
use crate::models::quota::{is_exhausted_body, parse_retry_after, Quota};
use crate::models::schema::{parse_episode_summaries, repair_prompt, summarizer_prompt};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone)]
// status/retry_after are carried for quota handling; not read yet.
#[allow(dead_code)]
pub struct ModelResponse {
    pub text: String,
    pub status: u16,
    pub retry_after: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct ModelError {
    pub status: u16,
    pub body: String,
    pub retry_after: Option<u64>,
}

impl ModelError {
    pub fn exhausted(&self) -> bool {
        is_exhausted_body(&self.body) || self.status == 402
    }
}

fn reasoning_model_request_timeout(provider: &str) -> Option<std::time::Duration> {
    matches!(provider, "openrouter" | "custom")
        .then(|| std::time::Duration::from_secs(100))
}

#[derive(Clone)]
pub struct OpenAiCompat {
    pub name: String,
    pub base_url: String,
    /// Explicit full endpoint used by custom OpenAI-compatible settings.
    pub chat_url: Option<String>,
    pub api_key: String,
    pub models: Vec<ModelEntry>,
    pub client: reqwest::Client,
    pub headers: Vec<(String, String)>,
}

impl OpenAiCompat {
    pub fn new(name: &str, base_url: &str, api_key: &str, models: Vec<ModelEntry>) -> Self {
        Self {
            name: name.into(),
            base_url: base_url.trim_end_matches('/').into(),
            chat_url: None,
            api_key: api_key.into(),
            models,
            client: reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().expect("HTTP client"),
            headers: vec![],
        }
    }

    pub fn with_chat_completions_url(mut self, url: &str) -> Self {
        self.chat_url = Some(url.trim().to_string());
        self
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn current_model(&self) -> Option<&ModelEntry> {
        self.models.first()
    }

    pub fn rotate(&mut self) {
        if self.models.len() > 1 {
            let first = self.models.remove(0);
            self.models.push(first);
        }
    }

    // Kept for image-attachment routing; no caller yet.
    #[allow(dead_code)]
    pub fn supports_images(&self) -> bool {
        self.current_model()
            .map(|m| m.supports_images)
            .unwrap_or(false)
    }

    pub async fn complete(&self, messages: &[ChatMessage]) -> Result<ModelResponse, ModelError> {
        let model = self
            .current_model()
            .ok_or_else(|| ModelError {
                status: 0,
                body: "no models configured".into(),
                retry_after: None,
            })?
            .id
            .clone();
        #[derive(Serialize)]
        struct Req<'a> {
            model: &'a str,
            messages: Vec<Msg<'a>>,
            temperature: f32,
            #[serde(skip_serializing_if = "Option::is_none")]
            reasoning: Option<Reasoning>,
        }
        #[derive(Serialize)]
        struct Reasoning {
            effort: &'static str,
        }
        #[derive(Serialize)]
        struct Msg<'a> {
            role: &'a str,
            content: &'a str,
        }
        let req = Req {
            model: &model,
            messages: messages
                .iter()
                .map(|m| Msg {
                    role: &m.role,
                    content: &m.content,
                })
                .collect(),
            temperature: 0.1,
            reasoning: (self.name == "openrouter").then_some(Reasoning { effort: "low" }),
        };
        let url = self
            .chat_url
            .clone()
            .unwrap_or_else(|| format!("{}/chat/completions", self.base_url));
        let mut builder = self
            .client
            .post(url)
            .bearer_auth(&self.api_key)
            .json(&req);
        // Hosted and custom OpenAI-compatible providers can send HTTP 200 and
        // keepalive spaces while a reasoning model is still generating. Allow
        // the body to finish before decoding instead of cutting it off at the
        // shorter default client timeout.
        if let Some(timeout) = reasoning_model_request_timeout(&self.name) {
            builder = builder.timeout(timeout);
        }
        for (name, value) in &self.headers {
            builder = builder.header(name, value);
        }
        let resp = builder.send().await.map_err(|e| ModelError {
            status: 0,
            body: e.to_string(),
            retry_after: None,
        })?;
        let status = resp.status().as_u16();
        let retry_after = parse_retry_after(
            resp.headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()),
        );
        let text = resp.text().await.map_err(|e| ModelError {
            status: if e.is_timeout() { 408 } else { 0 },
            body: "Incomplete model response".into(),
            retry_after,
        })?;
        if status >= 400 {
            return Err(ModelError {
                status,
                body: text,
                retry_after,
            });
        }
        #[derive(Deserialize)]
        struct Chat {
            #[serde(default)]
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: MsgOut,
        }
        #[derive(Deserialize)]
        struct MsgOut {
            #[serde(default)]
            content: Option<serde_json::Value>,
        }
        let parsed: Chat = serde_json::from_str(&text).map_err(|e| ModelError {
            status,
            body: e.to_string(),
            retry_after,
        })?;
        Ok(ModelResponse {
            text: parsed
                .choices
                .first()
                .map(|c| extract_message_content(c.message.content.as_ref()))
                .unwrap_or_default(),
            status,
            retry_after,
        })
    }
}

/// Extracts assistant text from an OpenAI-compatible `message.content` value,
/// which may be a string, null, or an array of content parts (`{"type":"text","text":"..."}`).
pub fn extract_message_content(content: Option<&serde_json::Value>) -> String {
    match content {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(parts)) => {
            let mut out = String::new();
            for part in parts {
                match part {
                    serde_json::Value::String(s) => out.push_str(s),
                    serde_json::Value::Object(_) => {
                        let kind = part.get("type").and_then(|v| v.as_str());
                        if matches!(kind, None | Some("text") | Some("output_text")) {
                            if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                                out.push_str(t);
                            }
                        }
                    }
                    _ => {}
                }
            }
            out
        }
        _ => String::new(),
    }
}

/// Fetches the OpenRouter model catalog and keeps only models that can produce text.
pub async fn fetch_openrouter_models(
    base_url: &str,
    api_key: &str,
) -> Result<Vec<OpenRouterModel>, ModelError> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| ModelError {
            status: 0,
            body: e.to_string(),
            retry_after: None,
        })?;
    let url = format!("{}/models", base_url.trim().trim_end_matches('/'));
    let resp = client
        .get(url)
        .bearer_auth(api_key)
        .header("HTTP-Referer", "https://github.com/secondmemory")
        .header("X-Title", "Second Memory")
        .send()
        .await
        .map_err(|e| ModelError {
            status: 0,
            body: e.to_string(),
            retry_after: None,
        })?;
    let status = resp.status().as_u16();
    let retry_after = parse_retry_after(
        resp.headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok()),
    );
    let text = resp.text().await.unwrap_or_default();
    if status >= 400 {
        return Err(ModelError {
            status,
            body: text.chars().take(2000).collect(),
            retry_after,
        });
    }
    parse_openrouter_models(&text).map_err(|e| ModelError {
        status,
        body: e,
        retry_after,
    })
}

#[derive(Deserialize)]
struct OpenRouterModelsResponse {
    #[serde(default)]
    data: Vec<RawOpenRouterModel>,
}

#[derive(Deserialize)]
struct RawOpenRouterModel {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    context_length: Option<u32>,
    #[serde(default)]
    architecture: Option<RawArchitecture>,
}

#[derive(Deserialize)]
struct RawArchitecture {
    #[serde(default)]
    modality: Option<String>,
    #[serde(default)]
    input_modalities: Option<Vec<String>>,
    #[serde(default)]
    output_modalities: Option<Vec<String>>,
}

fn parse_openrouter_models(text: &str) -> Result<Vec<OpenRouterModel>, String> {
    let parsed: OpenRouterModelsResponse =
        serde_json::from_str(text).map_err(|e| format!("Invalid OpenRouter models response: {e}"))?;
    let mut out = Vec::new();
    for raw in parsed.data {
        let arch = raw.architecture.as_ref();
        let outputs_text = match arch {
            Some(a) => {
                if let Some(out_mods) = &a.output_modalities {
                    out_mods.iter().any(|m| m.eq_ignore_ascii_case("text"))
                } else if let Some(modality) = &a.modality {
                    modality
                        .split("->")
                        .last()
                        .map(|seg| seg.to_ascii_lowercase().contains("text"))
                        .unwrap_or(false)
                } else {
                    true
                }
            }
            None => true,
        };
        if !outputs_text {
            continue;
        }
        let supports_images = match arch {
            Some(a) => {
                if let Some(in_mods) = &a.input_modalities {
                    in_mods.iter().any(|m| m.eq_ignore_ascii_case("image"))
                } else if let Some(modality) = &a.modality {
                    modality
                        .split("->")
                        .next()
                        .map(|seg| seg.to_ascii_lowercase().contains("image"))
                        .unwrap_or(false)
                } else {
                    false
                }
            }
            None => false,
        };
        let name = raw
            .name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| raw.id.clone());
        out.push(OpenRouterModel {
            id: raw.id,
            name,
            supports_images,
            context_length: raw.context_length,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Judge each episode alone, so one unsupported claim cannot discard the rest.
/// The caller schedules a retry for every episode missing from the result.
fn validate_summary_batch(
    episodes: &[Episode],
    values: Vec<(String, EpisodeSummary)>,
) -> Vec<(String, EpisodeSummary)> {
    values
        .into_iter()
        .filter_map(|(id, mut summary)| {
            let episode = episodes.iter().find(|episode| episode.id == id)?;
            crate::models::schema::validate_episode_summary(episode, &mut summary).ok()?;
            Some((id, summary))
        })
        .collect()
}

pub struct ProviderChain {
    pub providers: Vec<OpenAiCompat>,
    pub quotas: Vec<Quota>,
}

impl ProviderChain {
    pub fn active_name(&self) -> String {
        self.providers
            .first()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "retrieval-only".into())
    }

    pub fn note(&self) -> String {
        self.quotas
            .first()
            .map(|q| q.snapshot().note)
            .unwrap_or_else(|| "retrieval-only".into())
    }

    pub async fn complete(
        &mut self,
        messages: Vec<ChatMessage>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<String, ModelError> {
        if self.providers.is_empty() {
            return Err(ModelError {
                status: 0,
                body: "no providers".into(),
                retry_after: None,
            });
        }
        let mut last = ModelError {
            status: 0,
            body: "no providers".into(),
            retry_after: None,
        };
        for i in 0..self.providers.len() {
            if !self.quotas[i].allow(now, None) {
                last = ModelError {
                    status: 429,
                    body: "quota blocked".into(),
                    retry_after: None,
                };
                continue;
            }
            match self.providers[i].complete(&messages).await {
                Ok(r) => {
                    self.quotas[i].record_ok(now);
                    return Ok(r.text);
                }
                Err(e) => {
                    if e.status == 429 {
                        self.quotas[i].record_rate_limit(e.retry_after, now);
                        self.providers[i].rotate();
                    }
                    if e.exhausted() {
                        self.quotas[i].record_exhausted(&e.body);
                    }
                    last = e;
                }
            }
        }
        Err(last)
    }

    pub async fn summarize(
        &mut self,
        episodes: &[Episode],
        known_tasks: &[crate::domain::TrackedTask],
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<(String, EpisodeSummary)>, ModelError> {
        let prompt = summarizer_prompt(episodes, known_tasks);
        let mut raw = self
            .complete(
                vec![ChatMessage {
                    role: "user".into(),
                    content: prompt.clone(),
                }],
                now,
            )
            .await?;
        match parse_episode_summaries(&raw) {
            Ok(v) => Ok(validate_summary_batch(episodes, v)),
            Err(err) => {
                raw = self
                    .complete(
                        vec![ChatMessage {
                            role: "user".into(),
                            content: repair_prompt(&raw, &err),
                        }],
                        now,
                    )
                    .await?;
                let parsed = parse_episode_summaries(&raw).map_err(|e| ModelError {
                    // The provider answered, so this is not a connection failure.
                    status: 422,
                    body: e,
                    retry_after: None,
                })?;
                Ok(validate_summary_batch(episodes, parsed))
            }
        }
    }

}

#[cfg(test)]
pub fn should_attach_image(text: &str, supports_images: bool) -> bool {
    supports_images && text.chars().count() < THIN_TEXT_CHARS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::schema::parse_episode_summaries;

    #[test]
    fn one_repair_then_drop_logic() {
        assert!(parse_episode_summaries("not json").is_err());
        let ok = parse_episode_summaries(
            "{\"episodes\":[{\"id\":\"1\",\"summary\":\"x\",\"entities\":[],\"time_commitments\":[],\"durable_candidates\":[]}]}",
        );
        assert!(ok.is_ok());
    }

    #[test]
    fn image_only_when_thin() {
        assert!(should_attach_image("hi", true));
        assert!(!should_attach_image("hi", false));
        assert!(!should_attach_image(&"a".repeat(200), true));
    }

    #[test]
    fn hosted_and_custom_reasoning_models_share_the_longer_request_timeout() {
        let expected = Some(std::time::Duration::from_secs(100));
        assert_eq!(reasoning_model_request_timeout("openrouter"), expected);
        assert_eq!(reasoning_model_request_timeout("custom"), expected);
        assert_eq!(reasoning_model_request_timeout("zen"), None);
        assert_eq!(reasoning_model_request_timeout("gemini"), None);
    }

    #[test]
    fn extracts_content_string_null_and_parts() {
        assert_eq!(
            extract_message_content(Some(&serde_json::json!("hello"))),
            "hello"
        );
        assert_eq!(
            extract_message_content(Some(&serde_json::Value::Null)),
            ""
        );
        assert_eq!(extract_message_content(None), "");
        let parts = serde_json::json!([
            {"type": "text", "text": "{\"a\":"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,xx"}},
            {"type": "text", "text": "1}"}
        ]);
        assert_eq!(extract_message_content(Some(&parts)), "{\"a\":1}");
    }

    #[test]
    fn parses_and_filters_openrouter_models() {
        let body = r#"{
            "data": [
                {"id":"z/vision","name":"Vision","context_length":8192,
                 "architecture":{"input_modalities":["text","image"],"output_modalities":["text"]}},
                {"id":"a/audio","name":"Audio Only",
                 "architecture":{"output_modalities":["audio"]}},
                {"id":"b/embed","name":"Embedder",
                 "architecture":{"modality":"text->embeddings"}},
                {"id":"c/modality-text","name":"",
                 "architecture":{"modality":"text+image->text"}},
                {"id":"d/no-arch"},
                {"id":"e/text-in-only",
                 "architecture":{"input_modalities":["text"],"output_modalities":["text"]}},
                {"id":"f/name-fallback","name":null}
            ]
        }"#;
        let models = parse_openrouter_models(body).unwrap();
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "c/modality-text",
                "d/no-arch",
                "e/text-in-only",
                "f/name-fallback",
                "z/vision"
            ]
        );
        let c = &models[0];
        assert_eq!(c.name, "c/modality-text");
        assert!(c.supports_images);
        assert_eq!(c.context_length, None);
        let d = &models[1];
        assert_eq!(d.name, "d/no-arch");
        assert!(!d.supports_images);
        let e = &models[2];
        assert_eq!(e.name, "e/text-in-only");
        assert!(!e.supports_images);
        let f = &models[3];
        assert_eq!(f.name, "f/name-fallback");
        let z = &models[4];
        assert_eq!(z.name, "Vision");
        assert!(z.supports_images);
        assert_eq!(z.context_length, Some(8192));
        assert!(parse_openrouter_models("not json").is_err());
    }

    fn recv_request(server: &tiny_http::Server) -> Option<tiny_http::Request> {
        match server.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(Some(r)) => Some(r),
            _ => None,
        }
    }

    fn content_type_json() -> tiny_http::Header {
        tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap()
    }

    type CapturedRequest = (String, String, Vec<(String, String)>, String);

    fn capture_request(req: &mut tiny_http::Request) -> CapturedRequest {
        let method = req.method().as_str().to_string();
        let url = req.url().to_string();
        let headers = req
            .headers()
            .iter()
            .map(|h| {
                (
                    h.field.as_str().as_str().to_ascii_lowercase(),
                    h.value.as_str().to_string(),
                )
            })
            .collect::<Vec<_>>();
        let mut body = String::new();
        let _ = req.as_reader().read_to_string(&mut body);
        (method, url, headers, body)
    }

    fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
        headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    #[tokio::test]
    async fn fetch_openrouter_models_against_mock_server() {
        use std::sync::{Arc, Mutex};
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let port = server.server_addr().to_ip().unwrap().port();
        let captured = Arc::new(Mutex::new(Vec::<CapturedRequest>::new()));
        let server_thread = server.clone();
        let cap = captured.clone();
        let handle = std::thread::spawn(move || {
            let Some(mut req) = recv_request(&server_thread) else {
                return;
            };
            let taken = capture_request(&mut req);
            cap.lock().unwrap().push(taken);
            let payload = serde_json::json!({
                "data": [
                    {"id": "mock/vision", "name": "Vision Model", "context_length": 8192,
                     "architecture": {"modality": "text+image->text",
                                      "input_modalities": ["text", "image"],
                                      "output_modalities": ["text"]}},
                    {"id": "mock/embed", "name": "Embedder",
                     "architecture": {"input_modalities": ["text"], "output_modalities": ["embeddings"]}},
                    {"id": "mock/audio", "name": "Audio",
                     "architecture": {"output_modalities": ["audio"]}},
                    {"id": "mock/text", "context_length": 4096,
                     "architecture": {"modality": "text->text"}}
                ]
            })
            .to_string();
            let _ = req.respond(
                tiny_http::Response::from_string(payload).with_header(content_type_json()),
            );
        });
        let base = format!("http://127.0.0.1:{port}/api/v1/");
        let models = fetch_openrouter_models(&base, "sk-or-unit").await.unwrap();
        handle.join().unwrap();
        assert_eq!(
            models,
            vec![
                OpenRouterModel {
                    id: "mock/text".into(),
                    name: "mock/text".into(),
                    supports_images: false,
                    context_length: Some(4096),
                },
                OpenRouterModel {
                    id: "mock/vision".into(),
                    name: "Vision Model".into(),
                    supports_images: true,
                    context_length: Some(8192),
                },
            ]
        );
        let cap = captured.lock().unwrap();
        assert_eq!(cap.len(), 1);
        assert_eq!(cap[0].0, "GET");
        assert_eq!(cap[0].1, "/api/v1/models");
        assert_eq!(header_value(&cap[0].2, "authorization"), Some("Bearer sk-or-unit"));
        assert_eq!(
            header_value(&cap[0].2, "http-referer"),
            Some("https://github.com/secondmemory")
        );
        assert_eq!(header_value(&cap[0].2, "x-title"), Some("Second Memory"));
    }

    #[tokio::test]
    async fn openai_compat_sends_model_auth_and_custom_headers() {
        use std::sync::{Arc, Mutex};
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let port = server.server_addr().to_ip().unwrap().port();
        let captured = Arc::new(Mutex::new(Vec::<CapturedRequest>::new()));
        let server_thread = server.clone();
        let cap = captured.clone();
        let handle = std::thread::spawn(move || {
            let Some(mut req) = recv_request(&server_thread) else {
                return;
            };
            let taken = capture_request(&mut req);
            cap.lock().unwrap().push(taken);
            let payload = serde_json::json!({
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": [
                            {"type": "text", "text": "part1"},
                            {"type": "image_url", "image_url": {"url": "ignored"}},
                            {"type": "text", "text": "part2"}
                        ]
                    }
                }]
            })
            .to_string();
            let _ = req.respond(
                tiny_http::Response::from_string(payload).with_header(content_type_json()),
            );
        });
        let client = OpenAiCompat::new(
            "openrouter",
            &format!("http://127.0.0.1:{port}/api/v1"),
            "sk-or-secret",
            vec![ModelEntry {
                id: "mock/chosen-model".into(),
                supports_images: false,
            }],
        )
        .with_header("HTTP-Referer", "https://github.com/secondmemory")
        .with_header("X-Title", "Second Memory");
        let resp = client
            .complete(&[ChatMessage {
                role: "user".into(),
                content: "hello".into(),
            }])
            .await
            .unwrap();
        handle.join().unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.text, "part1part2");
        let cap = captured.lock().unwrap();
        assert_eq!(cap.len(), 1);
        assert_eq!(cap[0].0, "POST");
        assert_eq!(cap[0].1, "/api/v1/chat/completions");
        assert_eq!(
            header_value(&cap[0].2, "authorization"),
            Some("Bearer sk-or-secret")
        );
        assert_eq!(
            header_value(&cap[0].2, "http-referer"),
            Some("https://github.com/secondmemory")
        );
        assert_eq!(header_value(&cap[0].2, "x-title"), Some("Second Memory"));
        let body: serde_json::Value = serde_json::from_str(&cap[0].3).unwrap();
        assert_eq!(body["model"], "mock/chosen-model");
        assert_eq!(body["reasoning"]["effort"], "low");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "hello");
    }
}
