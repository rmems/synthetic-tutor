# Offline toy token accounting

This [#58](https://github.com/rmems/synthetic-tutor/issues/58) example exercises the accounting contract with [invented span lengths](../crates/tutor-build/examples/fixtures/toy_token_accounting.json). The tokenizer revisions, templates, and special tokens are toy identifiers. The example reads only the bundled fixture and writes JSON to stdout.

```sh
cargo run --offline --locked -p tutor-build --example toy_token_accounting
cargo test --offline --locked -p tutor-build --example toy_token_accounting
```

Raw tokens are the supplied content spans before template tokens. Rendered tokens include template spans. The toy policy keeps a prefix up to the profile's maximum length, then pads to that length. CPT document spans and SFT tutor spans contribute to loss after truncation. SFT student spans and template spans are masked. Padding is outside both the retained and masked counts. The counts describe target positions supplied by the fixture before any trainer-specific label shift or packing.

| Profile | Objective | Raw | Rendered | Retained | Truncated | Masked | Loss-bearing | Padding | Unavailable rows |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| toy-a | CPT | 13 | 17 | 14 | 3 | 3 | 11 | 2 | 0 |
| toy-a | SFT | 20 | 25 | 21 | 4 | 16 | 5 | 3 | 1 |
| toy-b | SFT | 5 | 6 | 6 | 0 | 3 | 3 | 0 | 0 |

For example, the first SFT row under `toy-a` retains three student positions, two template positions, and three tutor targets. Another row retains eight masked positions after truncation removes its entire tutor turn. The unavailable row has `null` counts and is excluded from the known subtotal. A profile and objective with only unavailable rows has a `null` subtotal. The `toy-b` profile contains SFT only. The same invented case ID appears in CPT and SFT under toy-a and in SFT under toy-b. Each representation contributes only to its objective and revision subtotal, while the report counts five distinct case IDs overall. Repeated IDs within one objective and revision are rejected. The unique-case count includes unavailable rows.

## Offline fixture distributions

The optional report reads three independent sets of bundled fixtures. Both output formats use the same counts. The default command above keeps its original JSON shape.

```sh
cargo run --offline --locked -p tutor-build --example toy_token_accounting -- --format distributions
cargo run --offline --locked -p tutor-build --example toy_token_accounting -- --format table
```

The distribution report uses schema version 1. Its three sections have separate ID spaces. Only the accounting fixture supplies token lengths.

- `token_accounting` carries the existing per-revision CPT and SFT counts. A row with `"spans": null` produces `null` counts and contributes to the unavailable-row count. Omitting the `spans` field is an error.
- `sft_candidates` counts every input in the [assembly row fixture](../crates/tutor-build/tests/fixtures/rows/valid.jsonl), including repeated problems and deliberately invalid candidates. The `binomial_degree_v1` difficulty rubric groups binomial derivatives by the leading exponent in the linked problem parameters. Missing problems and unsupported kinds use `unknown`. Degree is a structural proxy for these examples. The topic, attempt type and problem ID distributions each sum to the input row count.
- `lineage_reference` summarizes the [lineage fixture's expected decisions](../crates/tutor-build/tests/fixtures/lineage_reference/expected.json). Member counts include excluded rows. Retained rows are grouped by split and objective. A shared train pair adds one retained root and one reuse count. The report checks both root counts against the reference.

Production release-manifest reconciliation, measured tokenizer counts, broader difficulty and diversity metrics, train-only weighting, and the eligible-token budget remain open under #58.
