# Offline pilot admission preflight

Run the typed held-out check on an original local Hyperagent task pack and a trusted, nonempty JSON array of verified held-out `Problem` records.

```sh
cargo run --offline --locked -p tutor-teachers -- check-pilot-admission \
  --task-pack path/to/task-pack.json --heldout-problems path/to/verified-heldout-problems.json
```

The check uses the [task-pack statement audit](pilot-statement-binding.md) on the displayed question in the first student turn and on each held-out reference. Only the two audited Julia v1 derivative templates are supported. A verified reference matches by problem ID or exact typed parameters, including the evaluation point. Product factor order can vary. Chain composition order matters. Alternate integral decimal spellings of the displayed point do not change the identity.

| Result | Exit | Meaning |
| --- | ---: | --- |
| `held_out_overlap` | 2 | The candidate matches a verified held-out reference. |
| `unverified` | 2 | The pack, displayed question, or reference set cannot be checked. This includes an empty set, unsupported notation, or unavailable verification. |
| `no_typed_overlap` | 0 | No overlap was found within the supplied, verified typed references. |
| Input error | 1 | An input could not be read, is not UTF-8, or exceeds 64 KiB. |

A known verified match stays a hold even if another reference is unverified. The command always reports `admitted: false` for a completed check. It does not certify algebraic equivalence, completeness or provenance of the reference set, or the worked derivation. Existing task-pack provenance, quarantine, rights and release gates still apply.

The frozen v1 evaluation corpus remains text-only and is not a typed input to this command. The regression tests use invented fixtures. Production typed reference coverage and measured verification against the frozen evaluation set remain open under [#20](https://github.com/rmems/synthetic-tutor/issues/20) and [#41](https://github.com/rmems/synthetic-tutor/issues/41).
