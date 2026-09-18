pub mod quota;
pub mod schema;

use crate::domain::{
    CurrentContext, Episode, EpisodeSummary, ModelEntry, RecommendationDecision, RetrievedMemory,
    THIN_TEXT_CHARS,
};
use crate::models::quota::{is_exhausted_body, parse_retry_after, Quota};
use crate::models::schema::{
    judge_prompt, parse_episode_summaries, parse_recommendation, repair_prompt, summarizer_prompt,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone)]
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

#[derive(Clone)]
pub struct OpenAiCompat {
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub models: Vec<ModelEntry>,
    pub client: reqwest::Client,
}

impl OpenAiCompat {
    pub fn new(name: &str, base_url: &str, api_key: &str, models: Vec<ModelEntry>) -> Self {
        Self {
            name: name.into(),
            base_url: base_url.trim_end_matches('/').into(),
            api_key: api_key.into(),
            models,
            client: reqwest::Client::new(),
        }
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
        };
        let url = format!("{}/chat/completions", self.base_url);
        let resp = self
            .client
            .post(url)
            .bearer_auth(&self.api_key)
            .json(&req)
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
                body: text,
                retry_after,
            });
        }
        #[derive(Deserialize)]
        struct Chat {
            choices: Vec<Choice>,
        }
        #[derive(Deserialize)]
        struct Choice {
            message: MsgOut,
        }
        #[derive(Deserialize)]
        struct MsgOut {
            content: Option<String>,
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
                .and_then(|c| c.message.content.clone())
                .unwrap_or_default(),
            status,
            retry_after,
        })
    }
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
        role_budget: Option<u32>,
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
            if !self.quotas[i].allow(now, role_budget) {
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
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<(String, EpisodeSummary)>, ModelError> {
        let prompt = summarizer_prompt(episodes);
        let mut raw = self
            .complete(
                vec![ChatMessage {
                    role: "user".into(),
                    content: prompt.clone(),
                }],
                None,
                now,
            )
            .await?;
        match parse_episode_summaries(&raw) {
            Ok(v) => Ok(v),
            Err(err) => {
                raw = self
                    .complete(
                        vec![ChatMessage {
                            role: "user".into(),
                            content: repair_prompt(&raw, &err),
                        }],
                        None,
                        now,
                    )
                    .await?;
                parse_episode_summaries(&raw).map_err(|e| ModelError {
                    status: 0,
                    body: e,
                    retry_after: None,
                })
            }
        }
    }

    pub async fn judge(
        &mut self,
        ctx: &CurrentContext,
        profile: Option<&str>,
        candidates: &[RetrievedMemory],
        few_shot: &[(String, String)],
        budget: u32,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<RecommendationDecision, ModelError> {
        let prompt = judge_prompt(ctx, profile, candidates, few_shot);
        let mut raw = self
            .complete(
                vec![ChatMessage {
                    role: "user".into(),
                    content: prompt,
                }],
                Some(budget),
                now,
            )
            .await?;
        match parse_recommendation(&raw) {
            Ok(v) => Ok(v),
            Err(err) => {
                raw = self
                    .complete(
                        vec![ChatMessage {
                            role: "user".into(),
                            content: repair_prompt(&raw, &err),
                        }],
                        Some(budget),
                        now,
                    )
                    .await?;
                parse_recommendation(&raw).map_err(|e| ModelError {
                    status: 0,
                    body: e,
                    retry_after: None,
                })
            }
        }
    }
}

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
}
