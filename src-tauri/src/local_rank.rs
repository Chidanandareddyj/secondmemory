//! Combined local recommendation ranking.
//!
//! Word matching and the local graph each propose memories. This module scores
//! every proposal with one relevance score built from several signals:
//!   - match strength: word-match score and graph activation
//!   - unfinished work and returning to a context
//!   - recency of the memory and how often it was seen
//!   - feedback on this memory and on its kind (copied, useful, dismissed,
//!     ignored, not useful)
//!
//! Then it picks the single best memory, or stays quiet when the best is weak
//! or two memories are too close. No model is used. Feedback is read from the
//! existing feedback table, one indexed query per lookup.
use crate::domain::Episode;
use crate::memory::{terms, LexCandidate, Memory, Recall};
use crate::storage::Store;
use chrono::{DateTime, Duration, Utc};
use rusqlite::Result;
use std::collections::HashMap;

/// Below this combined score the best candidate is not worth an interruption.
const MIN_SHOW: f64 = 0.34;
/// The best candidate must beat the runner-up by this much.
const MIN_GAP: f64 = 0.06;
/// Largest word-match score used to normalise (returning 12 + named 8 + overlap...).
const LEX_SCALE: f64 = 24.0;
/// Graph activation that counts as a full-strength link.
const GRAPH_SCALE: f64 = 1.6;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Feedback {
    /// Copied from the popup, or marked useful.
    pub positive: f64,
    /// Dismissed with "Not now" or the popup close button.
    pub dismissed: f64,
    /// Popup timed out without any action.
    pub ignored: f64,
    /// Marked not useful.
    pub negative: f64,
}

impl Feedback {
    fn adjustment(&self) -> f64 {
        (0.06 * self.positive.min(3.0)
            - 0.07 * self.dismissed.min(3.0)
            - 0.04 * self.ignored.min(3.0)
            - 0.12 * self.negative.min(3.0))
        .clamp(-0.3, 0.18)
    }
}

struct Candidate {
    memory: Memory,
    reason: String,
    relevance: f64,
    lexical: bool,
    returning: bool,
    pending: bool,
    named: bool,
    via: Option<&'static str>,
    place: bool,
}

fn age_days(at: &str, now: DateTime<Utc>) -> f64 {
    DateTime::parse_from_rfc3339(at)
        .map(|t| now.signed_duration_since(t.with_timezone(&Utc)).num_hours().max(0) as f64 / 24.0)
        .unwrap_or(30.0)
}

fn unfinished(memory: &Memory) -> bool {
    let detail = memory.sources[0].detail.to_lowercase();
    let done = ["completed", "resolved", "done:", "finished", "closed", "deployed"]
        .iter()
        .any(|p| detail.contains(p));
    !done
        && ["next step", "left off", "still need", "pending:", "blocked on", "todo:", "follow up", "need to", "remember to"]
            .iter()
            .any(|p| detail.contains(p))
}

const DONE: [&str; 6] = ["completed", "resolved", "done:", "finished", "closed", "deployed"];

/// Memory consolidation: a task whose newer record says it is finished is
/// superseded, even when that record was filed under a slightly different name
/// ("Echo" vs "Echo. Next").
fn superseded(memory: &Memory, all: &[(Memory, Vec<String>)]) -> bool {
    let latest = &memory.sources[0];
    if DONE.iter().any(|d| latest.detail.to_lowercase().contains(d)) {
        return true;
    }
    let name = terms(&memory.name);
    if name.is_empty() {
        return false;
    }
    all.iter().any(|(other, _)| {
        other.id != memory.id
            && other.sources.first().is_some_and(|src| {
                src.at > latest.at
                    && DONE.iter().any(|d| src.detail.to_lowercase().contains(d))
                    && name.is_subset(&terms(&format!("{} {}", other.name, src.title)))
            })
    })
}

/// Pull the actionable part out of a saved detail, if it has one.
pub(crate) fn next_step(detail: &str) -> Option<String> {
    let lower = detail.to_lowercase();
    for cue in ["next step:", "next step", "todo:", "still need to", "still need", "need to", "remember to", "blocked on", "pending:"] {
        if let Some(i) = lower.find(cue) {
            let rest = detail[i + cue.len()..]
                .trim_start_matches([':', ' ', '-'])
                .split(['\n', '.'])
                .next()
                .unwrap_or("")
                .trim();
            let rest = rest.trim_end_matches('.');
            if rest.chars().count() >= 6 {
                return Some(rest.chars().take(90).collect());
            }
        }
    }
    None
}

