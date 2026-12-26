# Offline CPT/SFT lineage reference

This test-only [fixture](../crates/tutor-build/tests/fixtures/lineage_reference/input.json) and its [expected report](../crates/tutor-build/tests/fixtures/lineage_reference/expected.json) use invented IDs and expressions for [#55](https://github.com/rmems/synthetic-tutor/issues/55). Explicit parent links are the source of lineage in this fixture. The reference applies a hold-out decision to all three nodes in the document → rewritten solution → dialogue chain. Conflicting train and test assignments block another lineage, and the recorded assignments remain visible. The marked train-only pair has two representations and contributes one unique retained problem and one reuse count.

The unfrozen SFT root has a pinned expected validation split. An independent calculation of the v1 little-endian SHA-256 draw places its ID at bucket 9291, in the validation range [9000, 9500). The fixture records expressions verbatim. A separate check exercises the existing dialogue normalizer on a positive/negative pair and verifies that the SFT-only control keeps its frozen validation split. The golden report must match, and reversing the input produces identical serialized bytes.

```sh
cargo test --offline --locked -p tutor-build --test lineage_reference
```

Production CPT ingestion, normalization and near-duplicate policy, handling unresolved or multiple lineage links, rights, and shared manifest output remain under #55. This reference has no production assembler or admission caller.
