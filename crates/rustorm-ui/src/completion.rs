//! Keyword completion in the raw editor, on a buffer and a cursor given in
//! characters: the dimmed hint after the cursor, Space accepting it, and
//! Ctrl+Space swapping a yes/no or choice value. Each edit returns the
//! selection to set, as (start, end) character offsets.

use rustorm_core::{complete_line, swap_value};

/// The line holding character offset `at` of `text`, and `at`'s column in
/// it (characters).
pub fn line_at(text: &str, at: usize) -> (&str, usize) {
    let mut start = 0;
    let mut chars = 0;
    for line in text.split_inclusive('\n') {
        let n = line.chars().count();
        if at < chars + n || !line.ends_with('\n') {
            return (line.trim_end_matches('\n'), at - chars);
        }
        start += line.len();
        chars += n;
    }
    (&text[start..], at - chars)
}

/// Replaces characters `range` of `text` with `with`.
pub fn replace_chars(text: &mut String, range: std::ops::Range<usize>, with: &str) {
    let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(b, _)| b);
    let (a, b) = (byte(range.start), byte(range.end));
    text.replace_range(a..b, with);
}

/// The hint to show dimmed after the cursor at `at`: the rest of the
/// keyword, or ` → Keyword`; `None` when the line has no completion.
pub fn ghost(text: &str, at: usize) -> Option<String> {
    let (line, col) = line_at(text, at);
    complete_line(line, col).map(|c| c.ghost(line))
}

/// Space at `at`: replaces the line's first word with its keyword, a space
/// and the premade value, and returns the selection (the premade value, or
/// the cursor after the space). `None`, changing nothing, when the line
/// has no completion.
pub fn accept(text: &mut String, at: usize) -> Option<(usize, usize)> {
    let (line, col) = line_at(text, at);
    let line = line.to_string();
    let completion = complete_line(&line, col)?;
    let line_start = at - col;
    let accepted = completion.accept(&line);
    let line_len = line.chars().count();
    replace_chars(text, line_start..line_start + line_len, &accepted.line);
    Some(match accepted.select {
        Some(r) => (line_start + r.start, line_start + r.end),
        None => (line_start + accepted.cursor, line_start + accepted.cursor),
    })
}

/// Ctrl+Space at `at`: swaps the yes/no or choice value under the cursor
/// for the next one and returns it selected. `None`, changing nothing,
/// when there is no value to swap.
pub fn swap(text: &mut String, at: usize) -> Option<(usize, usize)> {
    let (line, col) = line_at(text, at);
    let line_start = at - col;
    let (value, next) = swap_value(line, col)?;
    let start = line_start + value.start;
    replace_chars(text, start..line_start + value.end, next);
    Some((start, start + next.chars().count()))
}
