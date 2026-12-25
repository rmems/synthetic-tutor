# Curriculum vocabulary v1

[registry-v1.json](registry-v1.json) is an offline seed for [#54](https://github.com/rmems/synthetic-tutor/issues/54). The coverage matrix owns coverage counts and the established math topic IDs. The registry links topics to separately identified implementations, ordered tracks, aliases, and prerequisites. The tensor-shape and SQL topics are planning IDs pending coverage-matrix admission.

The math product-rule entry points to existing Rust verification evidence. Rust and Julia are pipeline implementation tools for this entry. The subject is math, so its runtime, framework, and version are null. Python/NumPy, Python/PyTorch, and SQL/SQLite are planned. Their runtime names describe intended targets, and null versions indicate that runner and library pins are pending. A planned entry is ineligible for production selection. Registry status supplies curriculum evidence only. Generation, verification, rights, and export still use their existing gates.

Use an existing topic ID and add a distinct implementation ID when adding a framework variant. Preserve published versions and IDs for historical references. Retirement, version-pinned runners, and replay of old manifests need a follow-up contract under #54. Before promoting a planned runtime, record the exact runtime and framework versions, verifier identity, and passing independent fixture evidence. Later tracks have order entries without implementation records.

```sh
cargo test --offline --locked -p tutor-schema --test curriculum_registry
```
