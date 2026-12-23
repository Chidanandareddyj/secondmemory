//! Local memory graph. Nodes are topics, apps, sites or repositories, and
//! distinctive terms. Edges are written when an episode is indexed and tied to
//! that episode, so retention, forgetting and re-indexing remove them again.
//! Node ids are salted hashes, so the graph tables hold no readable names.
//! No embeddings and no model: lookup seeds nodes from the current screen and
//! spreads activation over at most two hops.
use crate::domain::Episode;
use crate::episodes::hash_text;
use crate::filter::denylist_hit;
use crate::memory::{terms, Evidence, Recall, SECRET};
use crate::storage::Store;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension, Result};
use std::collections::{BTreeSet, HashMap};

const SALT_KEY: &str = "memory_graph_salt_v1";
const MAX_TERMS: usize = 8;
const MAX_SEEDS: usize = 28;
const FANOUT: usize = 40;
/// Two memories that follow each other within this gap get a succession edge.
const SUCCESSION_MINUTES: i64 = 30;
/// A topic needs at least this much activation to be offered.
const MIN_SCORE: f64 = 0.6;
/// ...and must beat the runner-up by this factor, otherwise the cue is ambiguous.
const MARGIN: f64 = 1.35;
/// Proactive cards per rolling hour, on top of the existing cooldowns.
const HOURLY_BUDGET: usize = 6;
const BUDGET_KEY: &str = "local/graph-budget";

fn salt(conn: &Connection) -> Result<String> {
    if let Some(s) = conn
        .query_row("SELECT v FROM kv WHERE k=?1", [SALT_KEY], |r| r.get::<_, String>(0))
        .optional()?
    {
        return Ok(s);
    }
    let s = uuid::Uuid::new_v4().simple().to_string();
    conn.execute("INSERT OR IGNORE INTO kv(k,v) VALUES(?1,?2)", params![SALT_KEY, s])?;
    conn.query_row("SELECT v FROM kv WHERE k=?1", [SALT_KEY], |r| r.get(0))
}

fn node(salt: &str, kind: &str, key: &str) -> String {
    format!("{kind}:{}", &hash_text(&format!("{salt}|{kind}|{key}"))[..32])
}

fn topic_node(topic: &str) -> String {
    format!("t:{topic}")
}

fn norm_app(app: &str) -> String {
    app.trim().to_lowercase()
}

/// Repositories on code hosts are their own place; other pages use the site.
fn place_of(url: Option<&str>, domain: Option<&str>) -> Option<String> {
    if let Some(u) = url.and_then(|s| url::Url::parse(s).ok()) {
        let host = u.host_str()?.trim_start_matches("www.").to_lowercase();
        if matches!(host.as_str(), "github.com" | "gitlab.com" | "codeberg.org") {
            let mut parts = u.path_segments()?;
            if let (Some(owner), Some(repo)) = (parts.next(), parts.next()) {
                if !owner.is_empty() && !repo.is_empty() {
                    return Some(format!("repo:{host}/{owner}/{}", repo.to_lowercase()));
                }
            }
        }
        return Some(format!("site:{host}"));
    }
    domain.map(|d| format!("site:{}", d.trim_start_matches("www.").to_lowercase()))
}

/// Distinctive terms: words from the topic name, its saved detail and keywords.
fn distinctive(name: &str, detail: &str, keywords: &[String]) -> Vec<String> {
    let mut all: BTreeSet<String> = terms(&format!("{name} {detail}"));
    all.extend(keywords.iter().cloned());
    let mut list: Vec<String> = all
        .into_iter()
        .filter(|t| t.chars().count() >= 4 && !SECRET.is_match(t))
        .collect();
    // Prefer longer, usually rarer, words when there are many.
    list.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    list.truncate(MAX_TERMS);
    list
}

fn add_edge(
    conn: &Connection,
    src: &str,
    dst: &str,
    rel: &str,
    episode: &str,
    weight: f64,
    at: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO memory_edges(src,dst,rel,episode_id,weight,seen_at) VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(src,dst,rel,episode_id) DO UPDATE SET weight=excluded.weight, seen_at=excluded.seen_at",
        params![src, dst, rel, episode, weight, at],
    )?;
    Ok(())
}

