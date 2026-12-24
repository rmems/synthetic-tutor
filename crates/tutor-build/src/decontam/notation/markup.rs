//! Unwrap supported Markdown spans before math normalization.

use super::number::ends_with_numeric_factor;
use crate::dedup;

/// Unwrap paired inline Markdown spans before checking mathematical adjacency.
/// Unpaired markers and asterisks between operands stay in the input.
pub(super) fn strip_inline_math_formatting(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    append_inline_math(text, &mut plain, 8);
    plain
}

fn append_inline_math(mut text: &str, plain: &mut String, nesting_left: u8) {
    while let Some(start) = text.find(['*', '_', '\u{60}']) {
        plain.push_str(&text[..start]);
        let marker = text.as_bytes()[start];
        let run = marker_run(&text.as_bytes()[start..], marker);
        let rest = &text[start + run..];
        if let Some(end) = inline_span_end(rest, marker, run, plain) {
            append_inline_span(&rest[..end], plain, marker, nesting_left);
            text = &rest[end + run..];
        } else {
            plain.push_str(&text[start..start + run]);
            text = rest;
        }
    }
    plain.push_str(text);
}

fn append_inline_span(span: &str, plain: &mut String, marker: u8, nesting_left: u8) {
    if marker == b'`' || nesting_left == 0 {
        plain.push_str(span);
    } else {
        append_inline_math(span, plain, nesting_left - 1);
    }
}

fn marker_run(bytes: &[u8], marker: u8) -> usize {
    bytes.iter().take_while(|&&ch| ch == marker).count()
}

fn inline_span_end(rest: &str, marker: u8, run: usize, before: &str) -> Option<usize> {
    // Asterisks open emphasis at a boundary and touch the first character.
    if marker != b'`' && !opens_emphasis(rest, run, before) {
        return None;
    }
    let line = rest.lines().next()?;
    let follows_operand = run == 1 && marker != b'`' && ends_with_math_operand(before);
    closing_marker_offsets(line, marker, run)
        .find(|&index| !follows_operand || is_prose_span(&line[..index], &line[index + run..]))
}

fn closing_marker_offsets(line: &str, marker: u8, run: usize) -> impl Iterator<Item = usize> + '_ {
    line.match_indices(char::from(marker))
        .filter(move |&(index, _)| index > 0 && line.as_bytes()[index - 1] != marker)
        .map(|(index, _)| index)
        .filter(move |&index| {
            marker_run(&line.as_bytes()[index..], marker) == run
                && closes_inline_span(line, index, marker, run)
        })
}

fn opens_emphasis(rest: &str, run: usize, before: &str) -> bool {
    let at_boundary = before
        .chars()
        .next_back()
        .is_none_or(|ch| ch.is_whitespace() || "([{:;,".contains(ch));
    let touches_content = rest.chars().next().is_some_and(|ch| !ch.is_whitespace());
    run <= 2 && at_boundary && touches_content
}

fn is_prose_span(span: &str, after_span: &str) -> bool {
    if matches!(span, "is" | "are" | "was" | "were") {
        let word = after_span.trim_start_matches(char::is_whitespace);
        return word.len() < after_span.len() && starts_prose_word(word);
    }
    span.split_ascii_whitespace()
        .filter(|word| word.len() > 1 && word.bytes().all(|ch| ch.is_ascii_alphabetic()))
        .filter(|word| !dedup::is_standard_function(word))
        .nth(1)
        .is_some()
}

fn starts_prose_word(text: &str) -> bool {
    let word = text.split_ascii_whitespace().next().unwrap_or("");
    let word = word.trim_end_matches(|ch| ".,;:!?)".contains(ch));
    word.len() > 1
        && word.bytes().all(|ch| ch.is_ascii_alphabetic())
        && !dedup::is_standard_function(word)
}

fn ends_with_math_operand(before: &str) -> bool {
    let before = before.trim_end();
    let last_word = before.rsplit(|ch: char| !ch.is_ascii_alphanumeric()).next();
    before.ends_with([')', ']', '}'])
        || last_word.is_some_and(dedup::is_scalar_atom)
        || ends_with_numeric_factor(before.trim_end())
}

fn closes_inline_span(line: &str, index: usize, marker: u8, run: usize) -> bool {
    if marker == b'`' {
        return true;
    }
    !line[..index].ends_with(char::is_whitespace)
        && line[index + run..]
            .chars()
            .next()
            .is_none_or(|ch| ch.is_whitespace() || "()[]{}.,;:!?^*/+-".contains(ch))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_code_span_contents_literal() {
        assert_eq!(
            strip_inline_math_formatting("__Use \u{60}*x*\u{60}.__"),
            "Use *x*."
        );
    }
}

#[cfg(test)]
#[test]
fn preserves_multiplication_around_words_and_variables() {
    assert_eq!(strip_inline_math_formatting("2 *x* 4"), "2 *x* 4");
    assert_eq!(strip_inline_math_formatting("2 *is* 4"), "2 *is* 4");
}
