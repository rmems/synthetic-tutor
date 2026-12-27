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

Release-manifest reconciliation, production tokenizer measurements, objective mix and diversity breakdowns, difficulty and concentration reporting, train-only weighting, and the eligible-token budget remain open under #58.
