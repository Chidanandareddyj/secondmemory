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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentReceipt {
    pub id: String,
    pub indexing_status: String,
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

    /// Build a cloud document exclusively from validated, structured output.
    /// Raw captures, titles, URLs and exact evidence never leave the device.
    pub fn episode_payload(ep: &Episode, tag: &str) -> Option<serde_json::Value> {
        let summary = ep.summary.as_ref()?;
        let activity = summary.summary.trim();
        if activity.is_empty() || tag.trim().is_empty() {
            return None;
        }
        let id = format!("memory:{}", ep.id);
        let mut content = format!("Activity: {}", activity.chars().take(500).collect::<String>());
        for fact in &summary.facts {
            content.push_str(&format!(
                "\n{}: {}",
                fact.kind,
                fact.text.chars().take(500).collect::<String>()
            ));
        }
        if let Some(intent) = summary.inferred_intent.as_deref().filter(|v| !v.trim().is_empty()) {
            content.push_str(&format!(
                "\nInferred intent (uncertain): {}",
                intent.chars().take(300).collect::<String>()
            ));
        }
        for task in &summary.tasks {
            content.push_str(&format!(
                "\nTask ({}): {}{}",
                task.status,
                task.text.chars().take(300).collect::<String>(),
                task.due_at.as_deref().map(|due| format!("; due {due}")).unwrap_or_default()
            ));
        }
        Some(json!({
            "id":id,"content":content,"taskType":"memory","date":ep.started_at,
            "metadata":{"source_id":id,"collection_id":tag,"captured_at":ep.started_at,
                "kind":"structured_memory"}
        }))
    }
    pub fn contract_payload(c: &MemoryContract, container_tag: &str) -> serde_json::Value {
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
                "kind": "contract",
                "collection_id": container_tag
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
        self.add_with_receipt(payload).await.map(|_| ())
    }

    pub async fn add_with_receipt(
        &self,
        payload: serde_json::Value,
    ) -> Result<DocumentReceipt, String> {
        let id = payload["id"].as_str().ok_or("Missing document ID")?;
        // Reusing a caller ID with POST appends. After a timeout or crash,
        // reconcile the immutable structured memory before retrying.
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
        // Acceptance and indexing are separate outcomes. A failed document is
        // still uploaded; callers record the indexing state without re-uploading.
        receipt_from_document(&doc)
    }

    /// Replace the canonical content to request one bounded reprocessing pass.
    pub async fn reprocess_document(
        &self,
        id: &str,
        mut payload: serde_json::Value,
    ) -> Result<DocumentReceipt, String> {
        payload
            .as_object_mut()
            .ok_or("Invalid document payload")?
            .remove("id");
        self.request(reqwest::Method::PATCH, &["document", id], Some(&payload))
            .await?
            .as_ref()
            .map(receipt_from_document)
            .transpose()?
            .ok_or_else(|| "Missing document receipt".into())
    }

    pub async fn document_status(&self, id: &str) -> Result<Option<DocumentReceipt>, String> {
        self.request(reqwest::Method::GET, &["document", id], None)
            .await?
            .as_ref()
            .map(receipt_from_document)
            .transpose()
    }

    pub async fn search(&self, query: &str) -> Result<Vec<RetrievedMemory>, String> {
        self.search_with_mode(query, "hybrid").await
    }

    pub async fn search_with_mode(
        &self,
        query: &str,
        mode: &str,
    ) -> Result<Vec<RetrievedMemory>, String> {
        if query.trim().is_empty() || !matches!(mode, "hybrid" | "memories") {
            return Ok(vec![]);
        }
        let body = json!({"query":query,"searchMode":mode,"limit":8,"include":{"documents":true,"related":true,"forgotten":false}});
        let result = self
            .request(reqwest::Method::POST, &["search"], Some(&body))
            .await?
            .ok_or("Search unavailable")?;
        if !result["results"].is_array() {
            return Err("Invalid search response".into());
        }
        Ok(parse_search_results_in_collection(&result, &self.container_tag))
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

fn receipt_from_document(doc: &serde_json::Value) -> Result<DocumentReceipt, String> {
    let id = doc["id"]
        .as_str()
        .or_else(|| doc["documentId"].as_str())
        .ok_or("Missing document receipt")?
        .to_string();
    let status = doc["status"]
        .as_str()
        .or_else(|| doc["system"]["status"].as_str())
        .unwrap_or("pending")
        .to_ascii_lowercase();
    Ok(DocumentReceipt {
        id,
        indexing_status: status,
    })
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

#[cfg(test)]
pub fn parse_search_results(v: &serde_json::Value) -> Vec<RetrievedMemory> {
    parse_search_results_in_collection(v, "")
}

pub fn parse_search_results_in_collection(
    v: &serde_json::Value,
    collection: &str,
) -> Vec<RetrievedMemory> {
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            if item["isLatest"] == false || item["isForgotten"] == true {
                return None;
            }
            let included = &item["included"];
            let doc = &included["document"];
            if !collection.is_empty() {
                let item_collection = doc["metadata"]["collection_id"]
                    .as_str()
                    .or_else(|| item["metadata"]["collection_id"].as_str());
                if item_collection != Some(collection) {
                    return None;
                }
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

    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "Live Supermemory: read-only reuse of the retained synthetic document"]
    async fn live_synthetic_namespace_reuse() -> Result<(), String> {
        use rusqlite::{Connection, OpenFlags, OptionalExtension};
        assert_eq!(
            std::env::var("SECOND_MEMORY_SYNTHETIC_REUSE").as_deref(),
            Ok("1")
        );
        const NAMESPACE: &str = "sm-test-9bfcc88183e04d58af9b1e094ee2ae53";
        const DOCUMENT: &str = "memory:018d8893-222b-4a7a-bd9b-85e82cde03dd";
        let key = {
            let path = std::path::PathBuf::from(
                std::env::var_os("LOCALAPPDATA").ok_or("Missing LOCALAPPDATA")?,
            )
            .join("secondmemory")
            .join("state.db");
            let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|_| "Cannot open app state read-only")?;
            let value = |key: &str| -> Result<Option<String>, String> {
                db.query_row("SELECT v FROM kv WHERE k=?1", [key], |row| row.get(0))
                    .optional()
                    .map_err(|_| "Cannot read app preflight state".into())
            };
            if value("consented")?.as_deref() != Some("1")
                || value("paused")?.as_deref() != Some("0")
            {
                eprintln!("Skipped live Supermemory check: app consent/capture is disabled");
                return Ok(());
            }
            if value("graph_enabled")?.as_deref().unwrap_or("1") != "1" {
                eprintln!("Skipped live Supermemory check: cloud sync is disabled");
                return Ok(());
            }
            let Some(protected) = value("sm_key")?.filter(|value| !value.is_empty()) else {
                eprintln!("Skipped live Supermemory check: missing app credential");
                return Ok(());
            };
            match crate::crypto::unprotect_text(&protected) {
                Ok(key) if !key.is_empty() => key,
                _ => {
                    eprintln!("Skipped live Supermemory check: app credential is unavailable");
                    return Ok(());
                }
            }
        };
        let sm = SuperMemory::new(&key, NAMESPACE);
        let receipt = sm
            .document_status(DOCUMENT)
            .await?
            .ok_or("Retained synthetic document is missing")?;
        assert_eq!(receipt.id, DOCUMENT);
        let matched = |m: &RetrievedMemory| {
            m.custom_id.as_deref() == Some(DOCUMENT)
                && m.captured_at.is_some()
                && m.content.to_lowercase().contains("cobalt")
        };
        let query = "Which paint did I select for the Arcturus workshop?";
        let results = sm.search(query).await?;
        assert!(results.iter().any(&matched));
        eprintln!("Hybrid retrieval and local provenance mapping confirmed");
        let facts = sm.search_with_mode(query, "memories").await?;
        if facts.iter().any(&matched) {
            eprintln!("Memory retrieval and local provenance mapping confirmed");
        } else {
            eprintln!("Memory search succeeded but returned no extracted facts for the synthetic document");
        }
        Ok(())
    }

    fn synthetic_episode() -> Episode {
        Episode {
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
            summary: Some(crate::domain::EpisodeSummary {
                summary: "Reviewed a vendor invoice decision".into(),
                entities: vec![],
                time_commitments: vec![],
                durable_candidates: vec![],
                search_description: Some("vendor invoice decision".into()),
                inferred_intent: None,
                facts: vec![crate::domain::GroundedFact {
                    text: "The subscription was rejected because of cost".into(),
                    evidence: "invoice due Friday".into(),
                    observation_ids: vec!["e1".into()],
                    kind: "decision".into(),
                }],
                tasks: vec![],
            }),
            ingested: false,
        }
    }

    #[test]
    fn payload_is_text_only_and_graph() {
        let ep = synthetic_episode();
        let p = SuperMemory::episode_payload(&ep, "test-tag").unwrap();
        assert!(p.get("containerTag").is_none());
        assert_eq!(p["taskType"], "memory");
        assert!(p.get("image").is_none());
        let content = p["content"].as_str().unwrap();
        assert!(content.contains("rejected because of cost"));
        assert!(!content.contains("invoice due Friday"));
        let serialized = p.to_string();
        assert!(!serialized.contains("Pay"));
        assert!(!serialized.contains("https://ex.test"));
        assert!(p["metadata"].get("app").is_none());
        assert!(p["metadata"].get("url").is_none());
        assert_eq!(p["id"], "memory:e1");
        let cost = SuperMemory::token_cost(&p);
        assert!(cost.tokens > 0);
        assert!(cost.usd > 0.0);
        let mut unsummarized = ep;
        unsummarized.summary = None;
        assert!(SuperMemory::episode_payload(&unsummarized, "test-tag").is_none());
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
    #[test]
    fn collection_parser_rejects_cross_collection_and_untagged_results() {
        let result = |id: &str, collection: Option<&str>| {
            json!({"id":id,"content":"structured fact","metadata":{"collection_id":collection}})
        };
        let rows = parse_search_results_in_collection(
            &json!({"results":[result("fresh",Some("fresh")),result("old",Some("old")),result("untagged",None)]}),
            "fresh",
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "fresh");
    }

    #[tokio::test]
    async fn memory_and_hybrid_search_use_the_same_fresh_namespace() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let mut sm = SuperMemory::new("key", "fresh-collection");
        sm.base_url = format!("http://{}", server.server_addr());
        let handle = std::thread::spawn(move || {
            for expected in ["memories", "hybrid"] {
                let mut request = server
                    .recv_timeout(std::time::Duration::from_secs(8))
                    .unwrap()
                    .unwrap();
                assert_eq!(request.url(), "/ns/fresh-collection/search");
                let mut body = String::new();
                request.as_reader().read_to_string(&mut body).unwrap();
                let body: serde_json::Value = serde_json::from_str(&body).unwrap();
                assert_eq!(body["searchMode"], expected);
                assert_eq!(
                    body["include"],
                    json!({"documents":true,"related":true,"forgotten":false})
                );
                assert_eq!(body["query"], "processed synthetic task");
                let response = json!({"results":[
                    {"id":"current","content":"current structured fact","metadata":{"collection_id":"fresh-collection"}},
                    {"id":"historical","content":"old raw fact","metadata":{"collection_id":"old-collection"}}
                ]});
                request
                    .respond(tiny_http::Response::from_string(response.to_string()))
                    .unwrap();
            }
        });
        for mode in ["memories", "hybrid"] {
            let rows = sm
                .search_with_mode("processed synthetic task", mode)
                .await
                .unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, "current");
        }
        handle.join().unwrap();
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
