# Recommendation engine: research and what was applied

Scope: how Second Memory chooses **what** to recommend, on top of the local memory
graph (docs/memory-graph-decision.md). The design stays local, lightweight and needs
no model. Code: src-tauri/src/local_rank.rs (combined ranking), memory_graph.rs
(graph), memory.rs (word matching, kept as a candidate source).

## Sources and the ideas taken from them

| Source | Idea | Where it landed, or why skipped |
|---|---|---|
| Park et al., Generative Agents, arXiv:2304.03442 | Score memories by recency (exponential decay), importance and relevance, then take the top ones. | combined_score: relevance from word match and graph activation (weight 0.58), recency 1/(1+days/10) (0.12), importance from unfinished work (0.18) and how often it was seen (0.06). |
| Gutiérrez et al., HippoRAG, arXiv:2405.14831 | Associative retrieval by spreading activation over a knowledge graph; hub nodes carry less signal. | memory_graph::spread: seeds from app, site/repo, terms and topic, at most two hops, hub degree dampens (sqrt(degree)). Succession now also walks backwards, so opening a follow-up note recalls the earlier project. |
| Rasmussen et al., Zep, arXiv:2501.13956 | Temporal graph: newer facts invalidate older ones; keep validity over time. | superseded() in local_rank.rs: a task is dropped when its latest record, or a newer record about the same name filed under a slightly different topic, says completed/deployed/resolved. Retention windows already bound age. |
| Xu et al., A-MEM, arXiv:2502.12110 | Link related notes and let new notes update older ones (memory evolution), built with LLM calls. | Links come from shared terms, places and succession without a model. Evolution is approximated by newest-first sources per topic and the supersede rule. LLM link generation skipped: no required model. |
| Zhong et al., MemoryBank, arXiv:2305.10250 | Ebbinghaus forgetting curve; reinforced memories decay more slowly. | Feedback and recency decay over 14 and 10 days. Copied or "useful" cards count as reinforcement (+0.06 each, capped). A literal forgetting curve was skipped; retention already deletes old episodes. |
| Mem0, arXiv:2504.19413 | Consolidation operations ADD / UPDATE / DELETE / NOOP decided by a model. | Not used as-is (model required). The local equivalent is topic grouping with newest source first plus superseded(). |
| Packer et al., MemGPT, arXiv:2310.08560 | Tiered memory with explicit retrieval calls. | Skipped: designed for LLM context management, not a tray app. |
| Zeng et al., MemoProAgent, arXiv:2610.22671 | Proactive help needs the right memory and the right moment; graph store plus gating. | Graph proposes, recommend_local gates: floor for graph-only candidates, margin between the top two, cooldowns, hourly budget of 6 graph cards. |
| Cao et al., Mining Sparse Intent Prototypes, arXiv:2612.21785 | Mistimed desktop interventions are disruptive. | Existing 5 min global and 4 h per-memory cooldowns kept. |
| Zhang et al., Ask Less, Ask Better, arXiv:2610.24411 | Interruption budgets keep most of the benefit with fewer interruptions. | Hourly budget for graph cards; silence when the top two are within 0.06. |
| Implicit-feedback ranking practice (clicks, dismissals, skips as graded signals) | Treat copy/useful as positive, dismiss and ignore as negative, with different strengths and decay. | Feedback table rows local:<topic>: copied/useful +, dismissed -, ignored - (half weight), wrong/stale --. Repeated dismissals (>= 2.4 weighted) silence a memory. Recorded from popup Copy, popup close, popup timeout, panel Dismiss, Useful / Less like this. |

## Scoring

score = 0.58*relevance + 0.12*recency + 0.06*frequency + 0.18*unfinished + 0.10*returning + 0.03*kind_preference + 0.08*same_site + feedback_adjustment

- Word-match candidates already passed their own relevance rules, so the minimum score
  only applies to memories proposed by the graph alone.
- If the top two are within 0.06, nothing is shown.
- Compose windows use word matching only.

## Evaluation

local_rank::eval::evaluation_before_and_after runs 18 scenarios on fresh databases.
"Before" is the previous engine: word matching, then graph fallback, without the combined
ranking. "After" is recommend_local. Both are run without committing cooldowns.

Result: before 12/18, after 18/18.

| Scenario | Expected | Before | After |
|---|---|---|---|
| cold email draft recalls the matching project | Atlas | ok | ok |
| birthday preference for Maya | Maya | ok | ok |
| dentist plan resurfaces at check-in | Dentist | ok | ok |
| decoy: unrelated compose window | quiet | ok | ok |
| decoy: album named Atlas | quiet | ok | ok |
| decoy: family picnic draft | quiet | ok | ok |
| intro draft may mention a recent project | Atlas | ok | ok |
| graph: same wiki, no shared words | Atlas | ok | ok |
| graph decoy: same app, unrelated site | quiet | ok | ok |
| returning to an unfinished repo in the editor | Beacon | ok | ok |
| memory marked not useful twice | quiet | showed it | ok |
| same site unfinished project beats a loose word overlap | Atlas | showed Cedar | ok |
| dismissing one of two tied memories lets the other show | Party plan | quiet | ok |
| two equally tied memories stay quiet | quiet | ok | ok |
| succession: opening the follow-up note recalls the linked project, no shared words | Atlas | showed the note itself | ok |
| superseded: a task finished later is not offered as unfinished | quiet | showed it | ok |
| repeated dismissals: dismissed three times | quiet | showed it | ok |
| paused capture | quiet | ok | ok |

Limits: the scenarios are hand written and small, and several were written while building
the ranker, so 18/18 overstates real-world quality. Nothing was measured on real usage on
Windows. The extracted names can be odd (for example "Beacon. Next" or "Echo. Next"),
which is an existing extraction issue and was not changed here.