fn when(days: f64) -> String {
    if days < 1.0 {
        "today".into()
    } else if days < 2.0 {
        "yesterday".into()
    } else {
        format!("{} days ago", days.round() as i64)
    }
}

/// Specific wording: say why this memory fits now and what was left to do.
fn word(c: &Candidate, now: DateTime<Utc>) -> String {
    let name = &c.memory.name;
    let days = age_days(&c.memory.sources[0].at, now);
    let step = next_step(&c.memory.sources[0].detail);
    let left = match &step {
        Some(s) if c.pending => format!(" You left off at: {s}."),
        _ => String::new(),
    };
    if c.returning {
        return format!("You're back in {name}. Last time, {}.{left}", when(days));
    }
    if let Some(via) = c.via {
        let link = match via {
            "place" => format!("You saved notes about {name} on this site {}.", when(days)),
            "sequence" => format!("You usually move between this and {name}."),
            "terms" => format!("This screen shares details with {name}, saved {}.", when(days)),
            _ => format!("{name} is linked to what is on this screen."),
        };
        return format!("{link}{left}");
    }
    if c.named {
        return format!("You're looking at {name} again. Saved {}.{}", when(days), left);
    }
    if left.is_empty() {
        c.reason.clone()
    } else {
        format!("{}.{left}", c.reason.trim_end_matches('.'))
    }
}

