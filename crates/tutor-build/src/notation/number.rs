//! Numeric and square-root notation with conservative literal boundaries.

use crate::dedup;

/// Recognize bare square roots only for an unsigned number followed by
/// a delimiter or the end of the statement. Leave compound operands alone.
pub(super) fn group_numeric_square_roots(text: &str) -> String {
    let mut grouped = String::with_capacity(text.len());
    let mut start = 0;
    for (name, _) in text.match_indices("sqrt") {
        let after_name = name + "sqrt".len();
        if text[..name].ends_with(identifier_character) {
            continue;
        }
        if let Some((integer, end)) = bare_sqrt_argument(&text[after_name..]) {
            grouped.push_str(&text[start..after_name]);
            grouped.push('(');
            grouped.push_str(integer);
            grouped.push(')');
            start = after_name + end;
        }
    }
    grouped.push_str(&text[start..]);
    grouped
}

fn bare_sqrt_argument(after_name: &str) -> Option<(&str, usize)> {
    let remaining = after_name.trim_start();
    if remaining.len() == after_name.len() {
        return None;
    }
    let tail = after_unsigned_number(remaining);
    let number = &remaining[..remaining.len() - tail.len()];
    (!number.is_empty() && ends_bare_sqrt_argument(tail.trim_start()))
        .then_some((number, after_name.len() - tail.len()))
}

fn after_unsigned_number(text: &str) -> &str {
    let after_whole = text.trim_start_matches(|ch: char| ch.is_ascii_digit());
    if after_whole.len() == text.len() {
        return text;
    }
    after_whole
        .strip_prefix('.')
        .filter(|fraction| fraction.starts_with(|ch: char| ch.is_ascii_digit()))
        .map_or(after_whole, |fraction| {
            fraction.trim_start_matches(|ch: char| ch.is_ascii_digit())
        })
}

fn ends_bare_sqrt_argument(tail: &str) -> bool {
    match tail.chars().next() {
        Some('.') => !tail[1..]
            .trim_start()
            .starts_with(|ch: char| ch.is_ascii_digit()),
        Some(',') => !tail[1..].starts_with(|ch: char| ch.is_ascii_digit()),
        Some(ch) => ")]};!?".contains(ch),
        None => true,
    }
}

pub(super) fn identifier_character(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Fold a zero fraction only on a complete ASCII decimal literal. Preserve
/// identifier suffixes, exponents, and dotted sequences such as 1.0.2.
pub(super) fn canonicalize_whole_decimals(text: &str) -> String {
    let mut canonical = String::with_capacity(text.len());
    let mut start = 0;
    for (point, _) in text.match_indices('.') {
        if let Some(end) = zero_fraction_end(text, point) {
            canonical.push_str(&text[start..point]);
            start = end;
        }
    }
    canonical.push_str(&text[start..]);
    canonical
}

fn zero_fraction_end(text: &str, point: usize) -> Option<usize> {
    let whole_prefix = text[..point].trim_end_matches(|ch: char| ch.is_ascii_digit());
    if whole_prefix.len() == point || whole_prefix.ends_with(continues_numeric_word) {
        return None;
    }
    let fraction = Fraction::parse(&text[point + 1..])?;
    fraction.zero_literal_end(text.len())
}

struct Fraction<'a> {
    digits: &'a str,
    tail: &'a str,
}

impl<'a> Fraction<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let tail = text.trim_start_matches(|ch: char| ch.is_ascii_digit());
        let digits = &text[..text.len() - tail.len()];
        (!digits.is_empty()).then_some(Self { digits, tail })
    }

    fn zero_literal_end(&self, source_len: usize) -> Option<usize> {
        let is_zero = self.digits.bytes().all(|ch| ch == b'0');
        (is_zero && ends_decimal_literal(self.tail)).then_some(source_len - self.tail.len())
    }
}

fn continues_numeric_word(ch: char) -> bool {
    ch == '.' || identifier_character(ch)
}

fn ends_decimal_literal(tail: &str) -> bool {
    if let Some(after_period) = tail.strip_prefix('.') {
        return after_period
            .chars()
            .next()
            .is_none_or(|ch| !identifier_character(ch) && ch != '.');
    }
    !tail.starts_with(identifier_character)
}

pub(super) fn ends_with_numeric_factor(before: &str) -> bool {
    let prefix = before.trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '.');
    !prefix.ends_with(identifier_character) && dedup::is_unsigned_number(&before[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups_only_clear_bare_numeric_roots() {
        assert_eq!(
            group_numeric_square_roots("Use sqrt 2.25."),
            "Use sqrt(2.25)."
        );
        assert_eq!(
            group_numeric_square_roots("Use varsqrt 5,4."),
            "Use varsqrt 5,4."
        );
        assert_eq!(
            group_numeric_square_roots("Use sqrt 5 . 6."),
            "Use sqrt 5 . 6."
        );
    }
}

#[cfg(test)]
#[test]
fn folds_only_complete_whole_decimals() {
    assert_eq!(
        canonicalize_whole_decimals("1.0 + -4.00, f4.0; 1.0.2 1.0e2 1.01 1.0_x"),
        "1 + -4, f4.0; 1.0.2 1.0e2 1.01 1.0_x"
    );
}
