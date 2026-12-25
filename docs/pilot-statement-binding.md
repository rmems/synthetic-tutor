# Offline pilot statement binding

`tutor_teachers::audit_pilot_statement` is a read-only check for the verified problem embedded in a known local Hyperagent task pack. It checks the existing stable problem ID and independently replays the integer answer and steps. The supported shapes are the Julia v1 product-rule and chain-rule templates used in the two-case rehearsal. The task pack's original byte digest and selection remain separate checks.

The function renders both polynomials from typed coefficients and checks the source problem statement before comparing another displayed statement. Only the final evaluation token can vary. For example, `-001.000` equals the typed point `-1`, and `.1` differs from `1`. Decimal parsing uses ASCII digits, an optional sign and an optional fractional part, with a 32-byte token bound and no floating-point conversion. Scientific notation, rewrites of formulas or prose, other templates, and missing or invalid verification return `Unverified`. The original pack's statement and verified parameters remain the reference.

```sh
cargo test --offline --locked -p tutor-teachers --test statement_binding
```

Refs [#20](https://github.com/rmems/synthetic-tutor/issues/20#issuecomment-8054469037) and [#41](https://github.com/rmems/synthetic-tutor/issues/41). The audit has no import, export, generation, or admission caller. The held-out matcher work, production verification and coverage, rights clearance, and release QA remain open.
