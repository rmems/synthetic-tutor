//! Test-only conic problems and dropped-dy/dx claims. No dataset rows.

use tutor_schema::MisconceptionId;

use super::verify_in_julia;

const TOPIC: &str = "calculus.derivatives.implicit_differentiation";
const LABEL: MisconceptionId = MisconceptionId::DerivativesImplicitDifferentiation;

#[derive(Clone, Copy)]
struct Witness {
    // a*x² + b*y² = c at (x, y).
    a: i64,
    b: i64,
    c: i64,
    x: i64,
    y: i64,
    slope: (i64, i64),
    omitted_factor_residual: i64,
}

impl Witness {
    fn new(a: i64, b: i64, x: i64, y: i64) -> Self {
        let x_term = 2 * a * x;
        let y_term = 2 * b * y;
        Self {
            a,
            b,
            c: a * x * x + b * y * y,
            x,
            y,
            slope: (-x_term, y_term),
            omitted_factor_residual: x_term + y_term,
        }
    }

    fn frame(self, label: MisconceptionId) -> String {
        format!(
            "{} {} {} {} {} {} {} {} {}",
            self.a,
            self.b,
            self.c,
            self.x,
            self.y,
            self.slope.0,
            self.slope.1,
            self.omitted_factor_residual,
            label.as_str()
        )
    }
}

#[test]
#[ignore = "requires a local Julia executable"]
fn julia_checks_implicit_slopes_and_the_missing_chain_factor() {
    assert!(LABEL.topics().contains(&TOPIC));
    let base = Witness::new(2, 5, 3, -2);
    assert_eq!(
        (base.c, base.slope, base.omitted_factor_residual),
        (38, (-12, -20), -8)
    );
    let cases = [
        (base.frame(LABEL), "ok"),
        (Witness::new(3, 4, -2, 5).frame(LABEL), "ok"),
        (Witness::new(4, 2, -3, -1).frame(LABEL), "ok"),
        (
            Witness {
                c: base.c + 1,
                ..base
            }
            .frame(LABEL),
            "point_off_curve",
        ),
        (
            Witness {
                slope: (-13, -20),
                ..base
            }
            .frame(LABEL),
            "wrong_slope",
        ),
        (
            Witness {
                slope: (1, 0),
                ..base
            }
            .frame(LABEL),
            "wrong_slope",
        ),
        (
            Witness {
                omitted_factor_residual: -7,
                ..base
            }
            .frame(LABEL),
            "wrong_omission",
        ),
        (
            base.frame(MisconceptionId::DerivativesChainRule),
            "wrong_planted_label",
        ),
        (Witness::new(2, 5, 3, 0).frame(LABEL), "vertical_tangent"),
        (Witness::new(2, 5, 0, 0).frame(LABEL), "singular_point"),
        (
            Witness::new(2, 2, 3, -3).frame(LABEL),
            "degenerate_omission",
        ),
    ];
    let (frames, expected): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
    assert_eq!(
        verify_in_julia("implicit_derivative_verifier.jl", &frames),
        expected
    );
}
