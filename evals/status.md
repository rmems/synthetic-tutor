# Evaluation and publication status

## Named baseline

| Objective | Baseline model | Exact revision | Status |
| --- | --- | --- | --- |
| SFT | `google/gemma-4-E2B` (base) | Not recorded yet | Pending — no measured baseline run is recorded in this repo |
| CPT | `google/gemma-4-E2B` (base) | Not recorded yet | Pending — verified CPT held-out inputs not frozen yet |

The baseline name comes from Github issue #21 and supersedes the November model-selection comments. Evaluation code never selects a model; the name is frozen in `evals/definitions/`. Exact revision must be recorded in a measured `EvalReport` before a release can validate as ready.

## Pending release evidence

| Evidence | Current state |
| --- | --- |
| SFT held-out definition | Frozen in `evals/definitions/sft-v1.json` against `evals/heldout/derivative-readiness-v1.jsonl` (SHA-256 `9bef866c1128c80c34b4505ad4e88269ee82454e432bde1686261144ed245766`) |
| SFT measured baseline | Pending; requires running the unchanged `google/gemma-4-E2B` checkpoint outside this offline workspace |
| #20 human QA sample (30 full verdicts) | Pending; queue workflow and scoring rubric are in place |
| #20 pilot export | Pending; requires measured decontamination and QA completion under #20 |
| CPT held-out definition | Definition frozen but inputs `pending_inputs`; missing CPT data does not invalidate SFT |
| Hugging Face upload | Blocked until a release validates ready and publishing-account access is verified; `publish` records concrete blockers |
| Notion HF Registry entry | Pending until an artifact is published |
| GitHub Release (tag, run manifests, card, checksums) | Pending until a release is published |
