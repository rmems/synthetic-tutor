# Quadratic secant slope proof

This is the next proof step for the
[derivative-definition slice (#15)](https://github.com/rmems/AI-ML-SWE-synthetic-tutor/issues/15),
following its taxonomy in #47. It makes no tutor dialogues or dataset records.

Run from the repository root with Rust and Julia:

```sh
cargo test --locked -p tutor-generate --test quadratic_secant_proof -- --include-ignored
```

The verifier only needs Julia's standard runtime. Set `JULIA_EXE` to its
executable if it is not already on your PATH. GitHub Actions runs the same
command after the existing Rust ↔ Julia bridge tests, even if they fail,
provided Julia and the bridge build are ready. The proof uses only local
numeric fixtures and the Julia runtime.

The Rust fixture draws seeded nondegenerate quadratics and builds four
shrinking nonzero steps on each side. Each slope and its absolute error are
recorded as exact fractions. The limit witness is the constant plus linear
term of the difference quotient: the linear term tends to zero as the step
tends to zero. Julia independently evaluates the original quadratic at
each step, recomputes the limit and linear term by central differences, and
rejects altered slopes, errors or invalid step grids. The proof is wired
only to the test and passes numeric frames to Julia over local standard
input; it does not add a production wire operation.

This proof does not authorize a derivative-definition generation batch.
An approved scope/spec, production schema and verification wiring, the
student and dialogue layers, held-out checks, and QA remain separate.

## Planted claims and implicit derivative fixtures

The same command checks each of the five seeded quadratics with left and
right secant claims that mistake one correct finite slope for the exact
derivative. It also checks the claim that the limit fails at a hole even
though the nonzero-step quotient was simplified correctly. Julia recomputes
the slopes and quotient terms from the original polynomial. The tests
reject zero steps, incorrect arithmetic and a label paired with the wrong
claim.

The implicit test uses three invented conics of the form **ax² + by² = c**.
Rust computes the slope by symbolic differentiation. Julia substitutes
a line through the point into the original equation and checks that the
coefficient of the line parameter is zero, using exact rational
arithmetic. It then checks the nonzero residual caused by treating the
inner rate of change as one, the effect of omitting dy/dx. Negative cases
cover an off-curve point, a wrong slope or omission residual, a wrong
label, a vertical tangent, a singular point and a unit-slope case where
that omission is numerically hidden.

These are structured test claims. Neither proof emits simulator attempts
or dialogues, adds production wire or schema support, or consumes the
[frozen eval partition](../evals/heldout/README.md).