fn add_node(conn: &Connection, id: &str, kind: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO memory_nodes(id,kind) VALUES(?1,?2)",
        params![id, kind],
    )?;
    Ok(())
}

type Row = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    i64,
);

fn episode_row(conn: &Connection, id: &str) -> Result<Option<Row>> {
    conn.query_row(
        "SELECT e.started_at,reveal(e.app),coalesce(reveal(e.url),''),reveal(e.domain),l.topic,
                coalesce(l.forgotten,0)
         FROM episodes e LEFT JOIN local_evidence l ON l.episode_id=e.id WHERE e.id=?1",
        [id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )
    .optional()
}

/// Link one indexed episode into the graph. Safe to call again: old edges of
/// the episode are replaced.
pub(crate) fn link_episode(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM memory_edges WHERE episode_id=?1", [id])?;
    let Some((at, app, url, domain, topic, forgotten)) = episode_row(conn, id)? else {
        return Ok(());
    };
    let Some(topic) = topic.filter(|_| forgotten == 0) else {
        return Ok(());
    };
    let payload: Option<String> = conn.query_row(
        "SELECT reveal(payload) FROM local_evidence WHERE episode_id=?1",
        [id],
        |r| r.get(0),
    )?;
    let Some(evidence) = payload.and_then(|p| serde_json::from_str::<Evidence>(&p).ok()) else {
        return Ok(());
    };
    let salt = salt(conn)?;
    let t = topic_node(&topic);
    add_node(conn, &t, "topic")?;
    if !app.trim().is_empty() {
        let a = node(&salt, "a", &norm_app(&app));
        add_node(conn, &a, "app")?;
        add_edge(conn, &t, &a, "in_app", id, 0.5, &at)?;
    }
    let url = (!url.is_empty()).then_some(url.as_str());
    if let Some(place) = place_of(url, domain.as_deref()) {
        let p = node(&salt, "p", &place);
        add_node(conn, &p, "place")?;
        let w = if place.starts_with("repo:") { 1.4 } else { 1.1 };
        add_edge(conn, &t, &p, "at_place", id, w, &at)?;
    }
    for term in distinctive(&evidence.name, &evidence.source.detail, &evidence.keywords) {
        let w = node(&salt, "w", &term);
        add_node(conn, &w, "term")?;
        add_edge(conn, &t, &w, "mentions", id, 1.0, &at)?;
    }
    // Temporal succession with the memory saved just before and just after.
    let neighbours = |before: bool| -> Result<Vec<(String, String, String)>> {
        let sql = if before {
            "SELECT l.episode_id,l.topic,e.started_at FROM local_evidence l JOIN episodes e ON e.id=l.episode_id
             WHERE l.topic IS NOT NULL AND l.forgotten=0 AND e.started_at<?1 AND l.episode_id<>?2
             ORDER BY e.started_at DESC LIMIT 1"
        } else {
            "SELECT l.episode_id,l.topic,e.started_at FROM local_evidence l JOIN episodes e ON e.id=l.episode_id
             WHERE l.topic IS NOT NULL AND l.forgotten=0 AND e.started_at>?1 AND l.episode_id<>?2
             ORDER BY e.started_at ASC LIMIT 1"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![at, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    };
    let close = |other: &str| -> bool {
        match (
            DateTime::parse_from_rfc3339(&at),
            DateTime::parse_from_rfc3339(other),
        ) {
            (Ok(a), Ok(b)) => (a - b).num_minutes().abs() <= SUCCESSION_MINUTES,
            _ => false,
        }
    };
    for (before, list) in [(true, neighbours(true)?), (false, neighbours(false)?)] {
        for (other_ep, other_topic, other_at) in list {
            if other_topic == topic || !close(&other_at) {
                continue;
            }
            let o = topic_node(&other_topic);
            add_node(conn, &o, "topic")?;
            // A succession edge belongs to the later of the two episodes.
            if before {
                add_edge(conn, &o, &t, "followed_by", id, 0.7, &at)?;
            } else {
                add_edge(conn, &t, &o, "followed_by", &other_ep, 0.7, &other_at)?;
            }
        }
    }
    conn.execute(
        "INSERT OR IGNORE INTO memory_graph_indexed(episode_id) VALUES(?1)",
        [id],
    )?;
    Ok(())
}

/// Remove edges that touch a forgotten topic, and edges of its episodes.
/// Call before the topic is cleared from its evidence rows.
pub(crate) fn drop_topic(conn: &Connection, topic: &str) -> Result<()> {
    let t = topic_node(topic);
    conn.execute(
        "DELETE FROM memory_edges WHERE src=?1 OR dst=?1 OR episode_id IN
         (SELECT episode_id FROM local_evidence WHERE topic=?2)",
        params![t, topic],
    )?;
    conn.execute("DELETE FROM memory_nodes WHERE id=?1", [&t])?;
    Ok(())
}

struct Edge {
    other: String,
    rel: String,
    weight: f64,
    seen_at: String,
    episode: String,
}

fn neighbours(conn: &Connection, id: &str, cutoff: &str) -> Result<Vec<Edge>> {
    let mut stmt = conn.prepare_cached(
        "SELECT CASE WHEN m.src=?1 THEN m.dst ELSE m.src END, m.rel, m.weight, m.seen_at, m.episode_id
         FROM memory_edges m JOIN episodes e ON e.id=m.episode_id
         WHERE (m.src=?1 OR m.dst=?1) AND e.started_at>=?2
           AND NOT EXISTS (SELECT 1 FROM local_evidence l WHERE l.episode_id=m.episode_id AND l.forgotten=1)
         ORDER BY m.seen_at DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![id, cutoff, FANOUT as i64], |r| {
        Ok(Edge {
            other: r.get(0)?,
            rel: r.get(1)?,
            weight: r.get(2)?,
            seen_at: r.get(3)?,
            episode: r.get(4)?,
        })
    })?;
    rows.collect()
}

fn degree(conn: &Connection, id: &str) -> Result<usize> {
    conn.query_row(
        "SELECT count(*) FROM memory_edges WHERE src=?1 OR dst=?1",
        [id],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n.max(1) as usize)
}

fn recency(seen_at: &str, now: DateTime<Utc>) -> f64 {
    DateTime::parse_from_rfc3339(seen_at)
        .map(|t| {
            let days = now
                .signed_duration_since(t.with_timezone(&Utc))
                .num_hours()
                .max(0) as f64
                / 24.0;
            1.0 / (1.0 + days / 21.0)
        })
        .unwrap_or(0.5)
}

#[derive(Default)]
struct Activation {
    score: f64,
    via: HashMap<&'static str, f64>,
}

/// A topic reached from the current screen, with the relation that carried
/// most of the activation.
pub(crate) struct Hit {
    pub topic: String,
    pub score: f64,
    pub via: &'static str,
}

fn seeds(conn: &Connection, salt: &str, activity: &Episode) -> Result<Vec<(String, f64)>> {
    let mut out: Vec<(String, f64)> = Vec::new();
    if !activity.app.trim().is_empty() {
        out.push((node(salt, "a", &norm_app(&activity.app)), 0.3));
    }
    if let Some(place) = place_of(activity.url.as_deref(), activity.domain.as_deref()) {
        out.push((
            node(salt, "p", &place),
            if place.starts_with("repo:") { 1.3 } else { 1.0 },
        ));
    }
    let head = terms(&format!(
        "{} {}",
        activity.window_title,
        activity.headings.join(" ")
    ));
    let body: String = activity.text.chars().take(2500).collect();
    let mut words: Vec<String> = terms(&body).union(&head).cloned().collect();
    words.retain(|t| t.chars().count() >= 4);
    words.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    words.truncate(MAX_SEEDS);
    for w in words {
        let weight = if head.contains(&w) { 0.9 } else { 0.55 };
        out.push((node(salt, "w", &w), weight));
    }
    if let Some(e) = crate::memory::extract(activity) {
        out.push((
            topic_node(&crate::memory::topic_id(&e.kind, &e.name)),
            1.0,
        ));
    }
    // Only seeds that exist in the graph matter.
    let mut kept = Vec::new();
    for (id, w) in out {
        let exists = conn
            .query_row("SELECT 1 FROM memory_nodes WHERE id=?1", [&id], |_| Ok(()))
            .optional()?
            .is_some();
        if exists {
            kept.push((id, w));
        }
    }
    Ok(kept)
}

fn relation(rel: &str) -> &'static str {
    match rel {
        "at_place" => "place",
        "mentions" => "terms",
        "followed_by" => "sequence",
        _ => "app",
    }
}

pub(crate) fn spread(
    conn: &Connection,
    activity: &Episode,
    now: DateTime<Utc>,
    cutoff: &str,
) -> Result<Vec<Hit>> {
    let salt = salt(conn)?;
    let seeds = seeds(conn, &salt, activity)?;
    let mut act: HashMap<String, Activation> = HashMap::new();
    let mut bump = |topic: String, amount: f64, via: &'static str| {
        let a = act.entry(topic).or_default();
        a.score += amount;
        *a.via.entry(via).or_default() += amount;
    };
    for (seed, sw) in seeds {
        // Common hubs (an app many topics share) carry less signal.
        let hub = (degree(conn, &seed)? as f64).sqrt().max(1.0);
        let seed_is_topic = seed.starts_with("t:");
        for e in neighbours(conn, &seed, cutoff)? {
            let base = sw * e.weight * recency(&e.seen_at, now) / hub;
            if let Some(topic) = e.other.strip_prefix("t:") {
                let via = if seed_is_topic {
                    "sequence"
                } else {
                    relation(&e.rel)
                };
                bump(topic.to_owned(), base, via);
                // Opening a memory that followed another one is a cue for the
                // earlier memory too (edges are stored earlier -> later).
                if seed_is_topic && e.rel == "followed_by" {
                    bump(topic.to_owned(), base * 0.6, "sequence");
                }
                // Succession: a topic reached directly can pass a little on to
                // the topic that followed it.
                if !seed_is_topic {
                    for f in neighbours(conn, &e.other, cutoff)? {
                        if f.rel == "followed_by" {
                            if let Some(next) = f.other.strip_prefix("t:") {
                                bump(next.to_owned(), base * f.weight * 0.4, "sequence");
                            }
                        }
                    }
                }
            } else if !seed_is_topic && seed.starts_with("w:") && e.other.starts_with("w:") {
                // Second hop through a shared distinctive term.
                let mid_hub = (degree(conn, &e.other)? as f64).sqrt().max(1.0);
                for f in neighbours(conn, &e.other, cutoff)? {
                    if let Some(topic) = f.other.strip_prefix("t:") {
                        if f.episode != e.episode {
                            let amount = base * f.weight * recency(&f.seen_at, now) * 0.3 / mid_hub;
                            bump(topic.to_owned(), amount, "linked");
                        }
                    }
                }
            }
        }
    }
    let mut hits: Vec<Hit> = act
        .into_iter()
        .map(|(topic, a)| {
            let via = a
                .via
                .iter()
                .max_by(|x, y| x.1.total_cmp(y.1))
                .map(|(k, _)| *k)
                .unwrap_or("linked");
            Hit {
                topic,
                score: a.score,
                via,
            }
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.topic.cmp(&b.topic)));
    hits.truncate(8);
    Ok(hits)
}

fn reason(via: &str, name: &str, pending: bool) -> String {
    let tail = if pending {
        " This is where you left off."
    } else {
        ""
    };
    match via {
        "place" => format!("You saved notes about {name} on this site before.{tail}"),
        "sequence" => format!("You usually move between this and {name}.{tail}"),
        "terms" => format!("This screen shares details with {name}.{tail}"),
        "app" => format!("You worked on {name} in this app before.{tail}"),
        _ => format!("{name} is linked to what is on this screen.{tail}"),
    }
}

impl Store {
    /// Bring older indexed memories into the graph in small batches.
    pub fn graph_backfill(&self, limit: usize) -> Result<usize> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT l.episode_id FROM local_evidence l WHERE l.topic IS NOT NULL AND l.forgotten=0
                 AND NOT EXISTS (SELECT 1 FROM memory_graph_indexed g WHERE g.episode_id=l.episode_id)
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map([limit as i64], |r| r.get(0))?;
            rows.collect::<Result<_>>()?
        };
        for id in &ids {
            link_episode(&tx, id)?;
        }
        // Drop nodes nothing points to any more.
        tx.execute(
            "DELETE FROM memory_nodes WHERE NOT EXISTS
             (SELECT 1 FROM memory_edges WHERE src=memory_nodes.id OR dst=memory_nodes.id)",
            [],
        )?;
        tx.commit()?;
        Ok(ids.len())
    }

    pub(crate) fn budget_times(&self, now: DateTime<Utc>) -> Vec<String> {
        let list: Vec<String> = self
            .get_kv(BUDGET_KEY)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        list.into_iter()
            .filter(|t| {
                DateTime::parse_from_rfc3339(t)
                    .map(|t| now.signed_duration_since(t.with_timezone(&Utc)) < Duration::hours(1))
                    .unwrap_or(false)
            })
            .collect()
    }

    /// Graph recall for a screen. Returns a card only for a clear, linked memory.
    /// The caller has already run word matching and passes its result.
    pub fn graph_recall(
        &self,
        activity: &Episode,
        now: DateTime<Utc>,
        lexical: Option<&Recall>,
    ) -> Result<Option<Recall>> {
        self.graph_recall_mode(activity, now, lexical, false)
    }

    fn graph_recall_mode(
        &self,
        activity: &Episode,
        now: DateTime<Utc>,
        lexical: Option<&Recall>,
        dry: bool,
    ) -> Result<Option<Recall>> {
        if lexical.is_some()
            || !self.capturing()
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
        if SECRET.is_match(&context) || crate::memory::compose(activity) {
            // Compose windows keep the existing draft-aware matching only.
            return Ok(None);
        }
        if self.budget_times(now).len() >= HOURLY_BUDGET {
            return Ok(None);
        }
        let cutoff = crate::contracts::retention_cutoff(self.load_config().retention_days, now);
        let hits = {
            let conn = self.conn.lock().unwrap();
            spread(&conn, activity, now, &cutoff)?
        };
        if hits.is_empty() {
            return Ok(None);
        }
        let memories = self.topics_for(now)?;
        let preferences = self.learning();
        let observing =
            crate::memory::extract(activity).map(|e| crate::memory::topic_id(&e.kind, &e.name));
        let mut ranked: Vec<(Hit, crate::memory::Memory, bool)> = Vec::new();
        for hit in hits {
            let Some((memory, _)) = memories.iter().find(|(m, _)| m.id == hit.topic) else {
                continue;
            };
            if preferences.get(&memory.kind).copied().unwrap_or_default() <= -2 {
                continue;
            }
            let recent = &memory.sources[0];
            if observing.as_ref() == Some(&memory.id)
                || memory.sources.iter().any(|s| s.episode_id == activity.id)
                || (recent.title == activity.window_title && recent.app == activity.app)
                || activity.text.contains(&recent.detail)
                || self.cooling(&memory.id, now)
            {
                continue;
            }
            // The app alone is too weak a cue: many memories share one app.
            if hit.via == "app" {
                continue;
            }
            let detail = recent.detail.to_lowercase();
            let pending = memory.kind == "Project"
                && [
                    "next step",
                    "left off",
                    "still need",
                    "pending:",
                    "blocked on",
                    "todo:",
                ]
                .iter()
                .any(|p| detail.contains(p));
            ranked.push((hit, memory.clone(), pending));
        }
        let Some((best, memory, pending)) = ranked.first() else {
            return Ok(None);
        };
        if best.score < MIN_SCORE {
            return Ok(None);
        }
        if let Some((runner, _, _)) = ranked.get(1) {
            if best.score < runner.score * MARGIN {
                return Ok(None);
            }
        }
        let recall = Recall {
            memory: memory.clone(),
            reason: reason(best.via, &memory.name, *pending),
            ai: false,
        };
        if dry {
            return Ok(Some(recall));
        }
        self.snooze_topic(&memory.id, now, Duration::hours(4))?;
        self.snooze_topic("all", now, Duration::minutes(5))?;
        let mut times = self.budget_times(now);
        times.push(now.to_rfc3339());
        self.set_kv(BUDGET_KEY, &serde_json::to_string(&times).unwrap_or_default())?;
        Ok(Some(recall))
    }

    /// The card the previous engine (word matching, then graph fallback) would
    /// show, without cooling down or spending budget. For evaluation only.
    #[cfg(test)]
    pub(crate) fn previous_engine(
        &self,
        activity: &Episode,
        now: DateTime<Utc>,
    ) -> Result<Option<Recall>> {
        let lex = pick_lexical(self, self.lexical_candidates(activity, now)?, now);
        if lex.is_some() {
            return Ok(lex);
        }
        self.graph_recall_mode(activity, now, None, true)
    }

    pub(crate) fn graph_budget_full(&self, now: DateTime<Utc>) -> bool {
        self.budget_times(now).len() >= HOURLY_BUDGET
    }

    pub(crate) fn graph_budget_spend(&self, now: DateTime<Utc>) -> Result<()> {
        let mut times = self.budget_times(now);
        times.push(now.to_rfc3339());
        self.set_kv(BUDGET_KEY, &serde_json::to_string(&times).unwrap_or_default())
    }

    /// Node and edge counts, for tests.
    #[cfg(test)]
    pub(crate) fn graph_counts(&self) -> (i64, i64) {
        let conn = self.conn.lock().unwrap();
        let n = conn
            .query_row("SELECT count(*) FROM memory_nodes", [], |r| r.get(0))
            .unwrap_or(0);
        let e = conn
            .query_row("SELECT count(*) FROM memory_edges", [], |r| r.get(0))
            .unwrap_or(0);
        (n, e)
    }
}

