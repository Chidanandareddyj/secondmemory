use crate::domain::{
    estimate_tokens, supermemory_cost_usd, Episode, MemoryContract, RetrievedMemory,
};
use serde_json::json;

#[derive(Clone)]
pub struct SuperMemory {
    pub base_url: String,
    pub api_key: String,
    pub container_tag: String,
    client: reqwest::Client,
}

#[derive(Debug)]
pub struct IngestResult {
    pub tokens: u32,
    pub usd: f64,
}

impl SuperMemory {
    pub fn new(api_key: &str, container_tag: &str) -> Self {
        Self {
            base_url: "https://api.supermemory.ai".into(),
            api_key: api_key.into(),
            container_tag: container_tag.into(),
            client: reqwest::Client::new(),
        }
    }

    pub fn episode_payload(ep: &Episode) -> serde_json::Value {
        let summary = ep
            .summary
            .as_ref()
            .map(|s| s.summary.as_str())
            .unwrap_or("");
        let content = format!(
            "app: {}\ndomain: {}\ntitle: {}\nsummary: {}\ntext:\n{}",
            ep.app,
            ep.domain.clone().unwrap_or_default(),
            ep.window_title,
            summary,
            ep.text
        );
        json!({
            "content": content,
            "customId": format!("episode:{}", ep.id),
            "containerTag": "secondmemory",
            "taskType": "superrag",
            "metadata": {
                "captured_at": ep.started_at,
                "app": ep.app,
                "domain": ep.domain.clone().unwrap_or_default(),
                "url": ep.url.clone().unwrap_or_default(),
                "kind": "episode"
            }
        })
    }

    pub fn contract_payload(c: &MemoryContract, container_tag: &str) -> serde_json::Value {
        json!({
            "content": c.content,
            "customId": c.custom_id,
            "containerTag": container_tag,
            "taskType": "memory",
            "metadata": {
                "triggers": c.triggers.join(","),
                "provenance": c.provenance,
                "confidence": c.confidence,
                "expiry": c.expiry.clone().unwrap_or_default(),
                "version": c.version,
                "kind": "contract"
            }
        })
    }

    pub fn token_cost(payload: &serde_json::Value) -> IngestResult {
        let content = payload
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let tokens = estimate_tokens(content);
        IngestResult {
            tokens,
            usd: supermemory_cost_usd(tokens),
        }
    }

    pub async fn add(&self, payload: serde_json::Value) -> Result<(), String> {
        self.post("/v3/documents", payload).await
    }

    pub async fn search(
        &self,
        query: &str,
        app: Option<&str>,
        domain: Option<&str>,
    ) -> Result<Vec<RetrievedMemory>, String> {
        let body = json!({
            "q": query,
            "containerTag": self.container_tag,
            "limit": 8,
            "filters": {
                "app": app,
                "domain": domain
            }
        });
        let v = self.post_json("/v3/search", body).await?;
        Ok(parse_search_results(&v))
    }

    pub async fn profile(&self) -> Result<Option<String>, String> {
        match self.get_json("/v3/profile").await {
            Ok(v) => Ok(v
                .get("profile")
                .and_then(|p| p.as_str())
                .map(|s| s.to_string())
                .or_else(|| Some(v.to_string()))),
            Err(_) => Ok(None),
        }
    }

    pub async fn delete_ids(&self, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        self.post(
            "/v3/documents/deleteBulk",
            json!({ "customIds": ids }),
        )
        .await
    }

    pub async fn forget_custom_id(&self, custom_id: &str) -> Result<(), String> {
        self.delete_ids(&[custom_id.to_string()]).await
    }

    async fn post(&self, path: &str, body: serde_json::Value) -> Result<(), String> {
        self.post_json(path, body).await.map(|_| ())
    }

    async fn post_json(&self, path: &str, body: serde_json::Value) -> Result<serde_json::Value, String> {
        let url = format!("{}{path}", self.base_url);
        let resp = self
            .client
            .post(url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .json(&body)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("{status}: {text}"));
        }
        if text.trim().is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(&text).or_else(|_| Ok(json!({"raw": text})))
    }

    async fn get_json(&self, path: &str) -> Result<serde_json::Value, String> {
        let url = format!("{}{path}", self.base_url);
        let resp = self
            .client
            .get(url)
            .header("Authorization", format!("Bearer {}", self.api_key))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let text = resp.text().await.unwrap_or_default();
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }
}

pub fn parse_search_results(v: &serde_json::Value) -> Vec<RetrievedMemory> {
    let arr = v
        .get("results")
        .or_else(|| v.get("memories"))
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    arr.into_iter()
        .filter_map(|item| {
            let content = item
                .get("content")
                .or_else(|| item.get("memory"))
                .and_then(|x| x.as_str())?
                .to_string();
            let id = item
                .get("id")
                .or_else(|| item.get("documentId"))
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let custom_id = item
                .get("customId")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            let score = item
                .get("score")
                .or_else(|| item.get("similarity"))
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            let meta = item.get("metadata");
            Some(RetrievedMemory {
                id,
                custom_id,
                content,
                score,
                url: meta
                    .and_then(|m| m.get("url"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string()),
                captured_at: meta
                    .and_then(|m| m.get("captured_at"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string()),
            })
        })
        .collect()
}

pub fn sm_budget_state(used_usd: f64, cap: f64) -> (f64, bool, bool) {
    let ratio = if cap <= 0.0 { 1.0 } else { used_usd / cap };
    (ratio, ratio >= 0.8, ratio >= 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Episode;

    #[test]
    fn payload_is_text_only_and_superrag() {
        let ep = Episode {
            id: "e1".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            ended_at: "2026-01-01T00:01:00Z".into(),
            app: "edge".into(),
            window_title: "Pay".into(),
            url: Some("https://ex.test".into()),
            domain: Some("ex.test".into()),
            text: "invoice due Friday".into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: "h".into(),
            summary: None,
            ingested: false,
        };
        let p = SuperMemory::episode_payload(&ep);
        assert_eq!(p["taskType"], "superrag");
        assert!(p.get("image").is_none());
        assert!(p["content"].as_str().unwrap().contains("invoice"));
        assert_eq!(p["customId"], "episode:e1");
        let cost = SuperMemory::token_cost(&p);
        assert!(cost.tokens > 0);
        assert!(cost.usd > 0.0);
    }

    #[test]
    fn budget_warns_and_pauses() {
        let (_, warn, stop) = sm_budget_state(4.0, 5.0);
        assert!(warn && !stop);
        let (r, _, stop) = sm_budget_state(5.1, 5.0);
        assert!(stop && r > 1.0);
    }

    #[test]
    fn search_parser() {
        let v = json!({"results":[{"id":"1","content":"hello","score":0.9,"metadata":{"url":"https://a.test","captured_at":"2026-01-01"}}]});
        let r = parse_search_results(&v);
        assert_eq!(r[0].id, "1");
        assert_eq!(r[0].url.as_deref(), Some("https://a.test"));
    }
}
