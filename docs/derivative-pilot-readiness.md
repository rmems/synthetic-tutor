# Derivative misconceptions pilot readiness

Local pre-generation spec for [RM-2621](https://linear.app/rpd-34/issue/RM-2621/gen-spec-calculusderivative-misconceptions-pilot-20), [RM-2502](https://linear.app/rpd-34/issue/RM-2502/synthetic-student-simulator-planted-misconception-attempts-at-graded), and [RM-2503 (#20)](https://github.com/rmems/synthetic-tutor/issues/20). Evidence uses base `7b1cede`, Rust 1.99.1 and Julia 1.13.2 in WSL.

## Family and coverage

The math family is `calculus.derivative-misconceptions`. The release target remains 300 independently verified dialogues, with 240 corrections and 60 confirmations across five topics. The procedural source supplies the problem, answer, worked steps and student trajectory. A conditionally cleared direct Hyperagent lane may rephrase eligible **tutor** diagnosis and hint turns only. Every correction carries one compatible primary label from [taxonomy v2](../schemas/taxonomy.yaml). In a confirmation the correct attempt carries no label.

| Topic | Independent problem verification | Procedural evidence and gaps |
| --- | --- | --- |
| Derivative definition | [Quadratic secant proof](quadratic-secant-proof.md). Julia recomputes slopes and limits from seeded Rust problems in exact arithmetic. | Five seeds passed. The proof checks ten `derivatives.secant_as_tangent` claims and five `derivatives.undefined_quotient_implies_no_limit` claims, plus malformed or incorrectly labelled claims. Production generation, verification and simulator transformations remain open. |
| Power rule | Rust binomial generator → Julia `verify_answer`. Julia polynomial generator → Rust recomputation and step replay. | The binomial confirmation passed in the smoke test. An extra polynomial fixture at seed 1 passed independent verification. The simulator refused `derivatives.power_rule_overgeneralised` on that polynomial. A compatible problem shape and transformation are still needed. |
| Product rule | Julia product generator → Rust recomputation and step replay. | Two smoke corrections at seeds 1 and 2 exercise `derivatives.product_rule`. Seed 1 also passed task-pack export and quarantine rehearsal. |
| Chain rule | Julia chain generator → Rust recomputation and step replay. | Two smoke corrections at seeds 3 and 4 exercise `derivatives.chain_rule`. Seed 3 also passed task-pack export and quarantine rehearsal. |
| Implicit differentiation | In test fixtures, Julia independently derives the tangent condition by substituting lines into the original conic. | Three rational slopes and their `derivatives.implicit_differentiation` omissions passed. Off-curve, vertical, singular, degenerate or tampered cases were rejected. Production problem generation, verification and simulator transformations remain open. |

`algebra.sign_error` is declared in some generated problems. Its taxonomy entry describes moving a term or distributing a negative. The product seed 1 probe refused the label because there is no transformation. A declared label alone cannot qualify a correction. For the two supported rule transformations, the smoke test checks the rendered wrong and final answers, exact hint depth, taxonomy, dialogue schema and tutor policy across deterministic replay. That smoke test uses typical, terse profiles and L1/L2 persistence. Broader profile and persistence coverage, RM-2502's original hand spot-check and its one-substantive-error criterion still need recorded evidence or an owner-approved scope decision. Reuse the release QA campaign for that evidence.

## Frozen eval partition

[derivative-readiness-v1.jsonl](../evals/heldout/derivative-readiness-v1.jsonl) freezes six independently authored, hand-derived prompts and references covering all five release topics, with two derivative-definition prompts. SHA-256 `9bef866c1128c80c34b4505ad4e88269ee82454e432bde1686261144ed245766`. Keep these records out of generation seeds, teacher tasks, examples and tuning. Rust and Julia proof inputs live in the test sources and are separate from this partition. Use a new version for a revised partition. This is a small held-out readiness fixture. Its answers cover topics that still lack production verification, and its size supports a smoke gate only.

The production assembler read the pinned corpus. It found zero held-out matches for the two procedural baselines. A separate probe added an identical product statement under a different problem ID to a disposable copy of the corpus and produced one `heldout_exact_match`. A regression using the actual frozen chain prompt also catches explicit multiplication before a parenthesized expression and near copies with a prose edit. Equivalent spacing and square brackets match. Coefficient, sign and grouping changes stay distinct. The corpus on disk kept its original hash. Production assembly should record corpus hashes, exact and near-match rejections and dedup counts for the full batch.

The statement matcher covers the tested scalar notation, including integer factors, zero fractions on standalone decimal literals, supported multiplication glyphs, and paired inline Markdown formatting. Decimal notation inside identifiers, dotted sequences, and scientific notation retains its spelling. It also covers whitespace before common function arguments and bare square roots of a single unsigned number at a clear boundary. A radical glyph is recognized with an explicitly grouped mathematical argument. Ungrouped radical glyphs and other unclear argument boundaries remain unverified. A whitespace-separated bracketed number before sentence punctuation is ambiguous in a mixed prose and math statement. The matcher preserves the bracketed factor in this position. Citation equivalence there is unverified and needs an explicitly identified citation or manual review. Juxtaposition after a bare identifier can be either multiplication or function application. The matcher does not assume that an explicit asterisk is equivalent in that position. The notation rules apply only to the structured held-out and verified candidate problem statements. Dialogue turns and held-out metadata keep the prose fingerprint. Whole-dialogue similarity checks the verified statement for differences in the posed problem. For handwritten rows without a verified statement, it checks the first student prompt. Tutor prose never enters that math comparison. The notation pass is bounded to 4,096 bytes per statement. An oversized candidate requires separate review and an oversized held-out statement fails corpus loading, so it cannot silently weaken the held-out comparison. The fixture suite does not establish general algebraic equivalence.

## Local teacher rehearsal

On the rehearsal machine, the private evidence is in `datasets/derivative-pilot-readiness/complete-v1/`. `rehearse.py` in its parent reproduces it on this machine. Each case has `problem.json`, `attempt-spec.json`, `dialogue.json`, `task-pack.json`, the generation and simulator manifests/run logs, and invented `fixture-*` import evidence. Use the seed in the emitted attempt's `provenance.seed` when forming `attempt-spec.json`. The CLI derives that per-problem seed from `--seed-start`; using the stream seed directly can change replayed student turns.

| Case | Verified problem | Exact task-pack SHA-256 |
| --- | --- | --- |
| Product | `product_rule_at_point/v1/seed-1` | `7a343dd916d2925c1af8a6e36ae1cbc876db697ab4ee28b67758813322be26cc` |
| Chain | `chain_rule_at_point/v1/seed-3` | `95f484bc4e18d53e558eb65fe5a0e7e5d21ab26ff7674726bb12bacd0f89976f` |

Both packs replayed byte-for-byte with the exact label `DeepSeek V4.1 Flash` on `hyperagent`. Only turn indices 2 and 4 were editable. Both invented artifacts imported with exit 2, preserved the three original files, and recorded `teacher_admission_blocked`. Wrong hashes, an exact-label mismatch, changes to a fixed turn and an early answer each returned exit 1 without a quarantine directory. The private build accepted the two procedural baselines, both assigned to train by the splitter, and rejected six teacher-shaped inputs including extracted rows and relabelled envelopes. The build and overlap probe manifests are under `local-build/` and `local-overlap-build/`. This tiny procedural split supplies no release counts.

The focused WSL checks passed:

```sh
cargo test --offline --locked -p tutor-teachers -p tutor-build -p tutor-generate -p tutor-schema
cargo test --offline --locked -p tutor-generate --test quadratic_secant_proof -- --include-ignored
# Start a local Julia worker on the same endpoint before running the smoke test.
TUTOR_MATH_ENDPOINT=tcp://127.0.0.1:36557 cargo test --offline --locked -p tutor-generate --test pilot_smoke -- --ignored
```

To reproduce the packing and import checks on another checkout, follow [the offline teacher recipe](teacher-readiness.md) with your own invented and verified procedural correction. On the rehearsal machine, the command below exercises both cases and their rejection probes. Run it from WSL with the same loopback worker active and use a new output directory on the Linux filesystem. On the Windows-mounted checkout the importer returned OS error 22 when publishing quarantine. It succeeded on WSL's Linux filesystem.

```sh
export CARGO_TARGET_DIR=/tmp/synthetic-tutor-readiness-target
cargo build --offline --locked -p tutor-teachers -p tutor-build -p tutor-generate
python3 datasets/derivative-pilot-readiness/rehearse.py "$(mktemp -d)/rehearsal"
```

## Owner gate for a tiny sample

Local preparation and recorded-artifact intake are wired for the two rehearsed product and chain baselines. The owner submits the pack and records the returned artifact in Hyperagent. There is no provider call in this workflow. Import saves a quarantined record, and the assembler enforces the independent training and export restrictions. The direct API and OpenRouter routes do not supply an automated live teacher path in this checkout.

1. Resolve the [rights registry](rights.md) pre-generation gate for this repository, exact model and direct Hyperagent channel. Confirm run approval before submitting a pack. The current registry leaves the exact scope of the prior written replies unresolved.
2. Once cleared, start with one task pack and its matching procedural baseline. Keep the original bytes and hash. Record the actual model, timestamp and thread/run IDs. Add serving provider and revision only with evidence. A picker label alone cannot identify a checkpoint or hosting provider.
3. Follow the [teacher import recipe](teacher-readiness.md) with a fresh import manifest from the real artifact. The `fixture-*` manifests contain invented evidence for the rehearsal. Save quarantine output on the WSL Linux filesystem and have a separate reviewer compare the wording and pedagogy to the baseline before considering any admission change.
4. Keep the full release gates open for five-topic coverage, frozen production splits, measured decontamination, at least 30 recorded full-dialogue QA verdicts, rights and release export. The current importer quarantines valid recorded artifacts.
