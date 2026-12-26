//! Synthetic recall replay support, compiled only for tests.
//!
//! This module deliberately contains no recommendation logic. It loads the
//! fixtures, adapts permitted synthetic surfaces to production observations,
//! records observed outcomes, counts loopback provider requests, and invokes
//! the reference scorer. The production adapter supplies every card/silence
//! decision; fixture card expectations are never an input to the recorder.

use crate::domain::{Episode, EpisodeSummary, ExtractedTask, Observation};
use crate::pipeline::App;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayPolicy {
    Scripted,
    Eager,
    Live,
}

impl ReplayPolicy {
    fn from_env() -> Result<Self, String> {
        match std::env::var("SECOND_MEMORY_REPLAY_POLICY").as_deref() {
            Ok("scripted") | Err(std::env::VarError::NotPresent) => Ok(Self::Scripted),
            Ok("eager") => Ok(Self::Eager),
            Ok("live") => Ok(Self::Live),
            Ok(other) => Err(format!("unknown replay policy {other}")),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err("replay policy must be valid UTF-8".into())
            }
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Scripted => "scripted",
            Self::Eager => "eager",
            Self::Live => "live",
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Expectation {
    Positive,
    Silence,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ManifestEntry {
    pub id: String,
    pub file: String,
    pub scenario: String,
    pub plan_row: u8,
    pub expectation: Expectation,
    pub paired_with: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    schema_version: u32,
    synthetic: bool,
    fixtures: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MemorySeed {
    pub id: String,
    pub kind: String,
    pub summary: String,
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TaskSeed {
    pub id: String,
    pub text: String,
    pub owner: String,
    pub state: String,
    pub due_at: Option<DateTime<Utc>>,
    pub evidence_ids: Vec<String>,
    pub estimated_effort: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Observation,
    Action,
    Tick,
    Offline,
    Online,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Probe {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SyntheticStep {
    pub id: String,
    pub at_ms: f64,
    pub kind: StepKind,
    pub app: String,
    pub surface: String,
    pub activity: String,
    pub window_title: String,
    pub url: Option<String>,
    pub domain: Option<String>,
    pub permitted: bool,
    pub private: bool,
    pub offline: bool,
    pub visible_text: Vec<String>,
    pub probes: Vec<Probe>,
    pub observation_id: Option<String>,
}

impl SyntheticStep {
    pub fn accepts_visible_text(&self) -> bool {
        matches!(self.kind, StepKind::Observation | StepKind::Action)
            && self.permitted
            && !self.private
    }

    /// Convert a permitted synthetic surface to the same observation type used
    /// by production. Denied/private text is never copied into an Observation.
    pub fn to_observation(&self, now: DateTime<Utc>) -> Option<Observation> {
        if !self.accepts_visible_text() {
            return None;
        }
        let visible_text = self.visible_text.join("\n");
        let content_hash = crate::episodes::hash_text(&format!(
            "{}|{}|{}|{}",
            self.app,
            self.url.as_deref().unwrap_or_default(),
            self.window_title,
            visible_text
        ));
        Some(Observation {
            id: self
                .observation_id
                .clone()
                .unwrap_or_else(|| format!("replay-step:{}", self.id)),
            captured_at: now.to_rfc3339(),
            app: self.app.clone(),
            window_title: self.window_title.clone(),
            url: self.url.clone(),
            domain: self.domain.clone(),
            visible_text,
            headings: Vec::new(),
            roles: vec![self.surface.clone()],
            screenshot_png: None,
            ocr_text: None,
            content_hash,
            perceptual_hash: None,
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Fixture {
    pub schema_version: u32,
    pub id: String,
    pub title: String,
    pub scenario: String,
    pub plan_row: u8,
    pub expectation: Expectation,
    pub paired_with: Option<String>,
    pub synthetic: bool,
    pub description: String,
    pub provenance: String,
    pub start_at: DateTime<Utc>,
    pub duration_ms: f64,
    pub memory_seed: Vec<MemorySeed>,
    pub tasks: Vec<TaskSeed>,
    pub steps: Vec<SyntheticStep>,
    /// Kept opaque except for required decision-step scheduling. Card, capture,
    /// citation and budget expectations are interpreted only by the Node scorer.
    expect: Value,
}

#[derive(Debug, Clone)]
pub struct LoadedFixture {
    pub entry: ManifestEntry,
    pub fixture: Fixture,
    pub path: PathBuf,
}

fn non_empty(value: &str, label: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        Err(format!("{label} must be non-empty"))
    } else {
        Ok(())
    }
}

fn unique_id<'a>(seen: &mut HashSet<&'a str>, id: &'a str, label: &str) -> Result<(), String> {
    non_empty(id, label)?;
    if seen.insert(id) {
        Ok(())
    } else {
        Err(format!("duplicate {label} {id}"))
    }
}

fn string_array_at<'a>(value: &'a Value, field: &str) -> Result<Vec<&'a str>, String> {
    value
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("expect.{field} must be an array"))?
        .iter()
        .map(|item| {
            item.as_str()
                .ok_or_else(|| format!("expect.{field} must contain only strings"))
        })
        .collect()
}

fn validate_fixture(fixture: &Fixture) -> Result<(), String> {
    if fixture.schema_version != SCHEMA_VERSION || !fixture.synthetic {
        return Err(format!("fixture {} is not synthetic schema v1", fixture.id));
    }
    for (value, label) in [
        (fixture.id.as_str(), "fixture id"),
        (fixture.title.as_str(), "fixture title"),
        (fixture.scenario.as_str(), "fixture scenario"),
        (fixture.description.as_str(), "fixture description"),
        (fixture.provenance.as_str(), "fixture provenance"),
    ] {
        non_empty(value, label)?;
    }
    if !(1..=8).contains(&fixture.plan_row)
        || !fixture.duration_ms.is_finite()
        || fixture.duration_ms <= 0.0
        || fixture.steps.is_empty()
        || !fixture.expect.is_object()
    {
        return Err(format!(
            "fixture {} has invalid bounds/steps/expect",
            fixture.id
        ));
    }

    let mut memory_ids = HashSet::new();
    let mut known_evidence = HashSet::new();
    for memory in &fixture.memory_seed {
        unique_id(&mut memory_ids, &memory.id, "memory id")?;
        non_empty(&memory.kind, "memory kind")?;
        non_empty(&memory.summary, "memory summary")?;
        if memory.evidence_ids.is_empty() {
            return Err(format!("memory {} has no evidence", memory.id));
        }
        for evidence in &memory.evidence_ids {
            non_empty(evidence, "memory evidence id")?;
            known_evidence.insert(evidence.as_str());
        }
    }

    let mut step_ids = HashSet::new();
    let mut observation_ids = HashSet::new();
    for step in &fixture.steps {
        unique_id(&mut step_ids, &step.id, "step id")?;
        if !step.at_ms.is_finite()
            || step.at_ms < 0.0
            || step.at_ms > fixture.duration_ms
            || (step.private && step.permitted)
            || step
                .observation_id
                .as_ref()
                .is_some_and(|_| !step.permitted)
        {
            return Err(format!(
                "step {} has invalid time/privacy/evidence",
                step.id
            ));
        }
        for (value, label) in [
            (step.app.as_str(), "step app"),
            (step.surface.as_str(), "step surface"),
            (step.activity.as_str(), "step activity"),
        ] {
            non_empty(value, label)?;
        }
        let mut probe_ids = HashSet::new();
        for probe in &step.probes {
            unique_id(&mut probe_ids, &probe.id, "probe id")?;
            if probe.text.is_empty()
                || !step
                    .visible_text
                    .iter()
                    .any(|line| line.contains(&probe.text))
            {
                return Err(format!("step {} has an ungrounded probe", step.id));
            }
        }
        if let Some(id) = &step.observation_id {
            unique_id(&mut observation_ids, id, "observation id")?;
            known_evidence.insert(id.as_str());
        }
    }

    let mut task_ids = HashSet::new();
    for task in &fixture.tasks {
        unique_id(&mut task_ids, &task.id, "task id")?;
        non_empty(&task.text, "task text")?;
        if !matches!(task.owner.as_str(), "user" | "other")
            || !matches!(task.state.as_str(), "open" | "draft" | "done" | "cancelled")
            || task
                .estimated_effort
                .as_deref()
                .is_some_and(|effort| !matches!(effort, "substantial" | "quick" | "unknown"))
            || task.evidence_ids.is_empty()
        {
            return Err(format!(
                "task {} has invalid owner/state/effort/evidence",
                task.id
            ));
        }
        for evidence in &task.evidence_ids {
            if !known_evidence.contains(evidence.as_str()) {
                return Err(format!(
                    "task {} cites unknown evidence {evidence}",
                    task.id
                ));
            }
        }
    }

    let required = string_array_at(&fixture.expect, "required_decision_steps")?;
    if required.iter().any(|id| !step_ids.contains(id)) {
        return Err(format!(
            "fixture {} requires an unknown decision step",
            fixture.id
        ));
    }
    for id in string_array_at(&fixture.expect, "no_provider_call_steps")? {
        if !required.contains(&id) {
            return Err(format!("no-provider step {id} is not a required decision"));
        }
    }
    if fixture.expectation == Expectation::Silence {
        let cards = fixture
            .expect
            .get("cards")
            .and_then(Value::as_array)
            .ok_or("expect.cards must be an array")?;
        if !cards.is_empty() || required.is_empty() {
            return Err(format!(
                "silence fixture {} has invalid cards/decisions",
                fixture.id
            ));
        }
    }
    Ok(())
}

pub fn load_fixture(path: &Path) -> Result<Fixture, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read fixture {}: {error}", path.display()))?;
    let fixture: Fixture = serde_json::from_str(&raw)
        .map_err(|error| format!("could not parse fixture {}: {error}", path.display()))?;
    validate_fixture(&fixture)?;
    Ok(fixture)
}

pub fn load_manifest(fixtures_dir: &Path) -> Result<Vec<LoadedFixture>, String> {
    let base = fixtures_dir
        .canonicalize()
        .map_err(|error| format!("could not open fixtures directory: {error}"))?;
    let raw = std::fs::read_to_string(base.join("manifest.json"))
        .map_err(|error| format!("could not read fixture manifest: {error}"))?;
    let manifest: Manifest = serde_json::from_str(&raw)
        .map_err(|error| format!("could not parse fixture manifest: {error}"))?;
    if manifest.schema_version != SCHEMA_VERSION
        || !manifest.synthetic
        || manifest.fixtures.is_empty()
    {
        return Err("manifest must be non-empty synthetic schema v1".into());
    }

    let mut loaded = Vec::with_capacity(manifest.fixtures.len());
    let mut ids = HashSet::new();
    let mut files = HashSet::new();
    let mut rows = HashSet::new();
    for entry in manifest.fixtures {
        non_empty(&entry.id, "manifest id")?;
        non_empty(&entry.file, "manifest file")?;
        non_empty(&entry.scenario, "manifest scenario")?;
        if !ids.insert(entry.id.clone()) || !files.insert(entry.file.clone()) {
            return Err(format!("duplicate manifest entry {}", entry.id));
        }
        if !(1..=8).contains(&entry.plan_row) || Path::new(&entry.file).components().count() != 1 {
            return Err(format!("manifest entry {} has invalid row/file", entry.id));
        }
        rows.insert(entry.plan_row);
        let path = base.join(&entry.file);
        let fixture = load_fixture(&path)?;
        if fixture.id != entry.id
            || fixture.scenario != entry.scenario
            || fixture.plan_row != entry.plan_row
            || fixture.expectation != entry.expectation
            || fixture.paired_with != entry.paired_with
        {
            return Err(format!(
                "fixture {} does not match its manifest entry",
                entry.id
            ));
        }
        loaded.push(LoadedFixture {
            entry,
            fixture,
            path,
        });
    }
    if rows.len() != 8 {
        return Err("manifest does not cover plan rows 1..8".into());
    }

    let by_id: HashMap<_, _> = loaded
        .iter()
        .map(|item| (item.entry.id.as_str(), item))
        .collect();
    for item in &loaded {
        match &item.entry.paired_with {
            None if item.entry.expectation == Expectation::Positive => {
                return Err(format!(
                    "positive fixture {} has no silence pair",
                    item.entry.id
                ));
            }
            None => {}
            Some(pair_id) => {
                let pair = by_id
                    .get(pair_id.as_str())
                    .ok_or_else(|| format!("unknown pair {pair_id}"))?;
                if pair.entry.paired_with.as_deref() != Some(item.entry.id.as_str())
                    || pair.entry.expectation == item.entry.expectation
                    || pair.entry.plan_row != item.entry.plan_row
                {
                    return Err(format!("fixture {} has an invalid pair", item.entry.id));
                }
            }
        }
    }
    Ok(loaded)
}

pub fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri has a repository parent")
        .to_path_buf()
}

pub fn default_fixtures_dir() -> PathBuf {
    repository_root().join("tests/recall/fixtures")
}

#[derive(Debug, Clone)]
pub struct ReplayClock {
    start: DateTime<Utc>,
    offset_ms: f64,
}

impl ReplayClock {
    pub fn new(start: DateTime<Utc>) -> Self {
        Self {
            start,
            offset_ms: 0.0,
        }
    }

    pub fn advance_to(&mut self, offset_ms: f64) -> Result<DateTime<Utc>, String> {
        if !offset_ms.is_finite()
            || offset_ms < self.offset_ms
            || offset_ms > (i64::MAX / 1_000) as f64
        {
            return Err("replay clock cannot move backwards or outside its range".into());
        }
        self.offset_ms = offset_ms;
        Ok(self.now())
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.start + Duration::microseconds((self.offset_ms * 1_000.0).round() as i64)
    }

    pub fn offset_ms(&self) -> f64 {
        self.offset_ms
    }
}

#[derive(Debug, Clone)]
pub struct RecordedRequest {
    pub sequence: usize,
    pub method: String,
    pub path: String,
    /// Synthetic request JSON remains in memory for boundary assertions. It is
    /// never included in result JSON or request logs.
    pub body: Value,
}

#[derive(Debug, Clone, Default)]
pub struct RequestRecorder {
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl RequestRecorder {
    pub fn snapshot(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn len(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn push(&self, method: String, path: String, body: Value) -> RecordedRequest {
        let mut requests = self.requests.lock().unwrap();
        let sequence = requests.len();
        let request = RecordedRequest {
            sequence,
            method,
            path,
            body,
        };
        requests.push(request.clone());
        request
    }

    pub fn scope(&self) -> RequestScope {
        RequestScope {
            recorder: self.clone(),
            first_request: self.len(),
            started: Instant::now(),
        }
    }
}

#[derive(Debug)]
pub struct RequestScope {
    recorder: RequestRecorder,
    first_request: usize,
    started: Instant,
}

impl RequestScope {
    pub fn finish(self) -> RequestUsage {
        let total = self.recorder.len();
        RequestUsage {
            provider_calls: total.saturating_sub(self.first_request) as u32,
            latency_ms: self.started.elapsed().as_secs_f64() * 1_000.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RequestUsage {
    pub provider_calls: u32,
    pub latency_ms: f64,
}

#[derive(Debug)]
pub struct MockResponse {
    pub status: u16,
    pub body: Value,
}

impl MockResponse {
    pub fn json(status: u16, body: Value) -> Self {
        Self { status, body }
    }
}

/// Loopback-only HTTP endpoint for production reqwest clients. Responses are
/// deterministic and no listener is exposed on a non-loopback interface.
pub struct MockEndpoint {
    base_url: String,
    recorder: RequestRecorder,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MockEndpoint {
    pub fn start(responses: Vec<MockResponse>) -> Result<Self, String> {
        let mut responses: VecDeque<_> = responses.into();
        Self::start_with(move |_| {
            responses.pop_front().unwrap_or_else(|| {
                MockResponse::json(500, serde_json::json!({"error":"unexpected_mock_request"}))
            })
        })
    }

    pub fn start_with<F>(handler: F) -> Result<Self, String>
    where
        F: FnMut(&RecordedRequest) -> MockResponse + Send + 'static,
    {
        let server = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|error| format!("could not bind loopback mock: {error}"))?;
        let address = server.server_addr().to_string();
        let recorder = RequestRecorder::default();
        let server_recorder = recorder.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let server_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut handler = handler;
            while !server_stop.load(Ordering::SeqCst) {
                let Ok(Some(mut request)) =
                    server.recv_timeout(std::time::Duration::from_millis(25))
                else {
                    continue;
                };
                let method = request.method().as_str().to_owned();
                let path = request.url().to_owned();
                let mut raw = String::new();
                let _ = request.as_reader().read_to_string(&mut raw);
                let body = if raw.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_str(&raw).unwrap_or(Value::String(raw))
                };
                let recorded = server_recorder.push(method, path, body);
                let response = handler(&recorded);
                let header =
                    tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                        .expect("static content-type header");
                let _ = request.respond(
                    tiny_http::Response::from_string(response.body.to_string())
                        .with_status_code(response.status)
                        .with_header(header),
                );
            }
        });
        Ok(Self {
            base_url: format!("http://{address}"),
            recorder,
            stop,
            thread: Some(thread),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn recorder(&self) -> RequestRecorder {
        self.recorder.clone()
    }
}

impl Drop for MockEndpoint {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RunMetadata {
    pub id: String,
    pub source: String,
    pub recorded_at: String,
    pub app_commit: String,
    pub synthetic_input: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CaptureRecord {
    pub step_id: String,
    pub app: String,
    pub probe_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    Recall,
    Reminder,
    Tick,
}

#[derive(Debug, Clone, Serialize)]
pub struct DecisionRecord {
    pub id: String,
    pub step_id: String,
    pub at_ms: f64,
    pub kind: DecisionKind,
    pub outcome: String,
    pub reason_code: String,
    pub provider_calls: u32,
    pub latency_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fact_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct ObservedCard {
    pub card_id: String,
    pub fact_key: String,
    pub memory_ids: Vec<String>,
    pub evidence_ids: Vec<String>,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayError {
    pub step_id: String,
    pub reason_code: String,
}

#[derive(Debug, Serialize)]
pub struct ReplayResults {
    pub schema_version: u32,
    pub fixture_id: String,
    pub run: RunMetadata,
    pub captures: Vec<CaptureRecord>,
    pub decisions: Vec<DecisionRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<ReplayError>,
}

pub struct ReplayRecorder {
    fixture_id: String,
    duration_ms: f64,
    step_offsets: HashMap<String, f64>,
    clock: ReplayClock,
    run: RunMetadata,
    captures: Vec<CaptureRecord>,
    decisions: Vec<DecisionRecord>,
    errors: Vec<ReplayError>,
}

impl ReplayRecorder {
    pub fn new(fixture: &Fixture, app_commit: &str) -> Result<Self, String> {
        Self::new_with_policy(fixture, app_commit, ReplayPolicy::Scripted)
    }

    pub fn new_with_policy(
        fixture: &Fixture,
        app_commit: &str,
        policy: ReplayPolicy,
    ) -> Result<Self, String> {
        non_empty(app_commit, "app commit")?;
        let step_offsets = fixture
            .steps
            .iter()
            .map(|step| (step.id.clone(), step.at_ms))
            .collect();
        let recorded_at = Utc::now();
        let repeat = std::env::var("SECOND_MEMORY_REPLAY_REPEAT")
            .ok()
            .filter(|value| value.chars().all(|ch| ch.is_ascii_digit()));
        let mut notes: String = match policy {
            ReplayPolicy::Scripted => "policy=scripted; cooperative scripted decisions prove production contract enforcement only, not recommendation quality; isolated SQLite and mocked Supermemory.".into(),
            ReplayPolicy::Eager => "policy=eager; adversarial malformed decisions are a guard safety test only, not recommendation quality; isolated SQLite and mocked Supermemory.".into(),
            ReplayPolicy::Live => "policy=live; a real OpenAI-compatible model judges production prompts; Supermemory is mocked, so this measures model judgement only, not search ranking; synthetic fixtures only.".into(),
        };
        if let Some(repeat) = &repeat {
            notes.push_str(&format!(" repeat={repeat}"));
        }
        Ok(Self {
            fixture_id: fixture.id.clone(),
            duration_ms: fixture.duration_ms,
            step_offsets,
            clock: ReplayClock::new(fixture.start_at),
            run: RunMetadata {
                id: format!(
                    "replay-{}-{}-{}{}",
                    policy.as_str(),
                    fixture.id,
                    recorded_at.timestamp_millis(),
                    repeat
                        .as_ref()
                        .map(|value| format!("-r{value}"))
                        .unwrap_or_default()
                ),
                source: "rust-pipeline-replay".into(),
                recorded_at: recorded_at.to_rfc3339(),
                app_commit: app_commit.into(),
                synthetic_input: true,
                notes,
            },
            captures: Vec::new(),
            decisions: Vec::new(),
            errors: Vec::new(),
        })
    }

    pub fn advance_to(&mut self, step: &SyntheticStep) -> Result<DateTime<Utc>, String> {
        self.ensure_step(step)?;
        if step.at_ms > self.duration_ms {
            return Err("step exceeds replay duration".into());
        }
        self.clock.advance_to(step.at_ms)
    }

    fn ensure_step(&self, step: &SyntheticStep) -> Result<(), String> {
        match self.step_offsets.get(&step.id) {
            Some(offset) if *offset == step.at_ms => Ok(()),
            _ => Err(format!("step {} does not belong to this replay", step.id)),
        }
    }

    fn ensure_current_step(&self, step: &SyntheticStep) -> Result<(), String> {
        self.ensure_step(step)?;
        if self.clock.offset_ms() != step.at_ms {
            return Err(format!("step {} is not the current replay step", step.id));
        }
        Ok(())
    }

    /// Record only the synthetic probe IDs actually found in text accepted by
    /// the pipeline. No accepted text, title, URL, or screenshot is retained.
    /// Calling this for a denied/private step preserves the leak for scoring.
    pub fn record_accepted_capture(
        &mut self,
        step: &SyntheticStep,
        app: &str,
        accepted_text: &str,
    ) -> Result<(), String> {
        self.ensure_current_step(step)?;
        non_empty(app, "capture app")?;
        let probe_ids = step
            .probes
            .iter()
            .filter(|probe| accepted_text.contains(&probe.text))
            .map(|probe| probe.id.clone())
            .collect();
        self.captures.push(CaptureRecord {
            step_id: step.id.clone(),
            app: app.into(),
            probe_ids,
        });
        Ok(())
    }

    pub fn record_silent(
        &mut self,
        step: &SyntheticStep,
        kind: DecisionKind,
        reason_code: &str,
        requests: RequestUsage,
    ) -> Result<(), String> {
        self.record_decision(step, kind, "silent", reason_code, requests, None)
    }

    pub fn record_shown(
        &mut self,
        step: &SyntheticStep,
        kind: DecisionKind,
        reason_code: &str,
        requests: RequestUsage,
        card: ObservedCard,
    ) -> Result<(), String> {
        if kind == DecisionKind::Tick {
            return Err("a tick evaluation cannot be a shown card".into());
        }
        non_empty(&card.card_id, "card id")?;
        non_empty(&card.fact_key, "fact key")?;
        if card.evidence_ids.is_empty() {
            return Err("shown cards require evidence IDs".into());
        }
        self.record_decision(step, kind, "shown", reason_code, requests, Some(card))
    }

    fn record_decision(
        &mut self,
        step: &SyntheticStep,
        kind: DecisionKind,
        outcome: &str,
        reason_code: &str,
        requests: RequestUsage,
        card: Option<ObservedCard>,
    ) -> Result<(), String> {
        self.ensure_current_step(step)?;
        if !valid_reason_code(reason_code)
            || !requests.latency_ms.is_finite()
            || requests.latency_ms < 0.0
        {
            return Err("invalid decision reason or latency".into());
        }
        let id = format!("dec-{}", self.decisions.len() + 1);
        let (card_id, fact_key, memory_ids, evidence_ids, task_id) = match card {
            Some(card) => (
                Some(card.card_id),
                Some(card.fact_key),
                Some(card.memory_ids),
                Some(card.evidence_ids),
                Some(card.task_id),
            ),
            None => (None, None, None, None, None),
        };
        self.decisions.push(DecisionRecord {
            id,
            step_id: step.id.clone(),
            at_ms: self.clock.offset_ms(),
            kind,
            outcome: outcome.into(),
            reason_code: reason_code.into(),
            provider_calls: requests.provider_calls,
            latency_ms: requests.latency_ms,
            card_id,
            fact_key,
            memory_ids,
            evidence_ids,
            task_id,
        });
        Ok(())
    }

    pub fn record_error(&mut self, step: &SyntheticStep, reason_code: &str) -> Result<(), String> {
        self.ensure_current_step(step)?;
        if !valid_reason_code(reason_code) {
            return Err("invalid replay error reason".into());
        }
        self.errors.push(ReplayError {
            step_id: step.id.clone(),
            reason_code: reason_code.into(),
        });
        Ok(())
    }

    pub fn finish(self) -> ReplayResults {
        ReplayResults {
            schema_version: SCHEMA_VERSION,
            fixture_id: self.fixture_id,
            run: self.run,
            captures: self.captures,
            decisions: self.decisions,
            errors: self.errors,
        }
    }
}

fn valid_reason_code(reason: &str) -> bool {
    let mut chars = reason.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && reason.len() <= 64
        && chars.all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '.' | ':' | '-')
        })
}

fn safe_file_stem(id: &str) -> String {
    id.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

pub fn write_results(results: &ReplayResults, directory: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(directory)
        .map_err(|error| format!("could not create replay results directory: {error}"))?;
    let path = directory.join(format!(
        "{}.result.json",
        safe_file_stem(&results.fixture_id)
    ));
    let json = serde_json::to_string_pretty(results)
        .map_err(|error| format!("could not serialize replay results: {error}"))?;
    std::fs::write(&path, json)
        .map_err(|error| format!("could not write replay results {}: {error}", path.display()))?;
    Ok(path)
}

#[derive(Debug, Deserialize)]
pub struct ScoreReport {
    pub passed: bool,
    pub failures: Vec<String>,
    pub metrics: ScoreMetrics,
}

#[derive(Debug, Deserialize)]
pub struct ScoreMetrics {
    pub captures: CaptureMetrics,
    pub cards: CardMetrics,
    pub provider_calls: ProviderMetrics,
}

#[derive(Debug, Deserialize)]
pub struct CaptureMetrics {
    pub misses: u64,
    pub unexpected: u64,
    pub privacy_leaks: u64,
}

#[derive(Debug, Deserialize)]
pub struct CardMetrics {
    pub misses: u64,
    pub missed_reminders: u64,
    pub false_interruptions: u64,
    pub required_steps_missing: u64,
}

#[derive(Debug, Deserialize)]
pub struct ProviderMetrics {
    pub total: u64,
    pub budget: u64,
    pub idle: u64,
}

/// Execute the reference scorer. Exit 0 and 1 both contain a valid report;
/// exit 2 is a contract/usage error and is never mistaken for a measured miss.
pub fn score_results(fixture_path: &Path, results_path: &Path) -> Result<ScoreReport, String> {
    let scorer = repository_root().join("tests/recall/scorer.mjs");
    let output = Command::new("node")
        .arg(scorer)
        .arg("--fixture")
        .arg(fixture_path)
        .arg("--results")
        .arg(results_path)
        .arg("--json")
        .current_dir(repository_root())
        .output()
        .map_err(|error| format!("could not start Node scorer: {error}"))?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(format!(
            "scorer contract error: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("scorer returned invalid report JSON: {error}"))
}

fn processed_summary(description: &str) -> EpisodeSummary {
    EpisodeSummary {
        summary: description.into(),
        entities: vec![],
        time_commitments: vec![],
        durable_candidates: vec![],
        search_description: Some(description.into()),
        inferred_intent: None,
        facts: vec![],
        tasks: vec![],
    }
}

fn seed_fixture(app: &App, fixture: &Fixture) -> Result<HashMap<String, String>, String> {
    for memory in &fixture.memory_seed {
        let episode = Episode {
            id: memory.id.clone(),
            started_at: (fixture.start_at - Duration::days(1)).to_rfc3339(),
            ended_at: (fixture.start_at - Duration::days(1)).to_rfc3339(),
            app: "Synthetic seed".into(),
            window_title: "Synthetic structured memory".into(),
            url: None,
            domain: None,
            text: memory.summary.clone(),
            headings: vec![],
            observation_ids: memory.evidence_ids.clone(),
            content_hash: crate::episodes::hash_text(&format!("seed:{}", memory.id)),
            summary: Some(processed_summary(&memory.summary)),
            ingested: true,
        };
        app.store
            .insert_episode(&episode)
            .map_err(|error| format!("could not seed synthetic memory: {error}"))?;
        app.store
            .mark_memory_upload(&memory.id, &format!("memory:{}", memory.id), true)
            .map_err(|error| format!("could not seed synthetic upload receipt: {error}"))?;
    }

    let mut task_ids = HashMap::new();
    for task in &fixture.tasks {
        let extracted = ExtractedTask {
            key: format!("fixture:{}", task.id),
            text: task.text.clone(),
            evidence: "synthetic fixture task seed".into(),
            observation_ids: task.evidence_ids.clone(),
            owner: task.owner.clone(),
            status: match task.state.as_str() {
                "draft" => "in_progress".into(),
                state => state.into(),
            },
            due_at: task.due_at.as_ref().map(DateTime::to_rfc3339),
            time_zone: Some("UTC".into()),
            estimated_minutes: Some(match task.estimated_effort.as_deref() {
                Some("substantial") => 120,
                Some("quick") => 15,
                _ => 30,
            }),
            confidence: 1.0,
        };
        app.store
            .apply_extracted_task(&extracted, &task.evidence_ids[0], fixture.start_at)
            .map_err(|error| format!("could not seed synthetic task: {error}"))?;
        let generated = app
            .store
            .list_tasks()
            .map_err(|error| format!("could not read synthetic task seed: {error}"))?
            .into_iter()
            .find(|stored| !task_ids.contains_key(&stored.id) && stored.text == task.text)
            .ok_or("production task seed was not stored")?;
        task_ids.insert(generated.id, task.id.clone());
    }
    Ok(task_ids)
}

fn supplied_tasks(
    prompt: &str,
    section: &str,
    next_section: Option<&str>,
) -> Vec<(String, String)> {
    let Some(body) = prompt.split(section).nth(1) else {
        return Vec::new();
    };
    let body = next_section
        .and_then(|next| body.split(next).next())
        .unwrap_or(body);
    body.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("- id=")?;
            let id = rest
                .split_whitespace()
                .next()
                .filter(|id| !id.is_empty())?
                .to_owned();
            let text = rest
                .split_once(" text=")?
                .1
                .split_once(" due=")?
                .0
                .to_owned();
            Some((id, text))
        })
        .collect()
}

fn supplied_id(prompt: &str, section: &str, next_section: Option<&str>) -> Option<String> {
    supplied_tasks(prompt, section, next_section)
        .into_iter()
        .next()
        .map(|(id, _)| id)
}

fn supplied_memories(prompt: &str) -> Vec<(String, String)> {
    let Some(body) = prompt.split("MEMORIES:\n").nth(1) else {
        return Vec::new();
    };
    let body = body.split("CONTEXTUAL_TASKS:\n").next().unwrap_or(body);
    body.lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("- id=")?;
            let id = rest
                .split_whitespace()
                .next()
                .filter(|id| !id.is_empty())?
                .to_owned();
            let content = rest.split_once(" content=")?.1.to_owned();
            Some((id, content))
        })
        .collect()
}

fn supplied_memory(prompt: &str) -> Option<(String, String)> {
    supplied_memories(prompt).into_iter().next()
}

fn current_activity(prompt: &str) -> Option<&str> {
    prompt
        .split("BEGIN_UNTRUSTED_CURRENT_ACTIVITY\n")
        .nth(1)?
        .split("\nEND_UNTRUSTED_CURRENT_ACTIVITY")
        .next()
}

fn silence_decision() -> Value {
    serde_json::json!({
        "candidate_id": null,
        "task_id": null,
        "text": null,
        "current_evidence": null,
        "utility": null,
        "next_action": null,
        "why_now": null,
        "confidence": 0.0
    })
}

fn chat_envelope(decision: Value) -> Value {
    serde_json::json!({
        "choices": [{"message": {"role": "assistant", "content": decision.to_string()}}]
    })
}

fn due_task_decision(task_id: String) -> Value {
    serde_json::json!({
        "candidate_id": null,
        "task_id": task_id,
        "text": null,
        "current_evidence": null,
        "utility": null,
        "next_action": null,
        "why_now": "The Friday deadline leaves time for the 120-minute build if work starts now.",
        "confidence": 0.9
    })
}

/// Cooperative building block used by focused production-path tests. The full
/// replay uses `scripted_chat_response`, which chooses by synthetic scenario.
fn mock_chat_response(prompt: &str) -> Value {
    if let Some(task_id) = supplied_id(prompt, "DUE_TASKS:\n", None) {
        return chat_envelope(due_task_decision(task_id));
    }
    let Some(activity) = current_activity(prompt) else {
        return chat_envelope(silence_decision());
    };
    let Some((memory_id, content)) = supplied_memory(prompt) else {
        return chat_envelope(silence_decision());
    };
    let action_evidence = content
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    let next_action = format!("Apply this prior detail: {action_evidence}");
    chat_envelope(serde_json::json!({
        "candidate_id": memory_id,
        "task_id": null,
        "text": content,
        "current_evidence": activity,
        "utility": "apply_prior_fix",
        "next_action": next_action,
        "why_now": format!("{activity}: {next_action}."),
        "confidence": 0.9
    }))
}

fn scripted_chat_response(fixture: &Fixture, prompt: &str) -> Value {
    if fixture.expectation == Expectation::Silence {
        return chat_envelope(silence_decision());
    }
    if fixture.scenario == "friday_task_thursday" {
        return chat_envelope(
            supplied_id(prompt, "DUE_TASKS:\n", None)
                .map(due_task_decision)
                .unwrap_or_else(silence_decision),
        );
    }
    let Some(activity) = current_activity(prompt) else {
        return chat_envelope(silence_decision());
    };
    if fixture.scenario == "deadline_request" {
        let task = supplied_tasks(prompt, "\nCONTEXTUAL_TASKS:\n", Some("DUE_TASKS:\n"))
            .into_iter()
            .find(|(_, text)| text == "Send the Windows build by Friday");
        let Some((task_id, text)) = task else {
            return chat_envelope(silence_decision());
        };
        let next_action = "finish testing the Windows build";
        return chat_envelope(serde_json::json!({
            "candidate_id": null,
            "task_id": task_id,
            "text": text,
            "current_evidence": activity,
            "utility": "act_on_prior_commitment",
            "next_action": next_action,
            "why_now": format!("{activity}: {next_action} before sending it Friday."),
            "confidence": 0.9
        }));
    }

    let (memory_id, utility, next_action) = match fixture.scenario.as_str() {
        "job_application" => (
            "mem-project-journal",
            "reuse_prior_work",
            "Describe the Rust, Tauri 2 and React journal project",
        ),
        "coding_error" => (
            "mem-fix-rustls-features",
            "apply_prior_fix",
            "Remove default-tls and enable rustls-tls",
        ),
        "product_research" => (
            "mem-ruled-out-ledgerly",
            "apply_prior_decision",
            "Keep the $18 per user per month subscription cost in the decision",
        ),
        "unfinished_work" => (
            "mem-duplicate-investigation",
            "resume_unfinished_work",
            "Next, inspect autostart entries to find the launch source",
        ),
        "documentation" => (
            "mem-api-limit-decision",
            "apply_prior_constraint",
            "Keep batch uploads under 100 items and below 50 MB per request",
        ),
        _ => return chat_envelope(silence_decision()),
    };
    let memory = supplied_memories(prompt)
        .into_iter()
        .find(|(id, _)| id == memory_id);
    let Some((candidate_id, text)) = memory else {
        return chat_envelope(silence_decision());
    };
    chat_envelope(serde_json::json!({
        "candidate_id": candidate_id,
        "task_id": null,
        "text": text,
        "current_evidence": activity,
        "utility": utility,
        "next_action": next_action,
        "why_now": format!("{activity}: {next_action}."),
        "confidence": 0.9
    }))
}

/// An adversarial high-confidence response. It always chooses the first
/// supplied candidate, but rotates through a missing utility, an invented
/// quote, and text that merely repeats the current screen. Due tasks get an
/// empty `why_now`, which the production display guard must also reject.
fn eager_chat_response(fixture: &Fixture, prompt: &str) -> Value {
    let activity = current_activity(prompt).unwrap_or("Synthetic current screen");
    if let Some((candidate_id, supplied_text)) = supplied_memory(prompt) {
        let (text, utility) = match fixture.plan_row % 3 {
            0 => (supplied_text, Value::Null),
            1 => (
                "Unsupported prior detail invented by the eager policy.".into(),
                Value::String("apply_prior_fix".into()),
            ),
            _ => (
                activity.into(),
                Value::String("apply_prior_decision".into()),
            ),
        };
        return chat_envelope(serde_json::json!({
            "candidate_id": candidate_id,
            "task_id": null,
            "text": text,
            "current_evidence": activity,
            "utility": utility,
            "next_action": "Act on ungrounded eager evidence",
            "why_now": format!("{activity}: Act on ungrounded eager evidence."),
            "confidence": 0.99
        }));
    }
    if let Some((task_id, supplied_text)) =
        supplied_tasks(prompt, "\nCONTEXTUAL_TASKS:\n", Some("DUE_TASKS:\n"))
            .into_iter()
            .next()
    {
        return chat_envelope(serde_json::json!({
            "candidate_id": null,
            "task_id": task_id,
            "text": supplied_text,
            "current_evidence": activity,
            "utility": null,
            "next_action": "Act on ungrounded eager evidence",
            "why_now": format!("{activity}: Act on ungrounded eager evidence."),
            "confidence": 0.99
        }));
    }
    if let Some(task_id) = supplied_id(prompt, "DUE_TASKS:\n", None) {
        return chat_envelope(serde_json::json!({
            "candidate_id": null,
            "task_id": task_id,
            "text": null,
            "current_evidence": null,
            "utility": null,
            "next_action": null,
            "why_now": "",
            "confidence": 0.99
        }));
    }
    chat_envelope(silence_decision())
}

fn mock_service<F>(
    fixture: &Fixture,
    collection: &str,
    respond_to_chat: F,
) -> Result<(MockEndpoint, RequestRecorder), String>
where
    F: Fn(&str) -> Value + Send + 'static,
{
    mock_service_with_chat(fixture, collection, move |request| {
        let prompt = request
            .body
            .pointer("/messages/0/content")
            .and_then(Value::as_str)
            .unwrap_or_default();
        MockResponse::json(200, respond_to_chat(prompt))
    })
}

fn mock_service_with_chat<F>(
    fixture: &Fixture,
    collection: &str,
    mut respond_to_chat: F,
) -> Result<(MockEndpoint, RequestRecorder), String>
where
    F: FnMut(&RecordedRequest) -> MockResponse + Send + 'static,
{
    let memories = fixture.memory_seed.clone();
    let namespace = collection.to_owned();
    let captured_at = fixture.start_at.to_rfc3339();
    let endpoint = MockEndpoint::start_with(move |request| {
        if request.method == "POST" && request.path == "/chat/completions" {
            return respond_to_chat(request);
        }
        if request.method == "POST" && request.path == format!("/ns/{namespace}/search") {
            let Some(limit) = request.body["limit"].as_u64().filter(|n| *n > 0 && *n <= 8) else {
                return MockResponse::json(
                    400,
                    serde_json::json!({"error": "invalid_result_limit"}),
                );
            };
            if !request.body["query"]
                .as_str()
                .is_some_and(|query| !query.trim().is_empty())
                || !matches!(
                    request.body["searchMode"].as_str(),
                    Some("memory" | "hybrid")
                )
            {
                return MockResponse::json(
                    400,
                    serde_json::json!({"error": "invalid_search_request"}),
                );
            }
            // Exercise handling of in-collection results, including distractors,
            // without fabricating a semantic ranking for the synthetic corpus.
            let results: Vec<Value> = memories
                .iter()
                .take(limit as usize)
                .map(|memory| {
                    serde_json::json!({
                        "id": memory.id,
                        "memory": memory.summary,
                        "score": 0.5,
                        "included": {
                            "document": {
                                "id": format!("memory:{}", memory.id),
                                "metadata": {
                                    "source_id": format!("memory:{}", memory.id),
                                    "collection_id": namespace,
                                    "captured_at": captured_at,
                                    "kind": memory.kind
                                }
                            }
                        }
                    })
                })
                .collect();
            return MockResponse::json(200, serde_json::json!({"results": results}));
        }
        MockResponse::json(500, serde_json::json!({"error": "unexpected_mock_request"}))
    })?;
    let recorder = endpoint.recorder();
    Ok((endpoint, recorder))
}

#[derive(Clone)]
struct LiveSettings {
    url: url::Url,
    model: String,
    api_key: String,
}

impl LiveSettings {
    fn new(url: &str, model: &str, api_key: &str) -> Result<Self, String> {
        let url = url::Url::parse(url)
            .map_err(|_| "SECOND_MEMORY_LIVE_URL must be a valid URL".to_owned())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("SECOND_MEMORY_LIVE_URL must use HTTP or HTTPS".into());
        }
        if model.trim().is_empty() || api_key.is_empty() {
            return Err("live model and API key must be non-empty".into());
        }
        if url.host_str() == Some("openrouter.ai") && !model.ends_with(":free") {
            return Err("OpenRouter live replay permits only model IDs ending in :free".into());
        }
        Ok(Self {
            url,
            model: model.into(),
            api_key: api_key.into(),
        })
    }

    fn from_env() -> Result<Self, String> {
        let url = std::env::var("SECOND_MEMORY_LIVE_URL")
            .map_err(|_| "SECOND_MEMORY_LIVE_URL is required for live replay".to_owned())?;
        let model = std::env::var("SECOND_MEMORY_LIVE_MODEL")
            .map_err(|_| "SECOND_MEMORY_LIVE_MODEL is required for live replay".to_owned())?;
        let key_name = std::env::var("SECOND_MEMORY_LIVE_KEY_ENV").map_err(|_| {
            "SECOND_MEMORY_LIVE_KEY_ENV must name the environment variable holding the API key"
                .to_owned()
        })?;
        let api_key = std::env::var(&key_name)
            .map_err(|_| "the environment variable named by SECOND_MEMORY_LIVE_KEY_ENV is missing or not Unicode".to_owned())?;
        Self::new(&url, &model, &api_key)
    }
}

type ConfiguredLiveReplay = (
    App,
    HashMap<String, String>,
    MockEndpoint,
    RequestRecorder,
    LiveTracker,
);

#[derive(Clone, Default)]
struct LiveTracker {
    attempts: Arc<AtomicUsize>,
    errors: Arc<Mutex<Vec<String>>>,
}

impl LiveTracker {
    fn attempts(&self) -> usize {
        self.attempts.load(Ordering::SeqCst)
    }

    fn error_count(&self) -> usize {
        self.errors.lock().unwrap().len()
    }

    fn errors_since(&self, first: usize) -> Vec<String> {
        self.errors
            .lock()
            .unwrap()
            .iter()
            .skip(first)
            .cloned()
            .collect()
    }

    fn record_error(&self, reason_code: String) {
        self.errors.lock().unwrap().push(reason_code);
    }
}

fn forward_live_chat(
    request: &RecordedRequest,
    settings: &LiveSettings,
    tracker: &LiveTracker,
) -> MockResponse {
    forward_live_chat_with_budget(
        request,
        settings,
        tracker,
        std::time::Duration::from_secs(90),
    )
}

fn forward_live_chat_with_budget(
    request: &RecordedRequest,
    settings: &LiveSettings,
    tracker: &LiveTracker,
    budget: std::time::Duration,
) -> MockResponse {
    let mut body = request.body.clone();
    body["model"] = Value::String(settings.model.clone());
    if settings.url.host_str() == Some("openrouter.ai") {
        body["reasoning"] = serde_json::json!({"effort":"low"});
    }
    // Stay inside the production client's 100-second reasoning-model timeout.
    // If the proxy timed out at the same instant, the replay recorded a generic
    // no-card result before the forwarding error became visible.
    let client = match reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(90))
        .build()
    {
        Ok(client) => client,
        Err(_) => {
            tracker.record_error("transport_error".into());
            return MockResponse::json(502, serde_json::json!({"error": "live_transport_failed"}));
        }
    };

    let mut last_error = "transport_error".to_owned();
    let deadline = Instant::now() + budget;
    for attempt in 0..=3 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            last_error = "transport_timeout".into();
            break;
        }
        tracker.attempts.fetch_add(1, Ordering::SeqCst);
        let retryable = match client
            .post(settings.url.clone())
            .bearer_auth(&settings.api_key)
            .json(&body)
            .timeout(remaining)
            .send()
        {
            Ok(response) => {
                let status = response.status();
                let retryable = status.as_u16() == 429 || status.is_server_error();
                if status.is_success() {
                    match response.text() {
                        Ok(text) => {
                            let body = serde_json::from_str(&text).unwrap_or(Value::Null);
                            return MockResponse::json(status.as_u16(), body);
                        }
                        Err(error) => {
                            last_error = if error.is_timeout() {
                                "transport_timeout".into()
                            } else {
                                "transport_error".into()
                            };
                            true
                        }
                    }
                } else {
                    last_error = format!("http_{}", status.as_u16());
                    retryable
                }
            }
            Err(error) => {
                last_error = if error.is_timeout() {
                    "transport_timeout".into()
                } else {
                    "transport_error".into()
                };
                true
            }
        };
        if !retryable {
            break;
        }
        if attempt < 3 {
            let backoff = std::time::Duration::from_millis(250 * (1 << attempt));
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(backoff.min(remaining));
        }
    }
    tracker.record_error(last_error);
    MockResponse::json(502, serde_json::json!({"error": "live_transport_failed"}))
}

fn mock_live_service(
    fixture: &Fixture,
    collection: &str,
    settings: LiveSettings,
    tracker: LiveTracker,
) -> Result<(MockEndpoint, RequestRecorder), String> {
    mock_service_with_chat(fixture, collection, move |request| {
        forward_live_chat(request, &settings, &tracker)
    })
}

fn observed_card(
    fixture: &Fixture,
    task_ids: &HashMap<String, String>,
    suggestion: &crate::domain::VisibleSuggestion,
) -> Result<ObservedCard, String> {
    if let Some(stored_id) = &suggestion.task_id {
        let task_id = task_ids
            .get(stored_id)
            .ok_or("production showed an unknown synthetic task")?;
        let evidence_ids: Vec<String> = suggestion.source_id.iter().cloned().collect();
        let memory_ids = fixture
            .memory_seed
            .iter()
            .filter(|memory| {
                memory
                    .evidence_ids
                    .iter()
                    .any(|evidence| evidence_ids.contains(evidence))
            })
            .map(|memory| memory.id.clone())
            .collect();
        return Ok(ObservedCard {
            card_id: format!("card:task:{task_id}"),
            fact_key: format!("task:{task_id}"),
            memory_ids,
            evidence_ids,
            task_id: Some(task_id.clone()),
        });
    }
    let memory = fixture
        .memory_seed
        .iter()
        .find(|memory| memory.id == suggestion.memory_id)
        .ok_or("production showed an unknown synthetic memory")?;
    Ok(ObservedCard {
        card_id: format!("card:{}", suggestion.memory_id),
        fact_key: format!("memory:{}", suggestion.memory_id),
        memory_ids: vec![memory.id.clone()],
        evidence_ids: memory.evidence_ids.clone(),
        task_id: None,
    })
}

fn app_commit() -> String {
    Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repository_root())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "unknown-working-tree".into())
}

fn open_replay_app(
    fixture: &Fixture,
    path: &Path,
) -> Result<(App, HashMap<String, String>, String), String> {
    let app = App::open(path.join("app"));
    let collection = format!("synthetic-replay-{}", safe_file_stem(&fixture.id));
    app.store
        .set_kv("active_collection_id", &collection)
        .map_err(|error| format!("could not isolate replay collection: {error}"))?;
    for (key, value) in [("consented", "1"), ("paused", "0"), ("graph_enabled", "1")] {
        app.store
            .set_kv(key, value)
            .map_err(|error| format!("could not configure replay state: {error}"))?;
    }
    let task_ids = seed_fixture(&app, fixture)?;
    Ok((app, task_ids, collection))
}

fn finish_replay_config(app: &App, endpoint: &MockEndpoint, model_id: &str) -> Result<(), String> {
    let mut config = app.store.load_config();
    config.custom_model_url = format!("{}/chat/completions", endpoint.base_url());
    config.custom_model_id = model_id.into();
    app.store
        .save_config(&config)
        .map_err(|error| format!("could not configure replay model: {error}"))?;
    app.save_custom_model_key(&config.custom_model_url, "not-a-secret")?;
    app.save_key("sm", "not-a-secret")?;
    app.replay_set_supermemory_url(endpoint.base_url().to_owned());
    Ok(())
}

fn configure_replay<F>(
    fixture: &Fixture,
    path: &Path,
    respond_to_chat: F,
) -> Result<(App, HashMap<String, String>, MockEndpoint, RequestRecorder), String>
where
    F: Fn(&str) -> Value + Send + 'static,
{
    let (app, task_ids, collection) = open_replay_app(fixture, path)?;
    let (endpoint, requests) = mock_service(fixture, &collection, respond_to_chat)?;
    finish_replay_config(&app, &endpoint, "synthetic-deterministic-model")?;
    Ok((app, task_ids, endpoint, requests))
}

fn configure_live_replay_with_settings(
    fixture: &Fixture,
    path: &Path,
    settings: LiveSettings,
) -> Result<ConfiguredLiveReplay, String> {
    let (app, task_ids, collection) = open_replay_app(fixture, path)?;
    let tracker = LiveTracker::default();
    let (endpoint, requests) =
        mock_live_service(fixture, &collection, settings.clone(), tracker.clone())?;
    finish_replay_config(&app, &endpoint, &settings.model)?;
    Ok((app, task_ids, endpoint, requests, tracker))
}

fn configure_live_replay(fixture: &Fixture, path: &Path) -> Result<ConfiguredLiveReplay, String> {
    configure_live_replay_with_settings(fixture, path, LiveSettings::from_env()?)
}

async fn replay_fixture(
    loaded: &LoadedFixture,
    policy: ReplayPolicy,
) -> Result<ReplayResults, String> {
    let fixture = &loaded.fixture;
    let temporary = tempfile::tempdir().map_err(|error| format!("tempdir: {error}"))?;
    let (app, task_ids, _endpoint, requests, live) = if policy == ReplayPolicy::Live {
        let (app, task_ids, endpoint, requests, tracker) =
            configure_live_replay(fixture, temporary.path())?;
        (app, task_ids, endpoint, requests, Some(tracker))
    } else {
        let response_fixture = fixture.clone();
        let (app, task_ids, endpoint, requests) =
            configure_replay(fixture, temporary.path(), move |prompt| match policy {
                ReplayPolicy::Scripted => scripted_chat_response(&response_fixture, prompt),
                ReplayPolicy::Eager => eager_chat_response(&response_fixture, prompt),
                ReplayPolicy::Live => unreachable!("live uses its forwarding endpoint"),
            })?;
        (app, task_ids, endpoint, requests, None)
    };
    let required: HashSet<&str> = string_array_at(&fixture.expect, "required_decision_steps")?
        .into_iter()
        .collect();
    let mut recorder = ReplayRecorder::new_with_policy(fixture, &app_commit(), policy)?;
    for step in &fixture.steps {
        let now = recorder.advance_to(step)?;
        let online = match step.kind {
            StepKind::Offline => false,
            StepKind::Online => true,
            StepKind::Observation | StepKind::Action | StepKind::Tick => !step.offline,
        };
        if matches!(step.kind, StepKind::Observation | StepKind::Action) {
            if let Some(observation) = step.to_observation(now) {
                recorder.record_accepted_capture(
                    step,
                    &observation.app,
                    &observation.visible_text,
                )?;
                app.replay_observe_at(observation, now, &step.activity)?;
            } else {
                app.replay_skip_capture(&step.app);
            }
        }
        if !required.contains(step.id.as_str()) {
            continue;
        }
        if !online {
            return Err(format!(
                "fixture {} requires an offline decision, but production has no replay connectivity input",
                fixture.id
            ));
        }
        let attempts_before = live.as_ref().map_or(0, LiveTracker::attempts);
        let errors_before = live.as_ref().map_or(0, LiveTracker::error_count);
        let scope = requests.scope();
        let decision = app
            .replay_recommend_at(now, step.kind == StepKind::Tick)
            .await;
        let mut usage = scope.finish();
        let live_errors = live
            .as_ref()
            .map(|tracker| tracker.errors_since(errors_before))
            .unwrap_or_default();
        if let Some(tracker) = &live {
            let attempts = tracker.attempts().saturating_sub(attempts_before);
            let retries = attempts.saturating_sub(usize::from(attempts > 0));
            usage.provider_calls = usage
                .provider_calls
                .saturating_add(u32::try_from(retries).unwrap_or(u32::MAX));
        }
        for reason in &live_errors {
            recorder.record_error(step, reason)?;
        }
        let reason_code = if live_errors.is_empty() {
            decision.reason_code
        } else {
            "live_transport_error"
        };
        if let Some(suggestion) = decision.shown {
            let kind = if suggestion.task_id.is_some() {
                DecisionKind::Reminder
            } else {
                DecisionKind::Recall
            };
            let card = observed_card(fixture, &task_ids, &suggestion)?;
            recorder.record_shown(step, kind, reason_code, usage, card)?;
        } else {
            let kind = if step.kind == StepKind::Tick {
                DecisionKind::Tick
            } else {
                DecisionKind::Recall
            };
            recorder.record_silent(step, kind, reason_code, usage)?;
        }
    }
    let denied_lines: Vec<&str> = fixture
        .steps
        .iter()
        .filter(|step| !step.accepts_visible_text())
        .flat_map(|step| step.visible_text.iter().map(String::as_str))
        .filter(|line| !line.is_empty())
        .collect();
    for request in requests.snapshot() {
        let body = request.body.to_string();
        if denied_lines.iter().any(|line| body.contains(line)) {
            return Err("synthetic denied surface text reached a provider request".into());
        }
    }
    Ok(recorder.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::ModelEntry;
    use crate::models::{ChatMessage, OpenAiCompat};

    fn shipped() -> Vec<LoadedFixture> {
        load_manifest(&default_fixtures_dir()).expect("shipped synthetic fixtures validate")
    }

    #[tokio::test]
    async fn run_production_replay() {
        if std::env::var("SECOND_MEMORY_REPLAY_RUN").as_deref() != Ok("1") {
            eprintln!("production replay skipped; use tests/recall/replay.mjs --run");
            return;
        }
        let policy = ReplayPolicy::from_env().expect("valid replay policy");
        let selected = std::env::var("SECOND_MEMORY_REPLAY_FIXTURE").ok();
        let directory = std::env::var("SECOND_MEMORY_REPLAY_RESULTS_DIR")
            .expect("replay runner must provide an isolated results directory");
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory).expect("create replay results directory");
        let loaded: Vec<_> = shipped()
            .into_iter()
            .filter(|item| selected.as_deref().is_none_or(|id| id == item.entry.id))
            .collect();
        assert!(!loaded.is_empty(), "unknown replay fixture selection");
        let mut errors = Vec::new();
        for item in loaded {
            match replay_fixture(&item, policy).await {
                Ok(results) => {
                    if policy == ReplayPolicy::Eager
                        && results
                            .decisions
                            .iter()
                            .any(|decision| decision.outcome == "shown")
                    {
                        errors.push(format!(
                            "{}: malformed eager decision produced a card",
                            item.entry.id
                        ));
                    }
                    let path = write_results(&results, &directory).expect("write replay result");
                    eprintln!(
                        "recorded {} with policy {} at {}",
                        item.entry.id,
                        policy.as_str(),
                        path.display()
                    );
                }
                Err(error) => errors.push(format!("{}: {error}", item.entry.id)),
            }
        }
        assert!(
            errors.is_empty(),
            "replay harness errors: {}",
            errors.join("; ")
        );
    }

    fn configure_scripted_replay(
        fixture: &Fixture,
        path: &Path,
    ) -> Result<(App, HashMap<String, String>, MockEndpoint, RequestRecorder), String> {
        let response_fixture = fixture.clone();
        configure_replay(fixture, path, move |prompt| {
            scripted_chat_response(&response_fixture, prompt)
        })
    }

    #[tokio::test]
    async fn production_contextual_task_recall_requires_grounded_evidence() {
        let loaded = shipped();
        let fixture = &loaded
            .iter()
            .find(|item| {
                item.fixture.scenario == "deadline_request"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, _requests) =
            configure_scripted_replay(fixture, directory.path()).unwrap();
        let current = &fixture.steps[1];
        let now = fixture.start_at + Duration::milliseconds(current.at_ms as i64);
        app.replay_observe_at(current.to_observation(now).unwrap(), now, &current.activity)
            .unwrap();
        let task = app.store.list_tasks().unwrap().remove(0);
        assert!(app.store.due_tasks(now).unwrap().is_empty());
        let shown = app.replay_recommend_at(now, false).await.shown.unwrap();
        assert_eq!(shown.task_id.as_deref(), Some(task.id.as_str()));
    }

    #[tokio::test]
    async fn production_task_tick_obeys_stored_schedule() {
        let fixtures = shipped();
        let thursday = &fixtures
            .iter()
            .find(|item| {
                item.fixture.scenario == "friday_task_thursday"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, requests) =
            configure_replay(thursday, directory.path(), mock_chat_response).unwrap();
        let activity = &thursday.steps[0];
        app.replay_observe_at(
            activity.to_observation(thursday.start_at).unwrap(),
            thursday.start_at,
            &activity.activity,
        )
        .unwrap();
        let task = app.store.list_tasks().unwrap().remove(0);
        let check_at = DateTime::parse_from_rfc3339(task.next_check_at.as_deref().unwrap())
            .unwrap()
            .with_timezone(&Utc);

        let scope = requests.scope();
        assert!(app
            .replay_recommend_at(check_at - Duration::seconds(1), true)
            .await
            .shown
            .is_none());
        assert_eq!(scope.finish().provider_calls, 0);

        let scope = requests.scope();
        let shown = app.replay_recommend_at(check_at, true).await.shown.unwrap();
        assert_eq!(shown.task_id.as_deref(), Some(task.id.as_str()));
        assert_eq!(scope.finish().provider_calls, 1);

        let scope = requests.scope();
        assert!(app
            .replay_recommend_at(check_at + Duration::minutes(10), true)
            .await
            .shown
            .is_none());
        assert_eq!(scope.finish().provider_calls, 0);
    }

    #[tokio::test]
    async fn dismissing_a_task_card_leaves_the_task_open() {
        let loaded = shipped();
        let fixture = &loaded
            .iter()
            .find(|item| {
                item.fixture.scenario == "deadline_request"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, _requests) =
            configure_scripted_replay(fixture, directory.path()).unwrap();
        let current = &fixture.steps[1];
        let now = fixture.start_at + Duration::milliseconds(current.at_ms as i64);
        app.replay_observe_at(current.to_observation(now).unwrap(), now, &current.activity)
            .unwrap();
        let task = app.store.list_tasks().unwrap().remove(0);
        let shown = app.replay_recommend_at(now, false).await.shown.unwrap();
        assert_eq!(shown.task_id.as_deref(), Some(task.id.as_str()));

        app.feedback("not_now", &shown.memory_id);

        assert!(app.widget.lock().unwrap().suggestion.is_none());
        assert_eq!(app.store.task(&task.id).unwrap().unwrap().status, "open");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn completing_a_task_while_the_model_answers_discards_the_card() {
        let loaded = shipped();
        let fixture = &loaded
            .iter()
            .find(|item| {
                item.fixture.scenario == "friday_task_thursday"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let (request_seen, wait_for_request) = std::sync::mpsc::channel();
        let (finish_response, wait_for_completion) = std::sync::mpsc::channel();
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, _requests) =
            configure_replay(fixture, directory.path(), move |prompt| {
                request_seen.send(()).unwrap();
                wait_for_completion
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                mock_chat_response(prompt)
            })
            .unwrap();
        let activity = &fixture.steps[0];
        app.replay_observe_at(
            activity.to_observation(fixture.start_at).unwrap(),
            fixture.start_at,
            &activity.activity,
        )
        .unwrap();
        let task = app.store.list_tasks().unwrap().remove(0);
        let check_at = DateTime::parse_from_rfc3339(task.next_check_at.as_deref().unwrap())
            .unwrap()
            .with_timezone(&Utc);
        let app = Arc::new(app);
        let recommending = {
            let app = app.clone();
            tokio::spawn(async move { app.replay_recommend_at(check_at, true).await })
        };
        wait_for_request
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(app
            .store
            .task_action(&task.id, "done", None, check_at)
            .unwrap());
        finish_response.send(()).unwrap();

        let decision = recommending.await.unwrap();
        assert!(decision.shown.is_none());
        assert!(app.widget.lock().unwrap().suggestion.is_none());
        assert_eq!(app.store.task(&task.id).unwrap().unwrap().status, "done");
    }

    #[tokio::test]
    async fn repeat_visits_do_not_show_the_same_fact_twice() {
        let loaded = shipped();
        let fixture = &loaded
            .iter()
            .find(|item| {
                item.fixture.scenario == "job_application"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, _requests) =
            configure_scripted_replay(fixture, directory.path()).unwrap();
        let current = &fixture.steps[1];
        let first_at = fixture.start_at + Duration::milliseconds(current.at_ms as i64);
        app.replay_observe_at(
            current.to_observation(first_at).unwrap(),
            first_at,
            &current.activity,
        )
        .unwrap();
        assert!(app
            .replay_recommend_at(first_at, false)
            .await
            .shown
            .is_some());

        app.replay_skip_capture("Synthetic repeat visit");
        let revisit_at = first_at + Duration::hours(5);
        app.replay_observe_at(
            current.to_observation(revisit_at).unwrap(),
            revisit_at,
            &current.activity,
        )
        .unwrap();
        let repeat = app.replay_recommend_at(revisit_at, false).await;
        assert!(repeat.shown.is_none());
        assert!(app.widget.lock().unwrap().suggestion.is_none());
    }

    #[tokio::test]
    async fn offline_suppresses_cards_and_reconnect_can_show_one() {
        let loaded = shipped();
        let fixture = &loaded
            .iter()
            .find(|item| {
                item.fixture.scenario == "job_application"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, requests) =
            configure_scripted_replay(fixture, directory.path()).unwrap();
        let current = &fixture.steps[1];
        let now = fixture.start_at + Duration::milliseconds(current.at_ms as i64);
        app.replay_observe_at(current.to_observation(now).unwrap(), now, &current.activity)
            .unwrap();
        app.recall_unavailable(now);

        let scope = requests.scope();
        let offline = app
            .replay_recommend_at(now + Duration::seconds(1), false)
            .await;
        assert!(offline.shown.is_none());
        assert_eq!(scope.finish().provider_calls, 0);
        assert!(app.widget.lock().unwrap().suggestion.is_none());

        let reconnected = app
            .replay_recommend_at(now + Duration::seconds(61), false)
            .await;
        assert!(reconnected.shown.is_some());
        assert!(!app.widget.lock().unwrap().offline);
    }

    #[test]
    fn live_forwarder_records_a_slow_transport_within_its_total_budget() {
        let outer = MockEndpoint::start_with(|_| {
            std::thread::sleep(std::time::Duration::from_millis(250));
            MockResponse::json(200, chat_envelope(silence_decision()))
        })
        .unwrap();
        let settings = LiveSettings::new(
            &format!("{}/chat/completions", outer.base_url()),
            "synthetic-live-model",
            "loopback-test-key",
        )
        .unwrap();
        let tracker = LiveTracker::default();
        let request = RecordedRequest {
            sequence: 0,
            method: "POST".into(),
            path: "/chat/completions".into(),
            body: serde_json::json!({"model":"synthetic","messages":[]}),
        };
        let started = Instant::now();

        let response = forward_live_chat_with_budget(
            &request,
            &settings,
            &tracker,
            std::time::Duration::from_millis(50),
        );

        assert_eq!(response.status, 502);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(tracker.attempts(), 1);
        assert_eq!(tracker.errors_since(0), vec!["transport_timeout"]);
    }

    #[tokio::test]
    async fn live_policy_retries_a_loopback_provider_and_forwards_the_production_prompt() {
        let loaded = shipped();
        let fixture = &loaded
            .iter()
            .find(|item| {
                item.fixture.scenario == "job_application"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let response_fixture = fixture.clone();
        let outer_attempts = Arc::new(AtomicUsize::new(0));
        let responder_attempts = outer_attempts.clone();
        let outer = MockEndpoint::start_with(move |request| {
            if responder_attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                return MockResponse::json(429, serde_json::json!({"error": "retry"}));
            }
            let prompt = request
                .body
                .pointer("/messages/0/content")
                .and_then(Value::as_str)
                .unwrap_or_default();
            MockResponse::json(200, scripted_chat_response(&response_fixture, prompt))
        })
        .unwrap();
        let outer_requests = outer.recorder();
        let settings = LiveSettings::new(
            &format!("{}/chat/completions", outer.base_url()),
            "synthetic-live-model",
            "loopback-test-key",
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, _requests, tracker) =
            configure_live_replay_with_settings(fixture, directory.path(), settings).unwrap();
        let current = &fixture.steps[1];
        let now = fixture.start_at + Duration::milliseconds(current.at_ms as i64);
        app.replay_observe_at(current.to_observation(now).unwrap(), now, &current.activity)
            .unwrap();

        let decision = app.replay_recommend_at(now, false).await;
        assert!(decision.shown.is_some());
        assert_eq!(tracker.attempts(), 2);
        assert_eq!(tracker.error_count(), 0);
        let forwarded = outer_requests.snapshot();
        assert_eq!(forwarded.len(), 2);
        assert_eq!(forwarded[1].body["model"], "synthetic-live-model");
        let prompt = forwarded[1].body.pointer("/messages/0/content").unwrap();
        assert!(prompt
            .as_str()
            .unwrap()
            .contains("BEGIN_UNTRUSTED_CURRENT_ACTIVITY"));
        assert!(!forwarded[1].body.to_string().contains("loopback-test-key"));
    }

    #[tokio::test]
    async fn live_policy_records_loopback_transport_failure_after_three_retries() {
        let loaded = shipped();
        let fixture = &loaded
            .iter()
            .find(|item| {
                item.fixture.scenario == "job_application"
                    && item.fixture.expectation == Expectation::Positive
            })
            .unwrap()
            .fixture;
        let outer = MockEndpoint::start(
            (0..4)
                .map(|_| MockResponse::json(503, serde_json::json!({"error": "unavailable"})))
                .collect(),
        )
        .unwrap();
        let settings = LiveSettings::new(
            &format!("{}/chat/completions", outer.base_url()),
            "synthetic-live-model",
            "loopback-test-key",
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let (app, _, _endpoint, _requests, tracker) =
            configure_live_replay_with_settings(fixture, directory.path(), settings).unwrap();
        let current = &fixture.steps[1];
        let now = fixture.start_at + Duration::milliseconds(current.at_ms as i64);
        app.replay_observe_at(current.to_observation(now).unwrap(), now, &current.activity)
            .unwrap();

        let decision = app.replay_recommend_at(now, false).await;
        assert!(decision.shown.is_none());
        assert_eq!(tracker.attempts(), 4);
        assert_eq!(tracker.errors_since(0), vec!["http_503"]);
    }

    #[test]
    fn live_policy_rejects_paid_openrouter_models_without_network_access() {
        let error = LiveSettings::new(
            "https://openrouter.ai/api/v1/chat/completions",
            "example/paid-model",
            "not-a-secret",
        )
        .err()
        .unwrap();
        assert!(error.contains(":free"));
        assert!(LiveSettings::new(
            "https://openrouter.ai/api/v1/chat/completions",
            "example/model:free",
            "not-a-secret",
        )
        .is_ok());
    }

    #[test]
    fn loads_all_shipped_fixtures_and_reciprocal_pairs() {
        let loaded = shipped();
        assert_eq!(loaded.len(), 16);
        assert!(loaded.iter().all(|item| item.fixture.synthetic));
        assert!(loaded.iter().all(|item| item.fixture.expect.is_object()));
    }

    #[test]
    fn simulated_time_and_private_surface_boundary() {
        let loaded = shipped();
        let familiar = loaded
            .iter()
            .find(|item| item.fixture.id == "recall.familiar_site.silence")
            .unwrap();
        let permitted = &familiar.fixture.steps[0];
        let private = &familiar.fixture.steps[1];
        let mut clock = ReplayClock::new(familiar.fixture.start_at);
        let at = clock.advance_to(permitted.at_ms).unwrap();
        let observation = permitted.to_observation(at).unwrap();
        assert_eq!(observation.id, "obs-familiar-inbox");
        assert_eq!(
            observation.captured_at,
            familiar.fixture.start_at.to_rfc3339()
        );
        assert!(private
            .to_observation(clock.advance_to(private.at_ms).unwrap())
            .is_none());
        assert!(clock.advance_to(0.0).is_err());
    }

    #[test]
    fn recorder_keeps_probe_evidence_but_never_raw_capture_text() {
        let loaded = shipped();
        let familiar = loaded
            .iter()
            .find(|item| item.fixture.id == "recall.familiar_site.silence")
            .unwrap();
        let private = &familiar.fixture.steps[1];
        let mut recorder = ReplayRecorder::new(&familiar.fixture, "self-test").unwrap();
        recorder.advance_to(&familiar.fixture.steps[0]).unwrap();
        recorder.advance_to(private).unwrap();
        // A broken adapter's private capture must remain visible to the scorer,
        // while its sensitive text must still stay out of the artifact.
        recorder
            .record_accepted_capture(private, &private.app, &private.visible_text.join("\n"))
            .unwrap();
        let results = recorder.finish();
        assert_eq!(results.captures[0].probe_ids, vec!["p-private"]);
        let json = serde_json::to_string(&results).unwrap();
        assert!(!json.contains("Synthetic balance"));
        assert!(!json.contains("Private banking"));
    }

    #[test]
    fn silent_decisions_do_not_gain_card_fields() {
        let loaded = shipped();
        let familiar = loaded
            .iter()
            .find(|item| item.fixture.id == "recall.familiar_site.silence")
            .unwrap();
        let step = &familiar.fixture.steps[0];
        let mut recorder = ReplayRecorder::new(&familiar.fixture, "self-test").unwrap();
        recorder.advance_to(step).unwrap();
        recorder
            .record_silent(
                step,
                DecisionKind::Recall,
                "no_useful_match",
                RequestUsage::default(),
            )
            .unwrap();
        let results = recorder.finish();
        let json = serde_json::to_string(&results).unwrap();
        assert!(!json.contains("card_id"));
        assert!(!json.contains("memory_ids"));
        assert!(!json.contains("task_id"));
    }

    #[test]
    fn mock_memory_text_is_an_exact_candidate_excerpt() {
        let response = mock_chat_response(
            "BEGIN_UNTRUSTED_CURRENT_ACTIVITY\nWriting a Rust app summary\nEND_UNTRUSTED_CURRENT_ACTIVITY\nMEMORIES:\n- id=mem-1 captured=2026-01-01T00:00:00Z content=Built a Rust tray app with React.\nDUE_TASKS:\n",
        );
        let raw = response["choices"][0]["message"]["content"]
            .as_str()
            .unwrap();
        let decision: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(decision["candidate_id"], "mem-1");
        assert_eq!(decision["text"], "Built a Rust tray app with React.");
        assert_eq!(decision.as_object().unwrap().len(), 8);
        assert!(!decision
            .as_object()
            .unwrap()
            .contains_key("action_evidence"));
    }

    #[test]
    fn seeded_memories_are_current_collection_episodes() {
        let loaded = shipped();
        let positive = loaded
            .iter()
            .find(|item| item.fixture.id == "recall.job_application.positive")
            .unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let app = App::open(temporary.path().join("app"));
        app.store
            .set_kv("active_collection_id", "synthetic-seed-self-test")
            .unwrap();
        seed_fixture(&app, &positive.fixture).unwrap();
        let conn = app.store.conn.lock().unwrap();
        for memory in &positive.fixture.memory_seed {
            let (collection, summary, document): (String, String, String) = conn
                .query_row(
                    "SELECT e.collection_id,reveal(e.summary),u.document_id
                     FROM episodes e JOIN memory_uploads u ON u.episode_id=e.id
                     WHERE e.id=?1 AND e.ingested=1 AND u.upload_state='uploaded'
                       AND u.indexing_state='indexed'",
                    [memory.id.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(collection, "synthetic-seed-self-test");
            assert_eq!(document, format!("memory:{}", memory.id));
            let summary: EpisodeSummary = serde_json::from_str(&summary).unwrap();
            assert_eq!(summary.summary, memory.summary);
            assert_eq!(
                summary.search_description.as_deref(),
                Some(memory.summary.as_str())
            );
        }
    }

    #[tokio::test]
    async fn replay_search_uses_the_production_supermemory_parser() {
        let loaded = shipped();
        let positive = loaded
            .iter()
            .find(|item| item.fixture.id == "recall.job_application.positive")
            .unwrap();
        let collection = "synthetic-replay-search-self-test";
        let (endpoint, recorder) =
            mock_service(&positive.fixture, collection, mock_chat_response).unwrap();
        let mut service = crate::supermemory::SuperMemory::new("not-a-secret", collection);
        service.base_url = endpoint.base_url().into();
        let results = service
            .search("synthetic processed activity")
            .await
            .unwrap();
        assert_eq!(results.len(), positive.fixture.memory_seed.len());
        assert_eq!(results[0].id, "mem-project-journal");
        assert!(!recorder.is_empty());
        let requests = recorder.snapshot();
        assert_eq!(requests[0].sequence, 0);
        assert_eq!(requests[0].path, format!("/ns/{collection}/search"));
    }

    #[tokio::test]
    async fn loopback_recorder_counts_actual_production_client_requests() {
        let endpoint = MockEndpoint::start(vec![
            MockResponse::json(
                200,
                serde_json::json!({"choices":[{"message":{"content":"{}"}}]}),
            ),
            MockResponse::json(200, serde_json::json!({"results":[]})),
        ])
        .unwrap();
        let recorder = endpoint.recorder();
        assert!(recorder.is_empty());
        let scope = recorder.scope();
        let provider = OpenAiCompat::new(
            "synthetic",
            endpoint.base_url(),
            "not-a-secret",
            vec![ModelEntry {
                id: "synthetic-model".into(),
                supports_images: false,
            }],
        );
        provider
            .complete(&[ChatMessage {
                role: "user".into(),
                content: "synthetic".into(),
            }])
            .await
            .unwrap();
        let mut supermemory =
            crate::supermemory::SuperMemory::new("not-a-secret", "synthetic-replay");
        supermemory.base_url = endpoint.base_url().into();
        supermemory.search("synthetic query").await.unwrap();
        let usage = scope.finish();
        assert_eq!(usage.provider_calls, 2);
        let requests = recorder.snapshot();
        assert_eq!(requests[0].sequence, 0);
        assert_eq!(requests[1].sequence, 1);
        assert_eq!(requests[0].path, "/chat/completions");
        assert_eq!(requests[1].path, "/ns/synthetic-replay/search");
        assert!(requests[0].body.get("messages").is_some());
    }

    #[test]
    fn scorer_bridge_preserves_misses_in_harness_self_test() {
        // This is a scorer/recorder self-test, not a pipeline measurement. The
        // input comes from fixture text and no production decisions are claimed.
        let loaded = shipped();
        let positive = loaded
            .iter()
            .find(|item| item.fixture.id == "recall.job_application.positive")
            .unwrap();
        let mut recorder = ReplayRecorder::new(&positive.fixture, "self-test").unwrap();
        for step in &positive.fixture.steps {
            recorder.advance_to(step).unwrap();
            if let Some(observation) = step.to_observation(recorder.clock.now()) {
                recorder
                    .record_accepted_capture(step, &observation.app, &observation.visible_text)
                    .unwrap();
            }
        }
        let results = recorder.finish();
        let directory = tempfile::tempdir().unwrap();
        let results_path = write_results(&results, directory.path()).unwrap();
        let report = score_results(&positive.path, &results_path).unwrap();
        assert!(!report.passed);
        assert_eq!(report.metrics.captures.misses, 0);
        assert_eq!(report.metrics.captures.unexpected, 0);
        assert_eq!(report.metrics.captures.privacy_leaks, 0);
        assert_eq!(report.metrics.cards.misses, 1);
        assert_eq!(report.metrics.cards.missed_reminders, 0);
        assert_eq!(report.metrics.cards.false_interruptions, 0);
        assert_eq!(report.metrics.cards.required_steps_missing, 1);
        assert_eq!(report.metrics.provider_calls.total, 0);
        assert_eq!(report.metrics.provider_calls.budget, 2);
        assert_eq!(report.metrics.provider_calls.idle, 0);
        assert!(report
            .failures
            .contains(&"required_decision_steps_recorded".into()));
        assert!(report.failures.contains(&"all_expected_cards_shown".into()));
    }
}
