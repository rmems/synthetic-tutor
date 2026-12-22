# Rights registry

See [GitHub #17](https://github.com/rmems/synthetic-tutor/issues/17) and
[RM-2500](https://linear.app/rpd-34/issue/RM-2500/rights-registry-direct-hyperagent-deepseekkimimistral-roster).

**No snapshot, no generation.** An allowed source must have dated evidence
for its exact model and channel. Unlisted, removed and pending sources fail
closed. First-party procedural generation uses the repository and its
independent verifier as evidence. Keep generation, training/distillation and
public redistribution approvals distinct.

## Entries

### 1. DeepSeek V4.1 Flash via DeepSeek Open Platform API — `allowed`

This entry records the existing direct API output-use evidence.

- **Terms:** DeepSeek Open Platform Terms of Service —
  <https://cdn.deepseek.com/policies/en-US/deepseek-open-platform-terms-of-service.html>
  (release 2026-04-22, effective 2026-04-29). Snapshot pinned 2026-11-24.
- **Clause relied on:** §4.2(3) — "You may apply the Inputs and Outputs of the
  Services to a wide range of use cases, including personal use, academic
  research, derivative product development, training other models (such as
  model distillation), etc."
- **Verified:** output-use evidence verified 2026-11-20 (Raul, via KAI); terms
  snapshot re-verified and pinned 2026-11-24 (Devin, issue #17).
- **Notes:** decision record
  [synthetic-factory#186](https://github.com/rmems/synthetic-factory/issues/186).
### 2. MiMo V2.6 Flash (Xiaomi) — `removed`

Removed on 2026-11-27. The MIT weights licence recorded on the
`XiaomiMiMo/MiMo-V2.6-Flash-RL` model card (snapshot 2026-11-24, revision
`f657ba2f7d24c9adc5730675baaa2d34de878a49`) grants rights to the weights.
Hosted generation requires a separate hosted-output grant. Reinstatement
would require a dated amendment with that grant for the exact route.

### 3. Procedural generation — `allowed` (no teacher)

- **Channel/route:** first-party code — parameterised problem generators in
  Rust (`crates/tutor-generate`) with Julia math workers over the ZMQ bridge
  (`math-julia`, protocol `tutor-math/1`).
- **Terms:** none required — this is our own code and computed answers.
- **Clause relied on:** n/a (no third-party terms).
- **Verified:** pipeline exists per
  [#18](https://github.com/rmems/AI-ML-SWE-synthetic-tutor/issues/18);
  registered 2026-11-24 (Devin, issue #17).
- **Notes:** the preferred source wherever it can produce the family. Teachers
  add dialogue surface and variety on top of verified problems; they never
  originate an answer.

### 4. Direct Hyperagent — `pending` per model

The primary teacher channel is `hyperagent`. Select one exact displayed label
for each task pack and its returned artifacts. Keep batches and rows separate
by channel and model.

Use DeepSeek for volume, Mistral Large 4 for independent-family diversity,
and Kimi K3.1 Pro for hard reasoning and coding. Kimi K3 and Kimi K2.6
are optional calibration lanes.

| Exact displayed label | Training and publication evidence still required |
| --- | --- |
| DeepSeek V4.1 Flash 1214 | Approval for this exact label and repository |
| DeepSeek V4.1 Flash | Confirm exact coverage of the prior written replies for this repository and intended uses |
| DeepSeek V4 Pro | Approval for this exact label and repository |
| DeepSeek V4 Flash | Approval for this exact label and repository |
| Kimi K3.1 Pro | Approval for this exact label and repository |
| Kimi K3 | Approval for this exact label and repository |
| Kimi K2.6 | Approval for this exact label and repository |
| Mistral Large 4 | Approval for this exact label and repository |

The owner recorded these picker labels on 2026-12-17 in RM-2500. Displayed
labels establish selection. Pin applicable model and channel terms and map the
written approvals to each exact model and repository for generation,
training/distillation and redistribution. Capture the served revision and
provider where evidenced. Both remain unresolved here. Every row remains
blocked for training and release export.

The prior replies, dated 2026-10-13 and 2026-11-30, are cited in
[synthetic-factory#186](https://github.com/rmems/synthetic-factory/issues/186).
The November reply discussed this repository and use principally of DeepSeek
V4.1 Flash, subject to content monitoring and manual review of flagged use.
These references are leads for the exact coverage review.

### 5. OpenRouter `deepseek/deepseek-v4.1-flash-1017` — `pending`

Reference/fallback only. The offline pin came from [PR #50](https://github.com/rmems/synthetic-tutor/pull/50).
OpenRouter's [terms](https://openrouter.ai/terms) (§5.1 and §6.1, snapshot
2026-11-24) defer output use to applicable Model Terms. Pin the exact route's
Model Terms snapshot and record the actual serving provider before clearance.
Keep its rows separate from direct Hyperagent.

## Wiring

Use the [generation-spec template](../.github/ISSUE_TEMPLATE/generation-spec.yml)
to record the source and exact allowed entry. `tutor-ci rights-gate` checks
structured teacher citations against this registry. The
[offline teacher workflow](teacher-readiness.md) prepares task packs and
quarantines recorded candidates with per-row evidence. The release assembler
retains that evidence in rejection records and excludes those rows from splits.
