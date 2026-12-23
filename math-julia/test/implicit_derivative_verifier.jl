# Test-only verifier. Rust differentiates the expression symbolically; this
# script samples the original polynomial along lines through the given point.
# For a quadratic, the symmetric difference is exactly the linear coefficient.

function verify_implicit_derivative(fields)
    length(fields) == 9 || return "invalid_frame"
    fields[end] == "derivatives.implicit_differentiation" || return "wrong_planted_label"
    a, b, c, x, y, slope_num, slope_den, omission = parse.(BigInt, fields[1:8])
    a > 0 && b > 0 || return "invalid_conic"
    residual(u, v) = a * u^2 + b * v^2 - c
    iszero(residual(x, y)) || return "point_off_curve"
    linear_term(dx, dy) =
        (residual(x + dx, y + dy) - residual(x - dx, y - dy)) / (big(2) // 1)
    if iszero(linear_term(0, 1))
        return iszero(linear_term(1, 0)) ? "singular_point" : "vertical_tangent"
    end
    iszero(slope_den) && return "wrong_slope"
    iszero(linear_term(big(1) // 1, slope_num // slope_den)) || return "wrong_slope"

    # Dropping dy/dx treats y as changing at unit rate. The student's
    # differentiated equation wrongly sets this constant residual to zero.
    unit_rate_residual = linear_term(1, 1)
    iszero(unit_rate_residual) && return "degenerate_omission"
    omission == unit_rate_residual || return "wrong_omission"
    return "ok"
end

for line in eachline(stdin)
    println(verify_implicit_derivative(split(line)))
end
