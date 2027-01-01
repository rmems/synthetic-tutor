# Verified CPT instructional documents

This document describes the reusable continued-pretraining (CPT) document
format and release pipeline built for
[RM-2687](https://linear.app/rpd-34/issue/RM-2687/generate-verified-mathematical-and-technical-instructional-documents)
([rmems/synthetic-tutor#52](https://github.com/rmems/synthetic-tutor/issues/52)).
It starts with the supported `calculus.derivatives.power_rule` family from
[RM-2621](https://linear.app/rpd-34/issue/RM-2621/gen-spec-calculusderivative-misconceptions-pilot-20)
and [RM-2503](https://linear.app/rpd-34/issue/RM-2503/release-the-verified-300-dialogue-derivative-misconceptions-sft-pilot).
CPT lessons are worked instructional documents; SFT dialogues stay in their
own `tutor-build` export.

## Contract

The schema is `schemas/document.schema.json`, generated from
`tutor_schema::InstructionalDocument` and kept in sync by
`crates/tutor-schema/tests/document.rs`. A document carries:

| Contract field | Where it lives |
| --- | --- |
| stable document ID, version, topic, objective (`cpt`) | top-level fields (`document_id`, `version`, `topic`, `objective`) |
| learning objective, prerequisites, definitions, assumptions, domain restrictions | top-level lesson fields |
| public worked derivation and final result | `worked_steps` (each step has a teaching explanation and a machine-replayable claim) and `final_result` |
| independent check | `independent_check` plus machine-readable `verification` evidence |
| source permissions | `metadata.rights` (`source`, `rights_entry`, `training_allowed`, `redistribution_allowed`) |
| generator and verifier revisions, seeds | `metadata.generator`, `metadata.lineage`, `verification` |
| lineage shared with SFT | `metadata.lineage.problem_id`, `source_problem_sha256`, `variant` |
| QA decisions | `metadata.qa` |

`InstructionalDocument::render()` emits only the standalone Markdown lesson
(title, objective, prerequisites, definitions, assumptions, domain
restrictions, problem, worked derivation, final result, independent check).
IDs, seeds, rights, revisions, lineage, verification checks and QA decisions
never enter the model-visible text.

The field mapping is compatible with the
[RM-2685](https://linear.app/rpd-34/issue/RM-2685/build-a-rights-cleared-technical-continued-pretraining-corpus-and)
document contract and the objective-specific CPT view in
[RM-2654](https://linear.app/rpd-34/issue/RM-2654/etl-preserve-cpt-sft-preference-and-reward-datasets-from-ingestion):
the training view is a document-only JSONL row with an explicit
`objective: "cpt"`, and the auditable metadata sidecar keeps source
ownership, rights, lineage, verification evidence, exclusions and split
evidence alongside it.

## Verification

`tutor-cpt` reuses [`tutor-verify`](../crates/tutor-verify/src/lib.rs) and
the existing Rust/Julia boundary:

- The source problem must already carry an independent verification record
  from the problem pipeline ([RM-2501](https://linear.app/rpd-34/issue/RM-2501/problem-generators-verification-pipeline-no-unverified-answer-ships)).
- `tutor-cpt` rebuilds the candidate problem from the document's public
  `worked_steps` claims and runs `tutor_verify::verify`: every intermediate
  step must trace to declared parameters or an earlier output and replay
  exactly, and the final value must equal the independently recomputed answer.
  A wrong intermediate step is rejected even when its final value happens to
  be correct.
- Domain bounds from the source problem's `difficulty` record are checked
  again, along with schema constraints, lineage/topic/statement/answer binding,
  rights and the independent check method.
- Missing evidence, failed checks, dialogue-shaped inputs (chat `messages`,
  `turns`, `row_id`, `objective: "sft"`), duplicate IDs, held-out matches and
  duplicates all fail closed with stable reason codes in
  `rejected/rejected.jsonl`.

Executable code lessons will add pinned runtimes, fixtures and sandbox
execution evidence under
[RM-2694](https://linear.app/rpd-34/issue/RM-2694/sandbox-cross-language-code-execution-and-verify-results-independently)
and
[RM-2695](https://linear.app/rpd-34/issue/RM-2695/generate-verified-examples-that-pair-mathematical-derivations-with).
A math-only document needs no code block and uses the exact integer
recompute and step replay above. No model training, paid generation or
publication happens here.

## Generation and rights

`tutor-cpt` generates one original procedural lesson per verified problem
with `template::generate_candidate` (generator `power_rule_worked_lesson`,
version 1). No teacher model is called, so no private coursework or personal
logs are used and the rights registry entry is `procedural`. Any future
teacher-assisted expansion must apply the
[rights registry](rights.md) entry for the exact model and channel **before**
generation and still require independent validation; the pipeline rejects
documents whose rights do not permit training or lack a named registry entry.

## Build and outputs

```sh
cargo run -p tutor-generate --bin tutor-generate -- run \
  --generator binomial_derivative_at_point --seed-start 0 --count 10 \
  --out out/problems

cargo run -p tutor-cpt --bin tutor-cpt -- build \
  --family derivative-power-rule-cpt \
  --release v1 \
  --problems out/problems/verified/problems.jsonl \
  --out datasets/cpt-derivative-power-rule
```

`--documents <file.jsonl>...` validates supplied documents instead of
generating them. `--previous-manifest` freezes earlier CPT document/problem
assignments. `--sft-manifest <manifest.json>` reads an SFT release manifest
read-only: shared problem lineages keep the same split, deliberate train-only
reuse is reported separately, and the SFT files are never written.

The output directory (gitignored) contains:

| Artifact | Contents |
| --- | --- |
| `train.jsonl`, `validation.jsonl`, `test.jsonl` | document-only training view: `document_id`, `objective`, `topic`, `split`, `lineage_id`, `text`; deterministic order |
| `metadata.jsonl` | auditable sidecar mapping each document to its generator, lineage, rights, QA decision, verification evidence and `text_sha256` |
| `rejected/rejected.jsonl` | every rejected candidate with stage, stable reason code and detail |
| `report.json` | candidates/admitted/unique counts, splits, topics, generators, difficulty, rejected reasons, split report, contamination report and CPT/SFT overlap |
| `qa-sample.json` | deterministic cross-split QA sample with text, verification and current QA status (`unreviewed`; human verdicts are recorded by the release QA workflow) |
| `subject-checks.json` | separate held-out subject records for downstream task-quality scorers (Peira) — never used for training |
| `schema/document.schema.json` | copy of the document contract |
| `local-manifest.json` | local manifest for the Agoge experiments (RM-95 / RM-2689): training files, sidecar, report, QA sample, subject checks, schema, boundary/EOS policy and lineage split index |
| `checksums.sha256` | `sha256sum`-style checksums for every artifact except the manifest and itself |
| `manifest.json` / `manifest.json.sha256` | release record written last and atomically, with inputs, artifact digests, counts, assignments, contamination and overlap |

### Boundary and EOS policy

Each JSONL line is one document boundary. The model-visible text is in the
`text` field with **no chat template** and **no EOS token embedded**. The
consumer appends its EOS token after each document. A consumer should not
strip roles from SFT rows to build CPT documents; those inputs are rejected
as dialogue-shaped.

### Token, dedup and lineage ownership

Token counts, difficulty balance and diversity reporting belong to
[RM-2696](https://linear.app/rpd-34/issue/RM-2696/report-token-counts-difficulty-balance-and-diversity-for-cpt-and-sft)
(`report.json` records `token_counts: "deferred_to_rm_2696"`). Production
cross-objective deduplication and the shared lineage index belong to
[RM-2693](https://linear.app/rpd-34/issue/RM-2693/deduplicate-cpt-documents-deterministically-and-preserve-problem);
this crate already deduplicates deterministically on the rendered lesson,
keys splits by the canonical problem ID shared with SFT, and records
train-only overlap when an SFT manifest is supplied.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo doc --no-deps --all-features --locked
```

Regenerate the committed schema after changing document types:

```sh
cargo run -p tutor-schema --example print_document_schema > schemas/document.schema.json
```
