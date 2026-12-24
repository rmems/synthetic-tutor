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
        let delimiter = Delimiter::read(&text.as_bytes()[start..]);
        let rest = &text[start + delimiter.width..];
        let can_open = delimiter.is_code()
            || (delimiter.width <= 2 && opens_emphasis(rest, plain.chars().next_back()));
        let end = can_open
            .then(|| delimiter.span_end(rest, ends_with_math_operand(plain)))
            .flatten();
        if let Some(end) = end {
            if delimiter.is_code() || nesting_left == 0 {
                plain.push_str(&rest[..end]);
            } else {
                append_inline_math(&rest[..end], plain, nesting_left - 1);
            }
            text = &rest[end + delimiter.width..];
        } else {
            plain.push_str(&text[start..start + delimiter.width]);
            text = rest;
        }
    }
    plain.push_str(text);
}

#[derive(Clone, Copy)]
struct Delimiter {
    byte: u8,
    width: usize,
}

impl Delimiter {
    fn read(bytes: &[u8]) -> Self {
        let byte = bytes[0];
        let width = bytes.iter().take_while(|&&ch| ch == byte).count();
        Self { byte, width }
    }

    fn is_code(self) -> bool {
        self.byte == b'\x60'
    }

    fn span_end(self, rest: &str, follows_operand: bool) -> Option<usize> {
        let content = if self.is_code() {
            rest.lines().next()?
        } else {
            paragraph(rest)
        };
        let needs_prose = self.width == 1 && !self.is_code() && follows_operand;
        self.closing_offsets(content).find(|&index| {
            !needs_prose || is_prose_span(&content[..index], &content[index + self.width..])
        })
    }

    fn closing_offsets(self, content: &str) -> impl Iterator<Item = usize> + '_ {
        content
            .match_indices(char::from(self.byte))
            .map(|(index, _)| index)
            .filter(move |&index| self.closes_at(content, index))
    }

    fn closes_at(self, content: &str, index: usize) -> bool {
        if index == 0 || content.as_bytes()[index - 1] == self.byte {
            return false;
        }
        let closing = Self::read(&content.as_bytes()[index..]);
        closing.width == self.width
            && (self.is_code() || closes_emphasis(content, index, self.width))
    }
}

fn paragraph(text: &str) -> &str {
    let len = text
        .split_inclusive('\n')
        .take_while(|line| !line.trim().is_empty())
        .map(str::len)
        .sum();
    &text[..len]
}

fn opens_emphasis(rest: &str, before: Option<char>) -> bool {
    let at_boundary = before.is_none_or(|ch| ch.is_whitespace() || "([{:;,".contains(ch));
    at_boundary && rest.chars().next().is_some_and(|ch| !ch.is_whitespace())
}

fn is_prose_span(span: &str, after_span: &str) -> bool {
    if matches!(span, "is" | "are" | "was" | "were" | "using") {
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

fn closes_emphasis(line: &str, index: usize, width: usize) -> bool {
    !line[..index].ends_with(char::is_whitespace)
        && line[index + width..]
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
