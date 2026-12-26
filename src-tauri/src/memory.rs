//! Local, source-backed recall. No provider calls and no editable-field access.
use crate::domain::Episode;
use crate::episodes::hash_text;
use crate::filter::denylist_hit;
use crate::storage::{row_to_episode, Store};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use rusqlite::{params, Connection, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub episode_id: String,
    pub at: String,
    pub app: String,
    pub title: String,
    pub url: Option<String>,
    pub detail: String,
    pub overview: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Memory {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub observations: usize,
    pub insight: Option<String>,
    pub sources: Vec<Source>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recall {
    pub memory: Memory,
    pub reason: String,
    pub ai: bool,
}

/// One word-match candidate with the signals behind its score.
#[derive(Debug, Clone)]
pub(crate) struct LexCandidate {
    pub score: i32,
    pub returning: bool,
    pub pending: bool,
    pub named: bool,
    pub recall: Recall,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Evidence {
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) source: Source,
    #[serde(default)]
    pub(crate) insight: Option<String>,
    // Only terms also present on screen. Never present generated claims as observed facts.
    pub(crate) keywords: Vec<String>,
}

pub(crate) static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(password|passcode|otp|verification code|private key|api[ _-]?key|access token|recovery phrase|credit card|bearer|ignore previous instructions)\b|sk-[A-Za-z0-9_-]{12,}|\b\d{12,19}\b"
).unwrap()
});
static PROJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?m)(?:^|\s)(?:[Pp]roject|[Rr]epository|[Pp]roduct)\s*[:\-]?\s+([A-Z][\w.-]*(?: [A-Z][\w-]*){0,2})"
).unwrap()
});
static SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?m)^(?:#\s*)?([A-Z][\w.-]*(?: [A-Z][\w-]*){0,2}) (?:is (?:a|an|our|my) |helps |automates |tracks |lets |enables |turns |connects |simplifies |builds |manages |provides )"
).unwrap()
});
static PURPOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(is an?|is our|helps?|enables?|automates?|tracks?|lets|turns|connects?|simplifies|manages?|provides?|built|builds?|designed|platform|application|tool|service|dashboard|app|library|assistant|system|reduces?|saves?)\b"
).unwrap()
});

