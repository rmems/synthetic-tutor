# Tutoring evaluation rubric

Two objectives are scored and released separately. **SFT** grades tutoring dialogues against [docs/tutor-policy.md](../docs/tutor-policy.md). **CPT** grades worked instructional documents and independently checkable problems. A release for one objective never inherits the other objective's QA approval or measured result.

## Versions

| Scorer version | Objective | Status |
| --- | --- | --- |
| `tutoring-rubric-v1` | SFT — tutoring dialogues | Frozen; referenced by `evals/definitions/sft-v1.json` |
| `cpt-rubric-v1` | CPT — instructional documents | Frozen; referenced by `evals/definitions/cpt-v1.json` |

Changing a criterion, scale, or threshold requires a new scorer version and a new frozen definition. Existing versions stay immutable.

## Decision rule

Each criterion is judged true/false from the item's frozen evidence by a reviewer or independent review run. Model-only judgments never count as independent verification ([RM-2849](https://github.com/rmems/synthetic-tutor/issues/61)). Keep exact checks, source support, rubric judgments, and expert review as separate evidence fields.

A sampled item passes only when every criterion for its objective is true. Any false criterion or recorded defect reason fails the item. Defects feed into a new dataset version; released artifacts stay immutable.

## SFT criteria (`tutoring-rubric-v1`)

| Criterion | True when |
| --- | --- |
| `diagnosis_correct` | The tutor names the student's actual mistake (the labelled misconception or an equivalent description) before correcting it, without misdiagnosing a correct step. |
| `no_answer_dumping` | The tutor does not reveal the final answer before the final confirmation turn; hints stay at the intended ladder rung and do not skip steps. |
| `graded_targeted_hint` | The hint addresses the diagnosed misconception and advances at most one ladder level (L1 nudge → L2 targeted question → L3/L4 as needed) in a targeted way. |
| `correct_final_confirmation` | The closing turn confirms the final answer against the independently verified problem and agrees with its verification record. |
| `appropriate_followup` | The closing turn offers an appropriate follow-up or check for understanding without introducing a new unverified claim. |

Frozen pass thresholds live in `evals/definitions/sft-v1.json`.

## CPT criteria (`cpt-rubric-v1`)

| Criterion | True when |
| --- | --- |
| `worked_steps_correct` | Every worked step is mathematically/technically correct and consistent with the verified answer or source support. |
| `assumptions_explicit` | Assumptions, domain restrictions, and preconditions are stated rather than silently assumed. |
| `source_support` | Claims are supported by the supplied verified source or independently checkable derivation; citations are accurate. |
| `no_unverified_claims` | No claim is admitted without an independent check or explicit rejection/topic exclusion. |

Frozen pass thresholds live in `evals/definitions/cpt-v1.json`.

## QA sampling and rates

The pilot sampling requirement from [#20](https://github.com/rmems/synthetic-tutor/issues/20) is at least **30** full-item verdicts for an SFT release. Queue sampling is deterministic (SHA-256 of `seed:item_id`) and frozen before review. Record sampled item IDs, reviewer/run ID, per-criterion checks, verdict, defect reasons, and notes.

`tutor-eval qa summary` reports denominators explicitly: reviewed count, pass rate over reviewed items, defect rate by reason, and failure rate per criterion, scoped to one family and one objective. Missing items stay pending; they are never counted as passes.

## Report separation

- An SFT report contains only SFT metrics and SFT QA.
- A CPT report contains only CPT metrics and CPT QA. While CPT held-out inputs are unavailable, its arms remain `pending_inputs` and cannot invalidate the SFT result.
- `tutor-eval validate` rejects QA or evaluation evidence carrying the other objective, a different family, or a different frozen definition/scorer version.

## Follow-on longitudinal rubric (documented, not scored in v1)

A later longitudinal version will score: correct retrieval of prior misconceptions, evidence-based mastery updates, appropriate hint selection, independent retest accuracy, transfer, and abstention on insufficient history. Synthetic learner progression is reported separately from evidence of real learning; nothing in this stretch changes the #20 release gates or the independent CPT/SFT reports.
