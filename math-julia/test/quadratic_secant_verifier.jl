# Local, test-only verifier for Rust quadratic fixtures. Deliberately independent
# of the expansion used by Rust; uses polynomial evaluations in exact rationals.
# A frame is a b c x limit linear_term then eight rows of sign denominator slope_num error_num.

function verify_quadratic_secant(frame)
    length(frame) == 38 || return "invalid_frame"
    a, b, c, x, limit, linear_term = frame[1:6]
    iszero(a) && return "not_quadratic"
    poly(t) = (a * t + b) * t + c
    before, at, after = poly(x - 1), poly(x), poly(x + 1)

    # These central differences determine the constant and linear coefficients
    # of the quotient for any quadratic, without expanding Rust's formula.
    derivative = (after - before) // 2
    curvature = (after - 2 * at + before) // 2
    limit == derivative || return "wrong_limit"
    linear_term == curvature || return "wrong_h_coefficient"

    previous = big(0)
    for offset in 7:8:length(frame)
        first_row = view(frame, offset:offset+3)
        second_row = view(frame, offset+4:offset+7)
        denominator = first_row[2]
        first_row[1] == -1 && second_row[1] == 1 || return "invalid_grid"
        denominator == second_row[2] && denominator > previous || return "invalid_grid"
        for row in (first_row, second_row)
            sign, q, slope_numerator, error_numerator = row
            h = sign // q
            quotient = (poly(x + h) - at) / h
            slope_numerator // q == quotient || return "wrong_slope"
            error_numerator // q == abs(quotient - derivative) || return "wrong_absolute_error"
        end
        previous = denominator
    end
    return "ok"
end

function verify_secant_claim(fields)
    proof_end = min(length(fields), 38)
    frame = parse.(BigInt, fields[1:proof_end])
    verdict = verify_quadratic_secant(frame)
    (verdict == "ok" && length(fields) > 38) || return verdict
    label, claim = length(fields) >= 40 ? fields[39:40] : ("", "")
    a, b, c, x = frame[1:4]
    poly(t) = (a * t + b) * t + c
    center = poly(x)
    derivative = (poly(x + 1) - poly(x - 1)) // 2

    if label == "derivatives.secant_as_tangent" && claim == "exact_from_secant"
        length(fields) == 43 || return "invalid_frame"
        sign, q, numerator = parse.(BigInt, fields[41:43])
        abs(sign) == 1 && q > 0 || return "invalid_planted_step"
        any(i -> frame[i] == sign && frame[i+1] == q, 7:4:37) || return "invalid_planted_step"
        h = sign // q
        slope = (poly(x + h) - center) / h
        numerator // q == slope || return "wrong_planted_slope"
        return slope != derivative ? "ok" : "degenerate_secant"
    elseif label == "derivatives.undefined_quotient_implies_no_limit" && claim == "no_limit_at_zero"
        length(fields) == 42 || return "invalid_frame"
        constant, linear_term = parse.(BigInt, fields[41:42])
        curvature = (poly(x + 1) - 2 * center + poly(x - 1)) // 2
        # The simplified quotient agrees at every nonzero h and has a finite
        # limit. Denominator zero at h = 0 is the only premise of the bad inference.
        constant == derivative && linear_term == curvature || return "wrong_planted_quotient"
        return "ok"
    end
    return "wrong_planted_label"
end

if abspath(PROGRAM_FILE) == @__FILE__
    for line in eachline(stdin)
        println(verify_secant_claim(split(line)))
    end
end