impl Store {
    /// Feedback per local memory, weighted so older votes count less.
    pub(crate) fn local_feedback(&self, now: DateTime<Utc>) -> HashMap<String, Feedback> {
        let conn = self.conn.lock().unwrap();
        let mut out: HashMap<String, Feedback> = HashMap::new();
        let Ok(mut stmt) = conn.prepare(
            "SELECT memory_id, kind, at FROM feedback WHERE memory_id LIKE 'local:%' ORDER BY id DESC LIMIT 400",
        ) else {
            return out;
        };
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        });
        let Ok(rows) = rows else { return out };
        for (id, kind, at) in rows.flatten() {
            let days = age_days(&at, now);
            if days > 60.0 {
                continue;
            }
            let w = 1.0 / (1.0 + days / 14.0);
            let f = out.entry(id.trim_start_matches("local:").to_owned()).or_default();
            match kind.as_str() {
                "useful" | "copied" => f.positive += w,
                "not_now" | "dismissed" => f.dismissed += w,
                "ignored" => f.ignored += w,
                "wrong" | "stale" => f.negative += w,
                _ => {}
            }
        }
        out
    }

    /// Record how the user treated a local card: copied, dismissed, ignored,
    /// useful or wrong.
    pub fn note_local_feedback(&self, topic: &str, kind: &str) -> Result<()> {
        let ep_app: Option<String> = None;
        self.conn.lock().unwrap().execute(
            "INSERT INTO feedback(memory_id,kind,at,app,domain) VALUES(?1,?2,?3,?4,NULL)",
            rusqlite::params![format!("local:{topic}"), kind, Utc::now().to_rfc3339(), ep_app],
        )?;
        Ok(())
    }

    /// Graph candidates with their activation, without side effects.
    fn graph_candidates(
        &self,
        activity: &Episode,
        now: DateTime<Utc>,
    ) -> Result<Vec<(crate::memory_graph::Hit, Memory)>> {
        let cutoff = crate::contracts::retention_cutoff(self.load_config().retention_days, now);
        let hits = {
            let conn = self.conn.lock().unwrap();
            crate::memory_graph::spread(&conn, activity, now, &cutoff)?
        };
        if hits.is_empty() {
            return Ok(vec![]);
        }
        let memories = self.topics_for(now)?;
        let mut out = Vec::new();
        for hit in hits {
            if hit.via == "app" {
                continue;
            }
            if let Some((m, _)) = memories.iter().find(|(m, _)| m.id == hit.topic) {
                if m.sources.iter().any(|s| s.episode_id == activity.id)
                    || (m.sources[0].title == activity.window_title && m.sources[0].app == activity.app)
                    || activity.text.contains(&m.sources[0].detail)
                {
                    continue;
                }
                out.push((hit, m.clone()));
            }
        }
        Ok(out)
    }

    /// Score for one candidate. Relevance first, then usefulness signals.
    #[allow(clippy::too_many_arguments)]
    fn combined_score(
        relevance: f64,
        memory: &Memory,
        pending: bool,
        returning: bool,
        kind_weight: i32,
        fb: Option<&Feedback>,
        now: DateTime<Utc>,
    ) -> f64 {
        let days = age_days(&memory.sources[0].at, now);
        let recency = 1.0 / (1.0 + days / 10.0);
        let frequency = ((1.0 + memory.observations as f64).ln() / 6.0_f64.ln()).min(1.0);
        let mut score = 0.58 * relevance
            + 0.12 * recency
            + 0.06 * frequency
            + 0.18 * f64::from(pending)
            + 0.10 * f64::from(returning)
            + 0.03 * f64::from(kind_weight);
        if let Some(fb) = fb {
            score += fb.adjustment();
        }
        score
    }

    /// Choose and word one local recommendation. Commits cooldowns when it shows one.
    pub fn recommend_local(&self, activity: &Episode, now: DateTime<Utc>) -> Result<Option<Recall>> {
        self.recommend_local_mode(activity, now, true)
    }

    /// Same choice without cooldowns, for evaluation.
    #[cfg(test)]
    pub(crate) fn recommend_local_dry(&self, activity: &Episode, now: DateTime<Utc>) -> Result<Option<Recall>> {
        self.recommend_local_mode(activity, now, false)
    }

    fn recommend_local_mode(&self, activity: &Episode, now: DateTime<Utc>, commit: bool) -> Result<Option<Recall>> {
        use crate::filter::denylist_hit;
        if !self.capturing()
            || self.cooling("all", now)
            || denylist_hit(&self.denylist(), &activity.app, activity.url.as_deref())
        {
            return Ok(None);
        }
        let context = format!("{}\n{}\n{}", activity.window_title, activity.headings.join("\n"), activity.text);
        if crate::memory::SECRET.is_match(&context) {
            return Ok(None);
        }
        let composing = crate::memory::compose(activity);
        let lex: Vec<LexCandidate> = self.lexical_candidates(activity, now)?;
        // Compose windows keep the draft-aware word matching only.
        let graph = if composing { vec![] } else { self.graph_candidates(activity, now)? };
        let prefs = self.learning();
        let feedback = self.local_feedback(now);
        let all = self.topics_for(now)?;
        let mut pool: HashMap<String, Candidate> = HashMap::new();
        for c in lex {
            let relevance = (f64::from(c.score) / LEX_SCALE).clamp(0.0, 1.0);
            let pending = c.pending || unfinished(&c.recall.memory);
            pool.insert(
                c.recall.memory.id.clone(),
                Candidate {
                    memory: c.recall.memory,
                    reason: c.recall.reason,
                    relevance,
                    lexical: true,
                    returning: c.returning,
                    pending,
                    named: c.named,
                    via: None,
                    place: false,
                },
            );
        }
        for (hit, memory) in graph {
            let relevance = (hit.score / GRAPH_SCALE).clamp(0.0, 1.0);
            let pending = unfinished(&memory);
            pool.entry(memory.id.clone())
                .and_modify(|c| {
                    c.lexical = true;
                    c.place |= hit.via == "place";
                    // Both signals agree: strengthen, but never above 1.
                    c.relevance = (c.relevance + 0.5 * relevance).min(1.0);
                })
                .or_insert(Candidate {
                    memory,
                    reason: String::new(),
                    relevance,
                    lexical: false,
                    returning: false,
                    pending,
                    named: false,
                    via: Some(hit.via),
                    place: hit.via == "place",
                });
        }
        let mut scored: Vec<(f64, Candidate)> = Vec::new();
        for (_, c) in pool {
            let kind_weight = prefs.get(&c.memory.kind).copied().unwrap_or_default();
            if kind_weight <= -2 || self.cooling(&c.memory.id, now) {
                continue;
            }
            if superseded(&c.memory, &all) {
                continue;
            }
            // Reopening a note and being shown that same note is not a
            // recommendation. Returning to unfinished work is kept.
            if !c.returning
                && c.memory.sources[0].title == activity.window_title
                && c.memory.sources[0].app == activity.app
            {
                continue;
            }
            let fb = feedback.get(&c.memory.id);
            // Two explicit "not useful" votes silence a memory until it is seen again later.
            if fb.is_some_and(|f| f.negative >= 1.8) {
                continue;
            }
            // Repeated dismissals or ignored popups mean this memory is not
            // wanted in this period; stop offering it until the votes fade.
            if fb.is_some_and(|f| f.dismissed + 0.5 * f.ignored >= 2.4) {
                continue;
            }
            // Being on the same site or repository as a memory is a strong cue
            // for what the user is doing, stronger than a loose word overlap.
            let s = Self::combined_score(c.relevance, &c.memory, c.pending, c.returning, kind_weight, fb, now)
                + 0.08 * f64::from(c.place);
            scored.push((s, c));
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.memory.id.cmp(&b.1.memory.id)));
        let Some((best_score, best)) = scored.first() else {
            return Ok(None);
        };
        // Word-match candidates already passed their own relevance rules, so the
        // floor only guards memories that the graph alone proposed.
        if !best.lexical && *best_score < MIN_SHOW {
            return Ok(None);
        }
        if let Some((second, _)) = scored.get(1) {
            if best_score - second < MIN_GAP {
                return Ok(None);
            }
        }
        let graph_only = best.via.is_some();
        if graph_only && self.graph_budget_full(now) {
            return Ok(None);
        }
        let reason = word(best, now);
        let recall = Recall { memory: best.memory.clone(), reason, ai: false };
        if commit {
            self.snooze_topic(&recall.memory.id, now, Duration::hours(4))?;
            self.snooze_topic("all", now, Duration::minutes(5))?;
            if graph_only {
                self.graph_budget_spend(now)?;
            }
        }
        Ok(Some(recall))
    }
}