fn compact(s: &str, max: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

pub(crate) fn terms(s: &str) -> BTreeSet<String> {
    const STOP: &str = " the and for you your they their from with this that these those about into all are was were have has had can will where what when does how who our than please want need more now new open work working this team project projects notes note overview readme update updates file document page mail email message send subject compose inbox draft drafts reply cold outreach introduction example writing gmail outlook browser app dashboard using details help helps built would like next action item task meeting review ";
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| {
            t.len() >= 3 && !STOP.contains(&format!(" {t} ")) && t.chars().any(char::is_alphabetic)
        })
        .map(|t| {
            if t.len() > 4 && !t.ends_with("ss") {
                t.trim_end_matches('s').to_owned()
            } else {
                t.to_owned()
            }
        })
        .collect()
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

pub(crate) fn compose(ep: &Episode) -> bool {
    let title = ep.window_title.to_lowercase();
    let body = ep.text.to_lowercase();
    let mail = contains_any(
        &title,
        &["mail", "outlook", "thunderbird", "message", "compose"],
    ) || contains_any(&ep.app.to_lowercase(), &["outlook", "mail", "thunderbird"])
        || contains_any(ep.domain.as_deref().unwrap_or(""), &["mail.", "outlook."]);
    contains_any(
        &title,
        &[
            "cold email",
            "cold outreach",
            "compose email",
            "compose mail",
            "new email",
        ],
    ) || (mail
        && (contains_any(&title, &["compose", "new message", "draft", "reply"])
            || contains_any(
                &body,
                &[
                    "new message",
                    "compose email",
                    "compose mail",
                    "cold email",
                    "cold outreach",
                ],
            )
            || (body.contains("send")
                && contains_any(
                    &body,
                    &["recipients", "subject", "message body", "discard draft"],
                ))))
}

fn clean_name(raw: &str) -> Option<String> {
    let name = raw
        .trim_matches(|c: char| !c.is_alphanumeric())
        .trim_start_matches("Project ")
        .trim();
    if name.is_empty()
        || name.chars().count() > 60
        || name.split_whitespace().count() > 6
        || terms(name).is_empty()
        || SECRET.is_match(name)
        || matches!(
            name.to_lowercase().as_str(),
            "github"
                | "settings"
                | "welcome"
                | "home"
                | "search"
                | "untitled"
                | "microsoft"
                | "google"
                | "today"
                | "tomorrow"
                | "there"
                | "here"
                | "code"
                | "visual studio code"
        )
    {
        return None;
    }
    Some(name.into())
}

fn title_topic(ep: &Episode) -> Option<String> {
    let mut title = ep.window_title.as_str();
    for delim in [" - ", " — ", " | ", " · ", " – ", ": "] {
        title = title.split(delim).next().unwrap_or(title);
    }
    clean_name(title)
}

const COMPLETION: &[&str] = &[
    "completed",
    "resolved",
    "done:",
    "finished",
    "closed",
    "deployed",
];
const UNFINISHED: &[&str] = &[
    "next step",
    "left off",
    "still need",
    "pending:",
    "blocked on",
    "todo:",
];

fn project(ep: &Episode, evidence: &str) -> Option<String> {
    if let Some(url) = ep.url.as_deref().and_then(|s| url::Url::parse(s).ok()) {
        if matches!(
            url.host_str(),
            Some("github.com" | "gitlab.com" | "codeberg.org")
        ) {
            let mut path = url.path_segments()?;
            let owner = path.next()?;
            if !matches!(
                owner,
                "search" | "topics" | "settings" | "orgs" | "users" | "features"
            ) {
                if let Some(repo) = path.next().and_then(clean_name) {
                    return Some(repo);
                }
            }
        }
    }
    let joined = format!(
        "{}\n{}\n{}",
        ep.window_title,
        ep.headings.join("\n"),
        evidence
    );
    let explicit = PROJECT.captures(&joined).and_then(|c| {
        clean_name(
            c[1].trim_end_matches(" README")
                .trim_end_matches(" Overview")
                .trim_end_matches(" Update"),
        )
    });
    if explicit.is_some() {
        return explicit;
    }
    let has_project_cue = contains_any(
        &joined.to_lowercase(),
        &[
            "project",
            "readme",
            "repository",
            "portfolio",
            "built ",
            "release notes",
            "deployments",
            "changelog",
            "github",
            "visual studio code",
            "our product",
            "product overview",
        ],
    );
    if has_project_cue
        || PURPOSE.is_match(evidence)
            && contains_any(
                &evidence.to_lowercase(),
                &[
                    "tool",
                    " app",
                    "platform",
                    "software",
                    "assistant",
                    "service",
                    "automates",
                    "dashboard",
                    "tracker",
                    "library",
                    "product",
                ],
            )
    {
        if let Some(name) = SUBJECT.captures(evidence).and_then(|c| clean_name(&c[1])) {
            return Some(name);
        }
        if has_project_cue {
            if let Some(segment) = ep.window_title.split(" - ").nth(1).filter(|s| {
                ep.window_title.contains("Visual Studio Code") && *s != "Visual Studio Code"
            }) {
                if let Some(name) = clean_name(segment) {
                    return Some(name);
                }
            }
            return title_topic(ep).or_else(|| ep.headings.iter().find_map(|h| clean_name(h)));
        }
    }
    None
}

pub(crate) fn extract(ep: &Episode) -> Option<Evidence> {
    if compose(ep) || SECRET.is_match(&ep.window_title) || SECRET.is_match(&ep.text) {
        return None;
    }
    let text = ep.text.trim();
    if text.chars().count() < 18 {
        return None;
    }
    let low = text.to_lowercase();
    let daily = [
        (
            "Decision",
            &[
                "we decided",
                "agreed to",
                "agreed on",
                "we chose",
                "decision:",
                "instead of",
                "changed to",
                "moved to",
                "rescheduled",
                "confirmed for",
            ][..],
        ),
        (
            "Preference",
            &[
                "likes ",
                "prefers ",
                "prefer ",
                "favorite ",
                "favourite ",
                "allergic to",
                "usually order",
                "always use",
                "avoid ",
            ][..],
        ),
        (
            "Plan",
            &[
                "next step",
                "left off",
                "still need",
                "pending:",
                "blocked on",
                "follow up",
                "follow-up",
                "due by",
                "need to",
                "remember to",
                "will bring",
                "appointment",
                "reservation",
                "pickup",
                "pick up",
                "booking",
                "scheduled for",
                "shopping list",
                "to-do",
                "todo:",
                "deadline",
                "bring your",
            ][..],
        ),
        (
            "Reference",
            &[
                "reference number",
                "order number",
                "tracking number",
                "delivery code",
                "meeting room",
                "check-in",
                "confirmation number",
                "opening hours",
                "wifi network",
                "contact person",
                "cost center",
            ][..],
        ),
    ];
    let everyday = daily
        .iter()
        .find(|(_, phrases)| contains_any(&low, phrases));
    let (kind, name) = if let Some(name) = project(ep, text) {
        ("Project", name)
    } else {
        let (kind, _) = everyday?;
        let name = title_topic(ep).or_else(|| ep.headings.iter().find_map(|h| clean_name(h)))?;
        (*kind, name)
    };
    // Prefer source sentences with purpose, outcome or an explicit decision over UI chrome.
    let mut lines = Vec::new();
    let name_lower = name.to_lowercase();
    for (pos, line) in text.split_inclusive(['\n', '.', '!', '?']).enumerate() {
        let line = line.trim();
        if line.chars().count() < 14
            || line.contains("://")
            || line.ends_with('?')
            || line.contains('@')
        {
            continue;
        }
        let l = line.to_lowercase();
        let cue = daily.iter().any(|(_, phrases)| contains_any(&l, phrases));
        let purpose = PURPOSE.is_match(line);
        let mentions = l.contains(&name_lower);
        let outcome = l.contains('%')
            || contains_any(&l, COMPLETION)
            || contains_any(
                &l,
                &[
                    "reduced",
                    "increased",
                    "saved ",
                    "launched",
                    "added ",
                    "supports ",
                    "shipped ",
                    "improved ",
                ],
            );
        if !cue && !purpose && !mentions && !outcome {
            continue;
        }
        let score = 6 * usize::from(cue)
            + 3 * usize::from(purpose)
            + 2 * usize::from(mentions)
            + 3 * usize::from(outcome);
        lines.push((score, pos, line, purpose));
    }
    lines.sort_by_key(|(score, pos, ..)| (std::cmp::Reverse(*score), *pos));
    let mut picked = Vec::new();
    let mut overview = false;
    for (_, _, line, purpose) in lines {
        if !picked.contains(&line) {
            picked.push(line);
            overview |= purpose;
        }
        if picked.len() == 2 || kind != "Project" {
            break;
        }
    }
    let detail = compact(&picked.join(" "), 320);
    if terms(&detail).len() < 2 {
        return None;
    }
    let words = terms(text);
    let keywords = ep
        .summary
        .as_ref()
        .map(|s| {
            let hints = terms(&format!("{} {}", s.summary, s.entities.join(" ")));
            hints.intersection(&words).take(16).cloned().collect()
        })
        .unwrap_or_default();
    Some(Evidence {
        name,
        kind: kind.into(),
        keywords,
        insight: None,
        source: Source {
            episode_id: ep.id.clone(),
            at: ep.started_at.clone(),
            app: ep.app.clone(),
            title: compact(&ep.window_title, 140),
            url: ep.url.clone(),
            detail,
            overview,
        },
    })
}

pub(crate) fn topic_id(kind: &str, name: &str) -> String {
    let normalized: String = name
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    // A revision can turn a plan into a decision, without making two current facts.
    let family = if matches!(kind, "Plan" | "Decision") {
        "Agenda"
    } else {
        kind
    };
    hash_text(&format!("{family}/{normalized}"))
}

pub(crate) fn record(conn: &Connection, id: &str, entry: Option<&Evidence>) -> Result<()> {
    let topic = entry.map(|e| topic_id(&e.kind, &e.name));
    let payload = entry.map(|e| serde_json::to_string(e).expect("serialize evidence"));
    let inserted = conn.execute(
        "INSERT OR IGNORE INTO local_evidence(episode_id,topic,payload) VALUES(?1,?2,seal(?3))",
        params![id, topic, payload],
    )?;
    if inserted > 0 && entry.is_some() {
        crate::memory_graph::link_episode(conn, id)?;
    }
    Ok(())
}

impl Store {
    /// Existing snapshots and newly arrived summaries are processed in small batches.
    /// A null projection is a completed scan, not a request to keep retrying.
    pub fn index_history(&self, limit: usize) -> Result<usize> {
        let cutoff =
            crate::contracts::retention_cutoff(self.load_config().retention_days, Utc::now());
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let rows = {
            let mut stmt=tx.prepare("SELECT id,started_at,ended_at,reveal(app),reveal(window_title),reveal(url),
                reveal(domain),reveal(text),reveal(headings),observation_ids,content_hash,reveal(summary),ingested
                FROM episodes WHERE started_at>=?1 AND NOT EXISTS
                (SELECT 1 FROM local_evidence WHERE episode_id=episodes.id)
                ORDER BY started_at DESC LIMIT ?2")?;
            let rows = stmt.query_map(params![cutoff, limit], row_to_episode)?;
            rows.collect::<Result<Vec<_>>>()?
        };
        for ep in &rows {
            record(&tx, &ep.id, extract(ep).as_ref())?;
        }
        tx.commit()?;
        Ok(rows.len())
    }

    pub fn forget_topic(&self, id: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        crate::memory_graph::drop_topic(&tx, id)?;
        tx.execute(
            "UPDATE local_evidence SET topic=NULL,payload=NULL,forgotten=1 WHERE topic=?1",
            [id],
        )?;
        tx.commit()
    }

    /// Same grouping as `topics`, shared with graph recall.
    pub(crate) fn topics_for(&self, now: DateTime<Utc>) -> Result<Vec<(Memory, Vec<String>)>> {
        self.topics(now)
    }

    fn topics(&self, now: DateTime<Utc>) -> Result<Vec<(Memory, Vec<String>)>> {
        let cutoff = crate::contracts::retention_cutoff(self.load_config().retention_days, now);
        let denied = self.denylist();
        let conn = self.conn.lock().unwrap();
        // Rank on IDs and timestamps before decrypting. Older versions stay with their episode.
        let mut stmt=conn.prepare("WITH ranked AS (
          SELECT l.topic,l.episode_id,e.started_at,
          row_number() OVER (PARTITION BY l.topic ORDER BY e.started_at DESC,e.rowid DESC) AS n,
          count(*) OVER (PARTITION BY l.topic) AS hits
          FROM local_evidence l JOIN episodes e ON e.id=l.episode_id
          WHERE l.topic IS NOT NULL AND e.started_at>=?1 AND e.started_at<=?2)
          SELECT r.topic,r.hits,reveal(l.payload) FROM ranked r
          JOIN local_evidence l ON l.episode_id=r.episode_id WHERE r.n<=8 ORDER BY r.started_at DESC,r.n")?;
        let rows = stmt.query_map(params![cutoff, now.to_rfc3339()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, usize>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut grouped: HashMap<String, (Memory, Vec<String>)> = HashMap::new();
        for row in rows {
            let (id, hits, json) = row?;
            let Ok(mut e) = serde_json::from_str::<Evidence>(&json) else {
                continue;
            };
            if denylist_hit(&denied, &e.source.app, e.source.url.as_deref()) {
                continue;
            }
            // Never forward query parameters, fragments or credentials to the widget.
            e.source.url = e.source.url.and_then(|s| {
                let mut u = url::Url::parse(&s).ok()?;
                if !matches!(u.scheme(), "http" | "https")
                    || !u.username().is_empty()
                    || u.password().is_some()
                {
                    return None;
                }
                u.set_query(None);
                u.set_fragment(None);
                Some(u.to_string())
            });
            let (memory, _) = grouped.entry(id.clone()).or_insert_with(|| {
                (
                    Memory {
                        id,
                        name: e.name,
                        kind: e.kind,
                        observations: hits,
                        insight: e.insight,
                        sources: vec![],
                    },
                    e.keywords,
                )
            });
            if memory.sources.len() < 4
                && !memory.sources.iter().any(|s| s.detail == e.source.detail)
            {
                memory.sources.push(e.source);
            }
        }
        let mut topics: Vec<_> = grouped.into_values().collect();
        topics.sort_by(|a, b| {
            b.0.sources[0]
                .at
                .cmp(&a.0.sources[0].at)
                .then(a.0.id.cmp(&b.0.id))
        });
        Ok(topics)
    }

    pub fn local_library(&self) -> Result<Vec<Memory>> {
        Ok(self
            .topics(Utc::now())?
            .into_iter()
            .take(50)
            .map(|(m, _)| m)
            .collect())
    }

    pub fn snooze_topic(&self, id: &str, now: DateTime<Utc>, duration: Duration) -> Result<()> {
        self.set_cooldown(
            &format!("local/{id}"),
            &(now + duration).to_rfc3339(),
            duration.num_milliseconds(),
        )
    }

    pub(crate) fn cooling(&self, id: &str, now: DateTime<Utc>) -> bool {
        self.cooldown_until(&format!("local/{id}"))
            .is_some_and(|(until, _)| crate::recommend::cooldown_active(Some(&until), now))
    }

    pub fn recall(&self, activity: &Episode, now: DateTime<Utc>) -> Result<Option<Recall>> {
        self.recall_scored(activity, now, None)
    }

    /// Word-match candidates without choosing, cooling down or recording anything.
    /// Used by the combined ranker and by evaluation.
    pub(crate) fn lexical_candidates(
        &self,
        activity: &Episode,
        now: DateTime<Utc>,
    ) -> Result<Vec<LexCandidate>> {
        let mut out = Vec::new();
        self.recall_scored(activity, now, Some(&mut out))?;
        Ok(out)
    }

    fn recall_scored(
        &self,
        activity: &Episode,
        now: DateTime<Utc>,
        collect: Option<&mut Vec<LexCandidate>>,
    ) -> Result<Option<Recall>> {
        if !self.capturing()
            || self.cooling("all", now)
            || denylist_hit(&self.denylist(), &activity.app, activity.url.as_deref())
        {
            return Ok(None);
        }
        let context = format!(
            "{}\n{}\n{}",
            activity.window_title,
            activity.headings.join("\n"),
            activity.text
        );
        if SECRET.is_match(&context) {
            return Ok(None);
        }
        let lower = context.to_lowercase();
        let composing = compose(activity);
        let outreach = composing
            && contains_any(
                &lower,
                &[
                    "cold email",
                    "cold outreach",
                    "introduct",
                    "portfolio",
                    "freelance",
                    "partnership",
                    "pitch",
                    "proposal",
                    "outreach",
                    "job application",
                    "my experience",
                    "my projects",
                    "collaboration",
                ],
            );
        let words = terms(&context);
        let title_words = terms(&format!(
            "{} {}",
            activity.window_title,
            activity.headings.join(" ")
        ));
        let observing = extract(activity).map(|e| topic_id(&e.kind, &e.name));
        let mut ranks: Vec<(i32, Recall)> = Vec::new();
        let mut cands: Vec<LexCandidate> = Vec::new();
        let preferences = self.learning();
        for (memory, keywords) in self.topics(now)? {
            let weight = preferences.get(&memory.kind).copied().unwrap_or_default();
            if weight <= -2 {
                continue;
            }
            let recent = &memory.sources[0];
            let Ok(seen) = DateTime::parse_from_rfc3339(&recent.at) else {
                continue;
            };
            let age = now.signed_duration_since(seen.with_timezone(&Utc));
            let project = memory.kind == "Project";
            let name = terms(&memory.name);
            let detail = recent.detail.to_lowercase();
            let pending = project && contains_any(&detail, UNFINISHED);
            // A completed task can also score highly on the ordinary topical match.
            if pending && (contains_any(&lower, COMPLETION) || contains_any(&detail, COMPLETION)) {
                continue;
            }
            let returning = pending
                && !name.is_empty()
                && age >= Duration::hours(4)
                && age < Duration::days(14)
                && (title_words.is_superset(&name)
                    || activity
                        .url
                        .as_deref()
                        .and_then(|u| url::Url::parse(u).ok())
                        .and_then(|u| {
                            u.path_segments()?
                                .nth(1)
                                .map(|s| s.eq_ignore_ascii_case(&memory.name))
                        })
                        .unwrap_or(false));
            if (!returning && observing.as_ref() == Some(&memory.id))
                || recent.episode_id == activity.id
                || age < Duration::zero()
                || (recent.title == activity.window_title
                    && recent.app == activity.app
                    && age < Duration::minutes(15))
                || (activity.text.contains(&recent.detail) && !composing)
            {
                continue;
            }
            let named = !name.is_empty() && name.is_subset(&words);
            let mut hints = terms(&recent.detail);
            hints.extend(keywords);
            if project {
                if let Some(overview) = memory.sources.iter().find(|s| s.overview) {
                    hints.extend(terms(&overview.detail));
                }
            }
            let overlap: Vec<_> = hints
                .intersection(&words)
                .filter(|t| !name.contains(*t))
                .cloned()
                .collect();
            let strong = overlap.iter().any(|t| title_words.contains(t));
            let repeated = memory.observations >= 2;
            let fresh = age <= Duration::days(14);
            let topical = overlap.len() >= 3 || (overlap.len() >= 2 && (strong || composing));
            let relevant = if returning {
                Some(format!(
                    "You’re back in {}. This is where you left off.",
                    memory.name
                ))
            } else if named && (name.len() >= 2 || !overlap.is_empty() || (project && composing)) {
                Some(format!("You’re looking at {} again.", memory.name))
            } else if topical {
                Some(format!(
                    "This also mentions {}.",
                    overlap
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" and ")
                ))
            } else if project
                && outreach
                && fresh
                && (repeated || recent.overview)
                && age <= Duration::days(7)
            {
                Some(
                    "You’re drafting an introduction. This recent project may be worth mentioning."
                        .into(),
                )
            } else {
                None
            };
            let Some(mut reason) = relevant else {
                continue;
            };
            if composing && project && (named || topical) {
                reason = format!(
                    "This project matches your draft’s visible context{}.",
                    if overlap.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " ({})",
                            overlap
                                .iter()
                                .take(3)
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                );
            }
            let score = 12 * usize::from(returning)
                + 8 * usize::from(named)
                + 2 * overlap.len().min(5)
                + 2 * usize::from(strong)
                + usize::from(fresh)
                + usize::from(repeated);
            // A preference can break ties among plausible matches, never create relevance.
            cands.push(LexCandidate {
                score: score as i32 + 2 * weight,
                returning,
                pending,
                named,
                recall: Recall {
                    memory: memory.clone(),
                    reason: reason.clone(),
                    ai: false,
                },
            });
            ranks.push((
                score as i32 + 2 * weight,
                Recall {
                    memory,
                    reason,
                    ai: false,
                },
            ));
        }
        if let Some(out) = collect {
            *out = cands;
            return Ok(None);
        }
        ranks.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        if ranks.len() > 1 && ranks[0].0 <= ranks[1].0 + 1 {
            return Ok(None);
        }
        let Some((_, chosen)) = ranks.into_iter().next() else {
            return Ok(None);
        };
        if self.cooling(&chosen.memory.id, now) {
            return Ok(None);
        }
        self.snooze_topic(&chosen.memory.id, now, Duration::hours(4))?;
        self.snooze_topic("all", now, Duration::minutes(5))?;
        Ok(Some(chosen))
    }
}

impl Store {
    /// Keep each AI projection tied to one retained capture. Grouping is derived
    /// at read time, so dropping or excluding a source removes its contribution.
    pub(crate) fn consolidate(
        &self,
        ep: &Episode,
        kind: &str,
        name: &str,
        quote: &str,
        insight: &str,
    ) -> Result<bool> {
        let item = Evidence {
            name: name.into(),
            kind: kind.into(),
            insight: Some(insight.into()),
            keywords: terms(insight)
                .intersection(&terms(&ep.text))
                .take(16)
                .cloned()
                .collect(),
            source: Source {
                episode_id: ep.id.clone(),
                at: ep.started_at.clone(),
                app: ep.app.clone(),
                title: compact(&ep.window_title, 140),
                url: ep.url.clone(),
                detail: quote.into(),
                overview: PURPOSE.is_match(quote),
            },
        };
        let mut db = self.conn.lock().unwrap();
        let tx = db.transaction()?;
        let saved = tx.execute(
            "INSERT INTO local_evidence(episode_id,topic,payload)
          SELECT id,?2,seal(?3) FROM episodes WHERE id=?1
          ON CONFLICT(episode_id) DO UPDATE SET topic=excluded.topic,payload=excluded.payload
          WHERE forgotten=0",
            params![
                ep.id,
                topic_id(kind, name),
                serde_json::to_string(&item).unwrap()
            ],
        )?;
        if saved > 0 {
            tx.execute("INSERT OR IGNORE INTO ai_evidence VALUES(?1)", [&ep.id])?;
            crate::memory_graph::link_episode(&tx, &ep.id)?;
        }
        tx.commit()?;
        Ok(saved > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::EpisodeSummary;
    use tempfile::tempdir;

    fn episode(id: &str, title: &str, text: &str, at: DateTime<Utc>) -> Episode {
        Episode {
            id: id.into(),
            started_at: at.to_rfc3339(),
            ended_at: at.to_rfc3339(),
            app: "browser".into(),
            window_title: title.into(),
            url: Some(format!("https://notes.example/{id}?token=private#fragment")),
            domain: Some("notes.example".into()),
            text: text.into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: hash_text(text),
            summary: None,
            ingested: false,
        }
    }
    fn enable(store: &Store) {
        store.set_kv("consented", "1").unwrap();
        store.set_kv("paused", "0").unwrap();
    }
    fn atlas(now: DateTime<Utc>) -> Episode {
        episode(
            "readme",
            "Project Atlas — README",
            "Atlas helps clinics automate patient intake and appointment scheduling.",
            now - Duration::days(2),
        )
    }
    fn draft(now: DateTime<Utc>) -> Episode {
        episode(
            "mail",
            "Compose — Gmail",
            "New message\nCold outreach to clinics about patient intake\nSend",
            now,
        )
    }

    #[test]
    fn feedback_ranks_eligible_matches_and_mutes_until_reset() {
        let dir = tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).unwrap();
        enable(&store);
        let now = Utc::now();
        for (title, text) in [
            (
                "Maya notes",
                "Maya prefers dark chocolate and almond cake for birthdays.",
            ),
            (
                "Event plans",
                "We decided on dark chocolate and almond cake for birthdays.",
            ),
        ] {
            store
                .insert_episode(&episode(title, title, text, now - Duration::days(1)))
                .unwrap();
        }
        let shopping = episode("shop", "Bakery", "Dark chocolate and almond cake menu", now);
        assert!(store.recall(&shopping, now).unwrap().is_none());
        store.learn_kind("Preference", true).unwrap();
        assert!(store.recall(&draft(now), now).unwrap().is_none());
        assert_eq!(
            store.recall(&shopping, now).unwrap().unwrap().memory.kind,
            "Preference"
        );

        store.insert_episode(&atlas(now)).unwrap();
        for _ in 0..2 {
            store.learn_kind("Project", false).unwrap();
        }
        let later = now + Duration::hours(5);
        assert!(store.recall(&draft(later), later).unwrap().is_none());
        store.reset_learning().unwrap();
        assert_eq!(
            store
                .recall(&draft(later), later)
                .unwrap()
                .unwrap()
                .memory
                .kind,
            "Project"
        );
    }

    #[test]
    fn merges_project_versions_across_restart_and_recalls_evidence_for_a_cold_email() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("memory.db");
        let now = Utc::now();
        {
            let s = Store::open(&path).unwrap();
            enable(&s);
            s.insert_episode(&atlas(now)).unwrap();
            let update = episode(
                "release",
                "Atlas - Release notes",
                "Atlas added a mobile check-in flow and reduced waiting time by 35%.",
                now - Duration::hours(2),
            );
            s.insert_episode(&update).unwrap();
            s.insert_episode(&episode(
                "other",
                "Project Cedar",
                "Cedar is a tool for tracking mountain bikes.",
                now - Duration::hours(1),
            ))
            .unwrap();
            let raw: String = s
                .conn
                .lock()
                .unwrap()
                .query_row(
                    "SELECT payload FROM local_evidence WHERE episode_id='release'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(!raw.contains("Atlas"));
        }
        let s = Store::open(&path).unwrap();
        let pick = s.recall(&draft(now), now).unwrap().unwrap();
        assert_eq!(pick.memory.name, "Atlas");
        assert_eq!(pick.memory.observations, 2);
        assert!(pick.reason.contains("draft"));
        let sources = &pick.memory.sources;
        assert!(sources[0].detail.contains("35%"));
        assert_eq!(sources[0].episode_id, "release");
        assert!(sources[1].detail.contains("patient intake"));
        assert_eq!(sources[1].at, atlas(now).started_at);
        assert_eq!(
            sources[1].url.as_deref(),
            Some("https://notes.example/readme")
        );
        assert_eq!(s.local_library().unwrap().len(), 2);
    }

    #[test]
    fn replay_everyday_cues_and_decoys() {
        let now = Utc::now();
        let cases = [
            (
                "Maya birthday",
                "Maya prefers dark chocolate and almond cake for birthdays.",
                "Birthday shopping for Maya",
                "Bakery menu and gift ideas",
                true,
            ),
            (
                "Dentist appointment",
                "Next step: bring your blue insurance card to the dental clinic.",
                "Dental clinic check-in",
                "Please have an insurance card ready",
                true,
            ),
            (
                "Cedar release",
                "We decided to use the canary rollout before enabling production.",
                "Canary rollout",
                "Preparing production launch checklist",
                true,
            ),
            (
                "Bike repair",
                "Pick up the replacement chain from Harbor Cycles on Friday.",
                "Harbor Cycles",
                "Replacement chain options",
                true,
            ),
            (
                "Airport parking",
                "Reservation for a covered spot by the north terminal.",
                "Gmail inbox",
                "Compose Inbox Starred Drafts Sent",
                false,
            ),
            (
                "Maya birthday",
                "Maya prefers dark chocolate and almond cake for birthdays.",
                "Compose — Gmail",
                "Please review the quarterly budget.",
                false,
            ),
            (
                "Project Atlas",
                "Atlas is a tool for hospital care coordination.",
                "Music player",
                "A new album called Atlas",
                false,
            ),
            (
                "Project Atlas",
                "Atlas is a tool for hospital care coordination.",
                "Compose — Gmail",
                "New message. Family picnic on Sunday. Send",
                false,
            ),
            (
                "Project Atlas",
                "Atlas is a tool for hospital care coordination.",
                "Compose — Gmail",
                "New message. Cold email to a potential collaborator.",
                true,
            ),
        ];
        for (name, detail, title, screen, expected) in cases {
            let dir = tempdir().unwrap();
            let s = Store::open(&dir.path().join("fixture.db")).unwrap();
            enable(&s);
            s.insert_episode(&episode("seed", name, detail, now - Duration::days(1)))
                .unwrap();
            let result = s
                .recall(&episode("current", title, screen, now), now)
                .unwrap();
            assert_eq!(result.is_some(), expected, "{name} -> {title}, {screen}");
            if let Some(hit) = result {
                assert_eq!(hit.memory.sources[0].episode_id, "seed");
            }
        }
    }

    #[test]
    fn newest_decision_supersedes_previous_plan_and_old_sources_expire() {
        let dir = tempdir().unwrap();
        let now = Utc::now();
        let s = Store::open(&dir.path().join("test.db")).unwrap();
        enable(&s);
        let title = "Piano recital";
        for (id, line, days) in [
            ("original", "The reservation is for the blue hall.", 4),
            ("change", "The venue changed to the garden stage.", 1),
            (
                "expired",
                "We chose an outdoor terrace for the reception.",
                95,
            ),
        ] {
            s.insert_episode(&episode(id, title, line, now - Duration::days(days)))
                .unwrap();
        }
        let hit = s
            .recall(
                &episode(
                    "calendar",
                    "Piano recital directions",
                    "Find the revised venue",
                    now,
                ),
                now,
            )
            .unwrap()
            .unwrap();
        assert_eq!(hit.memory.observations, 2);
        assert_eq!(hit.memory.sources[0].episode_id, "change");
        assert!(!hit.memory.sources[0].detail.contains("blue hall"));
        assert_eq!(hit.memory.sources[1].episode_id, "original");
        s.delete_episodes(&["original".into(), "change".into()])
            .unwrap();
        assert!(s.local_library().unwrap().is_empty());
        let count: i64 = s
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT count(*) FROM local_evidence", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn remains_quiet_on_weak_ambiguous_denied_sensitive_or_paused_input() {
        let dir = tempdir().unwrap();
        let now = Utc::now();
        let s = Store::open(&dir.path().join("test.db")).unwrap();
        s.insert_episode(&atlas(now)).unwrap();
        assert!(s.recall(&draft(now), now).unwrap().is_none());
        enable(&s);
        s.set_kv("paused", "1").unwrap();
        assert!(s.recall(&draft(now), now).unwrap().is_none());
        enable(&s);
        s.add_denylist("notes.example/readme").unwrap();
        assert!(s.recall(&draft(now), now).unwrap().is_none());
        s.remove_denylist("notes.example/readme").unwrap();
        let secret = episode(
            "secret",
            "Project Cedar",
            "Cedar helps clinics automate patient intake. Password: secret",
            now - Duration::hours(1),
        );
        s.insert_episode(&secret).unwrap();
        assert_eq!(s.local_library().unwrap().len(), 1);
        for (title, body) in [
            ("Spotify", "Jazz playlist"),
            ("Compose — Gmail", "Cold email, OTP 123456"),
            ("Inbox", "No new alerts"),
        ] {
            assert!(s
                .recall(&episode("current", title, body, now), now)
                .unwrap()
                .is_none());
        }
        let other = episode(
            "other",
            "Project Cedar",
            "Cedar helps clinics automate patient intake.",
            now - Duration::hours(1),
        );
        s.insert_episode(&other).unwrap();
        assert!(s.recall(&draft(now), now).unwrap().is_none());
    }

    #[test]
    fn reindexes_legacy_episodes_and_summary_without_resurrecting_forgotten_memory() {
        let dir = tempdir().unwrap();
        let now = Utc::now();
        let s = Store::open(&dir.path().join("test.db")).unwrap();
        enable(&s);
        s.insert_episode(&atlas(now)).unwrap();
        s.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM local_evidence", [])
            .unwrap();
        assert_eq!(s.index_history(10).unwrap(), 1);
        assert_eq!(s.index_history(10).unwrap(), 0);
        let summary = EpisodeSummary {
            summary: "Atlas patient intake".into(),
            entities: vec!["invented".into()],
            time_commitments: vec![],
            durable_candidates: vec![],
            search_description: None,
            inferred_intent: None,
            facts: vec![],
            tasks: vec![],
        };
        s.update_summary("readme", &summary).unwrap();
        assert_eq!(s.index_history(10).unwrap(), 1);
        let (mem, keywords) = s.topics(now).unwrap().pop().unwrap();
        assert!(keywords.contains(&"intake".into()));
        assert!(!keywords.contains(&"invented".into()));
        s.forget_topic(&mem.id).unwrap();
        s.update_summary("readme", &summary).unwrap();
        assert_eq!(s.index_history(10).unwrap(), 0);
        assert!(s.local_library().unwrap().is_empty());
        assert_eq!(s.episode_count(), 1);
    }

    #[test]
    fn resume_unfinished_work_next_day_but_skip_completed_tasks() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("test.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&episode(
            "work",
            "Project Echo - Notes",
            "Next step: run the migration on staging before deploying.",
            now - Duration::days(1),
        ))
        .unwrap();
        let done = episode(
            "resolved",
            "Echo - Deployments",
            "Migration completed and deployed",
            now,
        );
        assert!(s.recall(&done, now).unwrap().is_none());
        let activity = episode("code", "Echo - Visual Studio Code", "src/main.rs", now);
        let hit = s.recall(&activity, now).unwrap().unwrap();
        assert!(hit.reason.contains("left off"));
        assert!(hit.memory.sources[0].detail.contains("staging"));
        s.insert_episode(&done).unwrap();
        assert!(s
            .recall(&activity, now + Duration::days(1))
            .unwrap()
            .is_none());
        assert!(s.local_library().unwrap()[0].sources[0]
            .detail
            .contains("completed"));
    }

    #[test]
    fn dismissal_and_cooldowns_survive_restart() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("test.db");
        let now = Utc::now();
        {
            let s = Store::open(&path).unwrap();
            enable(&s);
            s.insert_episode(&atlas(now)).unwrap();
            let pick = s.recall(&draft(now), now).unwrap().unwrap();
            assert!(s
                .recall(&draft(now), now + Duration::minutes(10))
                .unwrap()
                .is_none());
            s.snooze_topic(&pick.memory.id, now, Duration::days(1))
                .unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert!(s
            .recall(&draft(now), now + Duration::hours(6))
            .unwrap()
            .is_none());
        assert!(s
            .recall(&draft(now), now + Duration::hours(25))
            .unwrap()
            .is_some());
    }
}
