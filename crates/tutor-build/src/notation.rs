//! Conservative notation normalization for individual problem statements.

use crate::dedup;

mod markup;
mod number;
use markup::strip_inline_math_formatting;
use number::group_numeric_square_roots;
use number::{canonicalize_whole_decimals, ends_with_numeric_factor, identifier_character};

/// Keep rescans bounded to a problem statement or a handwritten student prompt.
/// Tutor turns and metadata never enter the parser.
pub(crate) const MAX_STATEMENT_BYTES: usize = 4096;

#[derive(Clone, Copy)]
pub(crate) struct Statement<'a>(&'a str);

impl<'a> Statement<'a> {
    pub(crate) fn checked(text: &'a str) -> Option<Self> {
        (text.len() <= MAX_STATEMENT_BYTES).then_some(Self(text))
    }

    pub(crate) fn fingerprint(self) -> dedup::Fingerprint {
        let statement = strip_inline_math_formatting(&self.0.to_ascii_lowercase())
            .replace(r"\,", " ")
            .replace('\u{ff3b}', "[")
            .replace('\u{ff3d}', "]");
        let without_citation_brackets = separate_inline_citations(&statement);
        let folded: String = without_citation_brackets
            .chars()
            .map(dedup::fold_glyph)
            .collect();
        let grouped = normalize_group_delimiters(&group_numeric_square_roots(
            &canonicalize_whole_decimals(&folded),
        ));
        let grouped = canonicalize_grouped_radicals(&grouped);
        dedup::fingerprint_statement(&canonicalize_grouped_products(&grouped))
    }
}

fn canonicalize_grouped_products(grouped: &str) -> String {
    let mut canonical = String::with_capacity(grouped.len());
    let mut start = 0;
    for (offset, _) in grouped.match_indices('(') {
        let segment = &grouped[start..offset];
        let factor = GroupFactor::before_open(segment);
        let group = Group::after_open(&grouped[offset + 1..]);
        if let Some((factor, _)) = factor.zip(group.filter(|group| group.looks_mathematical())) {
            canonical.push_str(factor.0);
            canonical.push('*');
        } else {
            canonical.push_str(segment);
        }
        start = offset;
    }
    canonical.push_str(&grouped[start..]);
    canonical
}

struct GroupFactor<'a>(&'a str);

impl<'a> GroupFactor<'a> {
    fn before_open(segment: &'a str) -> Option<Self> {
        let left = segment.trim_end();
        let factor = left.strip_suffix('*').unwrap_or(left).trim_end();
        if segment[factor.len()..]
            .bytes()
            .filter(|&ch| ch == b'\n')
            .nth(1)
            .is_some()
        {
            return None;
        }
        (factor.ends_with(')') || ends_with_numeric_factor(factor)).then_some(Self(factor))
    }
}

fn canonicalize_grouped_radicals(text: &str) -> String {
    let mut canonical = String::with_capacity(text.len());
    let mut start = 0;
    for (offset, radical) in text.match_indices('√') {
        let end = offset + radical.len();
        if !text[..offset].ends_with(identifier_character) && has_grouped_radicand(&text[end..]) {
            canonical.push_str(&text[start..offset]);
            canonical.push_str("sqrt");
            start = end;
        }
    }
    canonical.push_str(&text[start..]);
    canonical
}

fn has_grouped_radicand(argument: &str) -> bool {
    argument
        .trim_start()
        .strip_prefix('(')
        .and_then(Group::after_open)
        .is_some_and(|group| group.looks_mathematical())
}

/// Recognize a separated numeric citation at the transition back to prose.
/// Keep the citation digits for similarity scoring. Attached brackets and
/// brackets adjacent to arithmetic retain their grouping semantics.
fn separate_inline_citations(statement: &str) -> String {
    let mut result = String::with_capacity(statement.len());
    let mut start = 0;
    for (open, _) in statement.match_indices('[') {
        if let Some(end) = inline_citation_end(statement, open) {
            result.push_str(&statement[start..open]);
            result.push_str(&statement[open + 1..end - 1]);
            start = end;
        }
    }
    result.push_str(&statement[start..]);
    result
}

fn inline_citation_end(statement: &str, open: usize) -> Option<usize> {
    if !statement[..open].ends_with(char::is_whitespace) {
        return None;
    }
    let (label, prose) = statement[open + 1..].split_once(']')?;
    let numeric_label = !label.is_empty() && label.bytes().all(|ch| ch.is_ascii_digit());
    if !numeric_label || !prose.starts_with(char::is_whitespace) {
        return None;
    }
    // A single letter could be an implicitly multiplied variable.
    let mut words = prose.split_whitespace();
    let prose_word = |word: &str| word.len() > 1 && word.bytes().all(|ch| ch.is_ascii_alphabetic());
    (words.next().is_some_and(prose_word) && words.next().is_some_and(prose_word))
        .then_some(open + label.len() + 2)
}

fn normalize_group_delimiters(statement: &str) -> String {
    statement
        .chars()
        .map(|ch| match ch {
            '[' | '{' | '\u{ff08}' | '\u{ff5b}' => '(',
            ']' | '}' | '\u{ff09}' | '\u{ff5d}' => ')',
            _ => ch,
        })
        .collect()
}

struct Group<'a>(&'a str);

impl<'a> Group<'a> {
    fn after_open(rest: &'a str) -> Option<Self> {
        matching_group_end(rest).map(|end| Self(rest[..end].trim()))
    }

    fn looks_mathematical(&self) -> bool {
        let atom = self
            .0
            .trim_matches(|ch: char| ch == '(' || ch == ')' || ch.is_whitespace());
        if dedup::is_scalar_atom(atom) {
            return true;
        }
        let separator = |ch: char| ch.is_whitespace() || "()+-*/^=.,'".contains(ch);
        let mut words = self.0.split(separator).filter(|word| !word.is_empty());
        self.0.contains(['+', '-', '*', '/', '^', '=', '('])
            && words.next().is_some_and(dedup::is_math_word)
            && words.all(dedup::is_math_word)
    }
}

fn matching_group_end(after_open: &str) -> Option<usize> {
    let mut depth = 0;
    after_open.char_indices().find_map(|(offset, ch)| match ch {
        '(' => {
            depth += 1;
            None
        }
        ')' if depth == 0 => Some(offset),
        ')' => {
            depth -= 1;
            None
        }
        _ => None,
    })
}