#[cfg(test)]
mod eval {
    use super::*;
    use crate::episodes::hash_text;
    use tempfile::tempdir;

    fn ep(id: &str, app: &str, title: &str, url: Option<&str>, text: &str, at: DateTime<Utc>) -> Episode {
        Episode {
            id: id.into(),
            started_at: at.to_rfc3339(),
            ended_at: at.to_rfc3339(),
            app: app.into(),
            window_title: title.into(),
            url: url.map(str::to_owned),
            domain: url.and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(str::to_owned)),
            text: text.into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: hash_text(&format!("{id}{text}")),
            summary: None,
            ingested: false,
        }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("e.db")).unwrap();
        s.set_kv("consented", "1").unwrap();
        s.set_kv("paused", "0").unwrap();
        (dir, s)
    }

    struct Case {
        name: &'static str,
        build: fn(&Store, DateTime<Utc>),
        screen: fn(DateTime<Utc>) -> Episode,
        /// Expected memory name, or None when the right behaviour is to stay quiet.
        expect: Option<&'static str>,
    }

    fn names(r: Option<Recall>) -> Option<String> {
        r.map(|r| r.memory.name)
    }

    fn eq(got: &Option<String>, want: Option<&str>) -> bool {
        match (got, want) {
            (None, None) => true,
            (Some(g), Some(w)) => g.to_lowercase().contains(&w.to_lowercase()),
            _ => false,
        }
    }

    #[test]
    fn evaluation_before_and_after() {
        let now = Utc::now();
        let d = |n: i64| now - Duration::days(n);
        let cases: Vec<Case> = vec![
            Case {
                name: "cold email draft recalls the matching project",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas — README", Some("https://notes.example/readme"), "Atlas helps clinics automate patient intake and appointment scheduling.", n - Duration::days(2))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Compose — Gmail", Some("https://mail.example/"), "New message\nCold outreach to clinics about patient intake\nSend", n),
                expect: Some("Atlas"),
            },
            Case {
                name: "birthday preference for Maya",
                build: |s, n| {
                    s.insert_episode(&ep("m", "chrome.exe", "Maya birthday", None, "Maya prefers dark chocolate and almond cake for birthdays.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Birthday shopping for Maya", None, "Bakery menu and gift ideas", n),
                expect: Some("Maya"),
            },
            Case {
                name: "dentist plan resurfaces at check-in",
                build: |s, n| {
                    s.insert_episode(&ep("d", "chrome.exe", "Dentist appointment", None, "Next step: bring your blue insurance card to the dental clinic.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Dental clinic check-in", None, "Please have an insurance card ready", n),
                expect: Some("Dentist appointment"),
            },
            Case {
                name: "decoy: unrelated compose window stays quiet",
                build: |s, n| {
                    s.insert_episode(&ep("m", "chrome.exe", "Maya birthday", None, "Maya prefers dark chocolate and almond cake for birthdays.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Compose — Gmail", Some("https://mail.example/"), "Please review the quarterly budget.", n),
                expect: None,
            },
            Case {
                name: "decoy: album named Atlas is not the project",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas", None, "Atlas is a tool for hospital care coordination.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "spotify.exe", "Music player", None, "A new album called Atlas", n),
                expect: None,
            },
            Case {
                name: "decoy: family picnic draft stays quiet",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas", None, "Atlas is a tool for hospital care coordination.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Compose — Gmail", Some("https://mail.example/"), "New message. Family picnic on Sunday. Send", n),
                expect: None,
            },
            Case {
                name: "intro draft may mention a recent project",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas", None, "Atlas is a tool for hospital care coordination.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Compose — Gmail", Some("https://mail.example/"), "New message. Cold email to a potential collaborator.", n),
                expect: Some("Atlas"),
            },
            Case {
                name: "graph: same wiki, no shared words",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas notes", Some("https://wiki.harbor.test/atlas"), "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", n - Duration::days(2))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Weekly board", Some("https://wiki.harbor.test/board"), "Columns are ready for the standup agenda and the rota.", n),
                expect: Some("Atlas"),
            },
            Case {
                name: "graph decoy: same app, unrelated site",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas notes", Some("https://wiki.harbor.test/atlas"), "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", n - Duration::days(2))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Weather", Some("https://forecast.example/today"), "Light rain expected in the afternoon near the coast.", n),
                expect: None,
            },
            Case {
                name: "returning to an unfinished repo in the editor",
                build: |s, n| {
                    s.insert_episode(&ep("e", "Code.exe", "beacon - Visual Studio Code", None, "Project Beacon. Next step: write the retry logic for failed sync jobs.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "Code.exe", "beacon - Visual Studio Code", None, "src/sync.ts export function sync", n),
                expect: Some("beacon"),
            },
            Case {
                name: "feedback: a memory marked not useful twice stays quiet",
                build: |s, n| {
                    s.insert_episode(&ep("m", "chrome.exe", "Maya birthday", None, "Maya prefers dark chocolate and almond cake for birthdays.", n - Duration::days(1))).unwrap();
                    let id = s.local_library().unwrap()[0].id.clone();
                    s.note_local_feedback(&id, "wrong").unwrap();
                    s.note_local_feedback(&id, "wrong").unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Birthday shopping for Maya", None, "Bakery menu and gift ideas", n),
                expect: None,
            },
            Case {
                name: "same site unfinished project beats a loose word overlap",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas notes", Some("https://wiki.harbor.test/atlas"), "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", n - Duration::days(2))).unwrap();
                    s.insert_episode(&ep("c", "chrome.exe", "Project Cedar", Some("https://cedar.example/"), "Cedar is a tool for tracking mountain bikes and trail maps.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Weekly board", Some("https://wiki.harbor.test/board"), "Mountain bikes and trail maps columns are ready for the standup agenda.", n),
                expect: Some("Atlas"),
            },
            Case {
                name: "feedback: dismissing one of two tied memories lets the other show",
                build: |s, n| {
                    s.insert_episode(&ep("m", "chrome.exe", "Maya birthday", None, "Maya prefers dark chocolate and almond cake for birthdays.", n - Duration::days(1))).unwrap();
                    s.insert_episode(&ep("p", "chrome.exe", "Party plan", None, "We decided on dark chocolate and almond cake for the party.", n - Duration::days(1))).unwrap();
                    for m in s.local_library().unwrap() {
                        if m.name.starts_with("Maya") {
                            s.note_local_feedback(&m.id, "dismissed").unwrap();
                            s.note_local_feedback(&m.id, "dismissed").unwrap();
                        }
                    }
                },
                screen: |n| ep("s", "chrome.exe", "Bakery", None, "Dark chocolate and almond cake menu", n),
                expect: Some("Party plan"),
            },
            Case {
                name: "two equally tied memories stay quiet",
                build: |s, n| {
                    s.insert_episode(&ep("m", "chrome.exe", "Maya birthday", None, "Maya prefers dark chocolate and almond cake for birthdays.", n - Duration::days(1))).unwrap();
                    s.insert_episode(&ep("p", "chrome.exe", "Party plan", None, "We decided on dark chocolate and almond cake for the party.", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Bakery", None, "Dark chocolate and almond cake menu", n),
                expect: None,
            },
            Case {
                name: "succession: opening the follow-up note recalls the linked project, no shared words",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas notes", Some("https://docs.atlas-notes.test/a"), "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", n - Duration::days(3))).unwrap();
                    s.insert_episode(&ep("p", "notepad.exe", "Thursday visit", None, "Remember to bring the printed consent forms and the badge.", n - Duration::days(3) + Duration::minutes(10))).unwrap();
                },
                screen: |n| ep("s", "notepad.exe", "Thursday visit", None, "Agenda", n),
                expect: Some("Atlas"),
            },
            Case {
                name: "superseded: a task finished later is not offered as unfinished",
                build: |s, n| {
                    s.insert_episode(&ep("w", "Code.exe", "Echo - Visual Studio Code", None, "Project Echo. Next step: run the migration on staging before deploying.", n - Duration::days(3))).unwrap();
                    s.insert_episode(&ep("done", "chrome.exe", "Echo - Deployments", None, "Migration completed and deployed", n - Duration::days(1))).unwrap();
                },
                screen: |n| ep("s", "Code.exe", "Echo - Visual Studio Code", None, "src/main.rs fn main", n),
                expect: None,
            },
            Case {
                name: "repeated dismissals: a memory dismissed three times stays quiet",
                build: |s, n| {
                    s.insert_episode(&ep("m", "chrome.exe", "Maya birthday", None, "Maya prefers dark chocolate and almond cake for birthdays.", n - Duration::days(1))).unwrap();
                    let id = s.local_library().unwrap()[0].id.clone();
                    for _ in 0..3 {
                        s.note_local_feedback(&id, "dismissed").unwrap();
                    }
                },
                screen: |n| ep("s", "chrome.exe", "Birthday shopping for Maya", None, "Bakery menu and gift ideas", n),
                expect: None,
            },
            Case {
                name: "paused capture stays quiet",
                build: |s, n| {
                    s.insert_episode(&ep("a", "chrome.exe", "Project Atlas notes", Some("https://wiki.harbor.test/atlas"), "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", n - Duration::days(2))).unwrap();
                    s.set_kv("paused", "1").unwrap();
                },
                screen: |n| ep("s", "chrome.exe", "Weekly board", Some("https://wiki.harbor.test/board"), "Columns are ready for the standup agenda and the rota.", n),
                expect: None,
            },
        ];
        let _ = d;
        let (mut before_ok, mut after_ok) = (0, 0);
        println!("\ncase | expected | before | after");
        for c in &cases {
            let (_d1, s1) = store();
            (c.build)(&s1, now);
            let before = names(s1.previous_engine(&(c.screen)(now), now).unwrap());
            let (_d2, s2) = store();
            (c.build)(&s2, now);
            let after = names(s2.recommend_local_dry(&(c.screen)(now), now).unwrap());
            let b = eq(&before, c.expect);
            let a = eq(&after, c.expect);
            before_ok += b as usize;
            after_ok += a as usize;
            println!("{} | {:?} | {:?} {} | {:?} {}", c.name, c.expect, before, if b { "ok" } else { "MISS" }, after, if a { "ok" } else { "MISS" });
        }
        println!("before {before_ok}/{}  after {after_ok}/{}", cases.len(), cases.len());
        assert!(after_ok >= before_ok, "combined ranking regressed");
    }

    #[test]
    fn card_wording_names_the_unfinished_step() {
        let now = Utc::now();
        let (_d, s) = store();
        s.insert_episode(&ep("a", "chrome.exe", "Project Atlas notes", Some("https://wiki.harbor.test/atlas"), "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.", now - Duration::days(2))).unwrap();
        let r = s.recommend_local_dry(&ep("s", "chrome.exe", "Weekly board", Some("https://wiki.harbor.test/board"), "Columns are ready for the standup agenda and the rota.", now), now).unwrap().unwrap();
        println!("reason: {}", r.reason);
        assert!(r.reason.contains("finish the intake form"), "{}", r.reason);
    }

    #[test]
    fn copied_cards_are_learned_and_dismissed_cards_lose_weight() {
        let now = Utc::now();
        let (_d, s) = store();
        s.insert_episode(&ep("m", "chrome.exe", "Maya birthday", None, "Maya prefers dark chocolate and almond cake for birthdays.", now - Duration::days(1))).unwrap();
        let id = s.local_library().unwrap()[0].id.clone();
        s.note_local_feedback(&id, "copied").unwrap();
        let fb = s.local_feedback(now);
        assert!(fb[&id].positive > 0.9);
        s.note_local_feedback(&id, "dismissed").unwrap();
        assert!(s.local_feedback(now)[&id].dismissed > 0.9);
    }
}
