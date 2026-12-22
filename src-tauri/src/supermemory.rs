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
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .expect("HTTP client"),
        }
    }

    pub fn episode_payload(ep: &Episode, _tag: &str) -> serde_json::Value {
        let excerpt = ep
            .summary
            .as_ref()
            .map(|s| s.summary.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ep.text.trim());
        let id = format!("graph:{}", ep.id);
        let title: String = ep.window_title.chars().take(140).collect();
        let content = format!(
            "Observed on screen in {} — {}\n{}",
            ep.app,
            title,
            excerpt.chars().take(1000).collect::<String>()
        );
        json!({
            "id":id,"content":content,"taskType":"memory","date":ep.started_at,
            "metadata":{"source_id":id,"captured_at":ep.started_at,"kind":"episode","app":ep.app,
                "domain":ep.domain.as_deref().unwrap_or_default(),
                "url":ep.url.as_deref().and_then(safe_url).unwrap_or_default()}
        })
    }
    pub fn contract_payload(c: &MemoryContract, _container_tag: &str) -> serde_json::Value {
        json!({
            "content": c.content,
            "id": c.custom_id,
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
            usd: supermemory_cost_usd(tokens) * 5.0,
        }
    }

    pub async fn add(&self, payload: serde_json::Value) -> Result<(), String> {
        let id = payload["id"].as_str().ok_or("Missing document ID")?;
        // Reusing a caller ID with POST appends. After a timeout or crash,
        // reconcile the immutable capture with the server before retrying.
        let prior = self
            .request(reqwest::Method::GET, &["document", id], None)
            .await?;
        let doc = match prior {
            Some(d) => d,
            None => self
                .request(reqwest::Method::POST, &["document"], Some(&payload))
                .await?
                .ok_or("Missing namespace")?,
        };
        if doc["id"].as_str().is_none() {
            return Err("Missing document receipt".into());
        }
        if doc["status"] == "failed" || doc["system"]["status"] == "failed" {
            return Err("Document processing failed".into());
        }
        Ok(())
    }

    pub async fn search(&self, query: &str) -> Result<Vec<RetrievedMemory>, String> {
        let body = json!({"query":query,"searchMode":"hybrid","limit":8,"include":{"documents":true,"related":true,"forgotten":false}});
        let result = self
            .request(reqwest::Method::POST, &["search"], Some(&body))
            .await?
            .ok_or("Search unavailable")?;
        if !result["results"].is_array() {
            return Err("Invalid search response".into());
        }
        Ok(parse_search_results(&result))
    }

    pub async fn profile(&self) -> Result<Option<String>, String> {
        let val = self
            .request(reqwest::Method::POST, &["profile"], Some(&json!({})))
            .await?
            .ok_or("Profile unavailable")?;
        Ok(val
            .get("profile")
            .filter(|p| !p.is_null())
            .map(|p| p.to_string()))
    }

    pub async fn delete_ids(&self, ids: &[String]) -> Result<(), String> {
        for part in ids.chunks(100) {
            let reply = self
                .request(
                    reqwest::Method::DELETE,
                    &["document"],
                    Some(&json!({"ids":part})),
                )
                .await?
                .ok_or("Deletion unavailable")?;
            let mut count = reply["count"].as_u64().ok_or("Missing deletion receipt")?;
            for err in reply["errors"].as_array().into_iter().flatten() {
                if !err["error"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains("not found")
                {
                    return Err("Partial document deletion".into());
                }
                count += 1;
            }
            if count != part.len() as u64 {
                return Err("Incomplete deletion receipt".into());
            }
        }
        Ok(())
    }
    pub async fn forget_custom_id(&self, custom_id: &str) -> Result<(), String> {
        self.delete_ids(&[custom_id.to_owned()]).await
    }
    async fn request(
        &self,
        method: reqwest::Method,
        path: &[&str],
        body: Option<&serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, String> {
        let mut url = url::Url::parse(&self.base_url).map_err(|_| "Invalid service URL")?;
        if self.container_tag.trim().is_empty() || matches!(self.container_tag.as_str(), "." | "..")
        {
            return Err("Invalid namespace".into());
        }
        url.path_segments_mut()
            .map_err(|_| "Invalid service URL")?
            .pop_if_empty()
            .push("ns")
            .push(&self.container_tag)
            .extend(path);
        let mut req = self
            .client
            .request(method.clone(), url)
            .bearer_auth(&self.api_key);
        if let Some(data) = body {
            req = req.json(data)
        }
        let res = req
            .send()
            .await
            .map_err(|_| "Supermemory connection failed")?;
        let status = res.status();
        if status == reqwest::StatusCode::NOT_FOUND && method == reqwest::Method::GET {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(format!("Supermemory HTTP {}", status.as_u16()));
        }
        res.json()
            .await
            .map(Some)
            .map_err(|_| "Invalid Supermemory response".into())
    }
}

fn safe_url(value: &str) -> Option<String> {
    let mut url = url::Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}

pub fn parse_search_results(v: &serde_json::Value) -> Vec<RetrievedMemory> {
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            if item["isLatest"] == false || item["isForgotten"] == true {
                return None;
            }
            let id = item["id"]
                .as_str()
                .or_else(|| item["documentId"].as_str())?
                .to_string();
            let mut content = ["memory", "chunk", "content"]
                .iter()
                .find_map(|k| item[*k].as_str())
                .map(str::to_owned)
                .or_else(|| {
                    Some(
                        item["chunks"]
                            .as_array()?
                            .iter()
                            .filter_map(|c| c["content"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )
                })?;
            if id.is_empty() || content.trim().is_empty() {
                return None;
            }
            let included = &item["included"];
            let doc = &included["document"];
            let meta = |key: &str| {
                doc["metadata"][key]
                    .as_str()
                    .or_else(|| item["metadata"][key].as_str())
            };
            let custom_id = meta("source_id")
                .or_else(|| doc["id"].as_str())
                .or_else(|| item["documentId"].as_str())
                .map(str::to_owned);
            let score = item["similarity"]
                .as_f64()
                .or_else(|| item["score"].as_f64())
                .unwrap_or_default();
            // A relation may point at superseded or unrelated evidence. Only attach
            // extensions grounded in the same source; never surface replaced parents.
            if item["memory"].is_string() {
                let related = &included["related"];
                for edge in ["children", "parents"]
                    .iter()
                    .flat_map(|k| related[*k].as_array().into_iter().flatten())
                    .filter(|edge| {
                        edge["relation"] == "extends"
                            && edge["metadata"]["source_id"]
                                .as_str()
                                .is_some_and(|source| Some(source) == custom_id.as_deref())
                    })
                    .take(2)
                {
                    if let Some(fact) = edge["memory"].as_str() {
                        content.push_str("\nRelated detail: ");
                        content.extend(fact.chars().take(200));
                    }
                }
            }
            Some(RetrievedMemory {
                id,
                custom_id,
                content,
                score,
                url: meta("url").and_then(safe_url),
                captured_at: meta("captured_at")
                    .or_else(|| item["system"]["createdAt"].as_str())
                    .map(str::to_owned),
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
    fn payload_is_text_only_and_graph() {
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
        let p = SuperMemory::episode_payload(&ep, "test-tag");
        assert!(p.get("containerTag").is_none());
        assert_eq!(p["taskType"], "memory");
        assert!(p.get("image").is_none());
        assert!(p["content"].as_str().unwrap().contains("invoice"));
        assert_eq!(p["id"], "graph:e1");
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
    fn parses_chunked_document_search() {
        let v = json!({"results":[{"documentId":"episode:1","chunks":[{"content":"one"},{"content":"two"}],"score":0.8}]});
        let r = parse_search_results(&v);
        assert_eq!(r[0].id, "episode:1");
        assert_eq!(r[0].content, "one\ntwo");
    }

    #[test]
    fn search_parser() {
        let v = json!({"results":[{"id":"1","content":"hello","score":0.9,"metadata":{"url":"https://a.test","captured_at":"2026-01-01"}}]});
        let r = parse_search_results(&v);
        assert_eq!(r[0].id, "1");
        assert_eq!(r[0].url.as_deref(), Some("https://a.test/"));
    }

    #[test]
    fn v5_mixed_search_preserves_source_and_skips_superseded_facts() {
        let rows = parse_search_results(&json!({"results":[
            {"id":"old","isLatest":false,"memory":"old text"},
            {"id":"new","memory":"a fact","similarity":0.87,"included":{"document":{"id":"opaque","metadata":{"source_id":"graph:e1","url":"https://example.org/page?private=1#frag","captured_at":"2026-01-01"}},"related":{"parents":[{"relation":"updates","memory":"old text"},{"relation":"extends","memory":"more","metadata":{"source_id":"graph:e1"}}]}}},
            {"id":"chunk","chunk":"passage","metadata":{"source_id":"graph:e2"}}]}));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].custom_id.as_deref(), Some("graph:e1"));
        assert_eq!(rows[0].url.as_deref(), Some("https://example.org/page"));
        assert_eq!(rows[0].content, "a fact\nRelated detail: more");
        assert_eq!(rows[1].content, "passage");
    }
    #[tokio::test]
    async fn retry_checks_existing_document_before_append() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let mut sm = SuperMemory::new("key", "demo");
        sm.base_url = format!("http://{}", server.server_addr());
        let thread = std::thread::spawn(move || {
            for (method, status) in [("GET", 404), ("POST", 200), ("GET", 200), ("DELETE", 200)] {
                let req = server
                    .recv_timeout(std::time::Duration::from_secs(8))
                    .unwrap()
                    .unwrap();
                assert_eq!(req.method().as_str(), method);
                assert!(req.url().starts_with("/ns/demo/document"));
                req.respond(
                    tiny_http::Response::from_string(if method == "DELETE" {
                        r#"{"count":1}"#
                    } else {
                        r#"{"id":"graph:e1","status":"done"}"#
                    })
                    .with_status_code(status),
                )
                .unwrap();
            }
        });
        for _ in 0..2 {
            sm.add(json!({"id":"graph:e1","content":"demo"}))
                .await
                .unwrap();
        }
        sm.delete_ids(&["graph:e1".into()]).await.unwrap();
        thread.join().unwrap();
    }
}