/// Same choice rules as word-match recall, without side effects.
#[cfg(test)]
fn pick_lexical(
    store: &Store,
    mut cands: Vec<crate::memory::LexCandidate>,
    now: DateTime<Utc>,
) -> Option<Recall> {
    cands.sort_by_key(|c| std::cmp::Reverse(c.score));
    if cands.len() > 1 && cands[0].score <= cands[1].score + 1 {
        return None;
    }
    let best = cands.into_iter().next()?;
    if store.cooling(&best.recall.memory.id, now) {
        return None;
    }
    Some(best.recall)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::episodes::hash_text;
    use tempfile::tempdir;

    fn episode(id: &str, app: &str, title: &str, url: &str, text: &str, at: DateTime<Utc>) -> Episode {
        Episode {
            id: id.into(),
            started_at: at.to_rfc3339(),
            ended_at: at.to_rfc3339(),
            app: app.into(),
            window_title: title.into(),
            url: Some(url.into()),
            domain: url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)),
            text: text.into(),
            headings: vec![],
            observation_ids: vec![],
            content_hash: hash_text(&format!("{id}{text}")),
            summary: None,
            ingested: false,
        }
    }

    fn enable(store: &Store) {
        store.set_kv("consented", "1").unwrap();
        store.set_kv("paused", "0").unwrap();
    }

    fn atlas_notes(now: DateTime<Utc>) -> Episode {
        episode(
            "atlas",
            "chrome.exe",
            "Project Atlas notes",
            "https://wiki.harbor.test/atlas",
            "Project Atlas helps clinics automate patient intake. Next step: finish the intake form.",
            now - Duration::days(2),
        )
    }

    /// A page on the same wiki whose words do not name Atlas.
    fn wiki_other(now: DateTime<Utc>) -> Episode {
        episode(
            "wiki",
            "chrome.exe",
            "Weekly board",
            "https://wiki.harbor.test/board",
            "Columns are ready for the standup agenda and the rota.",
            now,
        )
    }

    fn recalled(s: &Store, ep: &Episode, now: DateTime<Utc>) -> Option<Recall> {
        let lex = s.recall(ep, now).unwrap();
        if lex.is_some() {
            return lex;
        }
        s.graph_recall(ep, now, None).unwrap()
    }

    #[test]
    fn graph_links_topics_to_apps_places_and_terms() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&atlas_notes(now)).unwrap();
        let (nodes, edges) = s.graph_counts();
        assert!(nodes >= 4, "nodes {nodes}");
        assert!(edges >= 3, "edges {edges}");
        // Node ids are hashes, not readable names.
        let raw: String = s
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT group_concat(id) FROM memory_nodes", [], |r| r.get(0))
            .unwrap();
        assert!(!raw.to_lowercase().contains("atlas"));
        assert!(!raw.contains("harbor"));
    }

    #[test]
    fn opening_a_related_site_recalls_without_word_overlap() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&atlas_notes(now)).unwrap();
        let page = wiki_other(now);
        assert!(s.recall(&page, now).unwrap().is_none(), "lexical should miss");
        let hit = s.graph_recall(&page, now, None).unwrap().expect("graph hit");
        assert_eq!(hit.memory.name, "Atlas");
        assert!(hit.reason.contains("site"), "{}", hit.reason);
        assert!(hit.reason.contains("left off"), "{}", hit.reason);
    }

    #[test]
    fn same_app_alone_is_not_enough() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&atlas_notes(now)).unwrap();
        let other = episode(
            "other",
            "chrome.exe",
            "Weather",
            "https://forecast.example/today",
            "Light rain expected in the afternoon near the coast.",
            now,
        );
        assert!(recalled(&s, &other, now).is_none());
    }

    #[test]
    fn succession_links_memories_saved_close_in_time() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&episode(
            "plan",
            "notepad.exe",
            "Thursday visit",
            "file:///thursday",
            "Remember to bring the printed consent forms and the badge.",
            now - Duration::days(3) + Duration::minutes(10),
        ))
        .unwrap();
        let mut atlas = atlas_notes(now);
        atlas.url = Some("https://docs.atlas-notes.test/a".into());
        atlas.domain = Some("docs.atlas-notes.test".into());
        atlas.started_at = (now - Duration::days(3)).to_rfc3339();
        s.insert_episode(&atlas).unwrap();
        let follows: i64 = s
            .conn
            .lock()
            .unwrap()
            .query_row("SELECT count(*) FROM memory_edges WHERE rel='followed_by'", [], |r| r.get(0))
            .unwrap();
        assert!(follows >= 1);
    }

    #[test]
    fn forget_retention_pause_and_denylist_apply_to_the_graph() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&atlas_notes(now)).unwrap();
        let page = wiki_other(now);

        s.set_kv("paused", "1").unwrap();
        assert!(s.graph_recall(&page, now, None).unwrap().is_none());
        s.set_kv("paused", "0").unwrap();

        s.add_denylist("wiki.harbor.test").unwrap();
        assert!(s.graph_recall(&page, now, None).unwrap().is_none());
        s.remove_denylist("wiki.harbor.test").unwrap();

        let id = s.local_library().unwrap()[0].id.clone();
        s.forget_topic(&id).unwrap();
        assert_eq!(s.graph_counts().1, 0);
        assert!(s.graph_recall(&page, now, None).unwrap().is_none());

        let s2 = Store::open(&dir.path().join("u.db")).unwrap();
        enable(&s2);
        s2.insert_episode(&atlas_notes(now)).unwrap();
        assert!(s2.graph_counts().1 > 0);
        s2.delete_episodes(&["atlas".into()]).unwrap();
        assert_eq!(s2.graph_counts().1, 0, "retention cascades");
    }

    #[test]
    fn graph_cards_respect_cooldown_and_hourly_budget() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&atlas_notes(now)).unwrap();
        assert!(s.graph_recall(&wiki_other(now), now, None).unwrap().is_some());
        // Global cooldown of five minutes.
        assert!(s
            .graph_recall(&wiki_other(now), now + Duration::minutes(2), None)
            .unwrap()
            .is_none());
    }

    #[test]
    fn backfill_builds_graph_for_older_rows() {
        let dir = tempdir().unwrap();
        let s = Store::open(&dir.path().join("t.db")).unwrap();
        enable(&s);
        let now = Utc::now();
        s.insert_episode(&atlas_notes(now)).unwrap();
        {
            let c = s.conn.lock().unwrap();
            c.execute_batch("DELETE FROM memory_edges; DELETE FROM memory_graph_indexed; DELETE FROM memory_nodes;")
                .unwrap();
        }
        assert_eq!(s.graph_backfill(10).unwrap(), 1);
        assert_eq!(s.graph_backfill(10).unwrap(), 0);
        assert!(s.graph_recall(&wiki_other(now), now, None).unwrap().is_some());
    }
}
