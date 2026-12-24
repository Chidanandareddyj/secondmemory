# Memory design decision: build the graph locally

Status: proposed for review (branch `harness-performance-proactive`).

## Question

Should Second Memory build its own memory graph on the device, or rely only on the
Supermemory graph in the cloud?

## What the code does today

- **Capture.** Every 1.2 s (before this branch) the app reads the foreground window.
  Native windows are read with UI Automation, and a screenshot plus Windows OCR is used
  only when UI Automation returns under 80 characters. Browsers are read only through the
  companion extension, so URL exclusions can be enforced. Observations of the same app,
  title and URL are grouped into an episode, which closes after 1.5 s without change.
- **Local memory (`memory.rs`).** When an episode is saved, `extract` assigns it to one
  topic: a project, decision, preference, plan or reference, found with English phrase
  rules and the window title, headings or repository URL. The topic id is a hash of
  `kind/name`. Rows go into `local_evidence(episode_id, topic, payload)`.
- **Local recall.** When a screen becomes stable, `recall` loads every topic (up to the 8
  newest rows each), decrypts them, and scores each topic against the current title,
  headings and text: the topic name appears, shared terms overlap (3 or more, or 2 with a
  title hit), the user returns to an unfinished project after 4 hours, or a cold-email
  draft matches a recent project. It stays quiet on weak or tied matches, applies
  cooldowns (5 min global, 4 h per topic), denylist, pause and secret filters.
- **Supermemory (`graph.rs`, `supermemory.rs`, `pipeline::recommend_for_latest`).**
  `graph.rs` is an upload outbox, not a graph. With a Supermemory key, episodes are
  uploaded, and on a stable screen the app searches Supermemory with the title and up to
  400 characters. Results can go to a configured LLM judge, or a high-scoring result is
  shown directly. Without a key this path does nothing.
- **Optional AI memory (`intelligence.rs`).** With an OpenRouter model enabled, the model
  can add a grounded fact to a local topic and pick one of up to 5 local candidates.

### Is there a local graph?

No. `local_evidence` stores one topic per episode. There is no edge table, and topics are
not linked to each other, to apps, to sites or to people. Two memories are related only
if they were given the same topic name, or if their words overlap with the current screen
at query time. So the user's doubt is correct: local recall is topic grouping plus
lexical matching. It works without a model because the matching rules are hand written,
but it cannot follow a link such as "this repo belongs to the Atlas project, and Atlas has
an open next step" unless the words appear on screen.

## Options

1. **Supermemory only.** Strong semantic and relational recall, but it needs a key, a
   network round trip on every stable screen, sends screen text off the device, and costs
   money. Without a key the app would lose its cloud suggestions and keep only the
   current lexical matcher.
2. **Local graph as the primary memory, Supermemory optional.** Build nodes and edges in
   the existing SQLite file. Supermemory stays as an optional extra signal when a key is
   saved.

## Decision

**Build the graph locally, and keep Supermemory optional.**

Reasons:

- **Always on, offline, no key.** A tray harness that should speak up whenever a related
  page, app or tool opens will check memory many times an hour. A local lookup is a few
  indexed SQLite reads with no network, no radio wakeups and no API cost. A cloud search
  on every context switch adds latency and battery use, and fails offline.
- **Proactive heads-up needs links, not only word overlap.** Graph retrieval that walks
  edges from the current context reaches memories that share no words with the screen.
  HippoRAG shows that a knowledge graph walked with Personalized PageRank improves
  associative, multi-hop retrieval and is cheaper than iterative retrieval. Zep/Graphiti
  shows that a temporal knowledge graph keeps facts, their sources and how they change
  over time. A-MEM links notes Zettelkasten-style and updates older notes when new ones
  arrive. All three build their graphs with LLM calls. On the device we can build a
  smaller graph without a model, from signals the app already extracts: topic names,
  repository URLs and domains, apps, distinctive terms, and episodes that follow each
  other in time.
- **Timing matters more than recall alone.** MemoProAgent finds that proactive help needs
  the right memory and the right moment, and that every baseline scored at most 15% when
  it had to find the evidence and choose the timing. Its harness surfaces memory from a
  graph-organized store and then gates it. SIMPL reports that a mistimed desktop
  intervention is itself disruptive. Interruption-budget work shows that fewer, better
  interruptions keep most of the benefit. So the graph decides *what* could be said, and
  cooldowns, stability and context-switch triggers decide *when*.
- **Privacy.** Captured content stays encrypted on the device like the rest of the data.
  The graph tables do not store readable names: `memory_nodes.id` and the `src`/`dst`
  of `memory_edges` are salted SHA-256 hashes (salt in `kv`), and `kind`/`rel` are
  fixed category words. `local_evidence.topic` is also a hash of kind and name, and
  its payload is sealed. Hashes are not encryption: someone with the database and the
  salt could test guesses for short names, the same as the existing content hashes.

Supermemory is not removed. When a key is saved it can still add semantic matches. Local
recall stays first and immediate.

## Planned local graph (next slice)

- `memory_nodes`: topics, apps, domains or repositories, and distinctive terms.
- `memory_edges`: topic–term, topic–app, topic–domain, topic–topic (seen together or in
  sequence within a short time), each with a weight and last-seen time, tied to source
  episodes so retention and forgetting remove them.
- Lookup on a stable screen or a context switch: seed nodes from the foreground app,
  title, URL and visible terms, spread activation one or two hops, then apply the
  existing gates (denylist, pause, secrets, cooldowns, ambiguity).
- No embeddings and no model required. Small tables, indexed, loaded only at lookup.

## Sources

- Supermemory, "How Supermemory works": https://supermemory.ai/docs/how-it-works
- Rasmussen et al., "Zep: A Temporal Knowledge Graph Architecture for Agent Memory", arXiv:2501.13956
- Xu et al., "A-MEM: Agentic Memory for LLM Agents", arXiv:2502.12110
- Gutiérrez et al., "HippoRAG: Neurobiologically Inspired Long-Term Memory for LLMs", arXiv:2405.14831
- Packer et al., "MemGPT: Towards LLMs as Operating Systems", arXiv:2310.08560
- Zeng et al., "MemoProAgent: Toward Memory-Driven Proactive Assistance", arXiv:2610.22671
- Cao et al., "Mining Sparse Intent Prototypes from Desktop Activity for Proactive Agent Intervention", arXiv:2612.21785
- Zhang et al., "Ask Less, Ask Better: Allocating User Attention in Proactive LLM Agents with Interruption Budgets", arXiv:2610.24411
