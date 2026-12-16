//! A side-by-side line diff of two host blocks, as the Combine dialog
//! shows a conflict: equal lines on one row, every run of differing lines
//! a chunk whose earlier lines, later lines or both go into the merged
//! block.
//!
//! Lines compare after trimming, collapsing runs of whitespace and
//! lowercasing the first word, so `HostName x` and `    hostname  x` are
//! equal; an equal row keeps the earlier line's text.

use std::ops::Range;

/// Which side of a chunk goes into the merged block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Take {
    /// The earlier block's lines.
    Earlier,
    /// The later block's lines.
    Later,
    /// The earlier lines, then the later lines.
    Both,
}

/// How a row of the diff differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// Both sides hold the same line.
    Equal,
    /// Both sides hold a line, and the lines differ.
    Changed,
    /// Only the earlier side holds a line.
    EarlierOnly,
    /// Only the later side holds a line.
    LaterOnly,
}

/// One row of the side-by-side view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    /// The earlier block's line, if this row has one.
    pub earlier: Option<String>,
    /// The later block's line, if this row has one.
    pub later: Option<String>,
    /// How the row differs.
    pub kind: RowKind,
    /// The chunk the row belongs to; `None` for an equal row.
    pub chunk: Option<usize>,
    /// For a changed row, the bytes of each line that differ (between the
    /// common prefix and the common suffix).
    pub spans: Option<(Range<usize>, Range<usize>)>,
}

/// The diff of two blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDiff {
    /// The rows, top to bottom.
    pub rows: Vec<DiffRow>,
    /// The number of chunks.
    pub chunks: usize,
}

fn norm(line: &str) -> String {
    let mut words = line.split_whitespace();
    let mut out = words
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    for w in words {
        out.push(' ');
        out.push_str(w);
    }
    out
}

/// The differing bytes of `a` and `b`: what lies between their common
/// prefix and common suffix, on character boundaries.
fn spans(a: &str, b: &str) -> (Range<usize>, Range<usize>) {
    let pre = a
        .char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((i, _), _)| i);
    let pre = (0..=pre)
        .rev()
        .find(|&i| a.is_char_boundary(i) && b.is_char_boundary(i))
        .unwrap_or(0);
    let (ra, rb) = (&a[pre..], &b[pre..]);
    let suf = ra
        .chars()
        .rev()
        .zip(rb.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum::<usize>();
    (pre..a.len() - suf, pre..b.len() - suf)
}

impl BlockDiff {
    /// Diffs `earlier` against `later`, line by line (longest common
    /// subsequence).
    pub fn new(earlier: &str, later: &str) -> BlockDiff {
        let a: Vec<&str> = earlier.lines().collect();
        let b: Vec<&str> = later.lines().collect();
        let na: Vec<String> = a.iter().map(|l| norm(l)).collect();
        let nb: Vec<String> = b.iter().map(|l| norm(l)).collect();
        let (n, m) = (a.len(), b.len());
        let mut lcs = vec![vec![0usize; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if na[i] == nb[j] {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        let mut rows = Vec::new();
        let mut chunks = 0;
        let (mut i, mut j) = (0, 0);
        let mut pending: (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
        let mut flush = |pending: &mut (Vec<&str>, Vec<&str>), rows: &mut Vec<DiffRow>| {
            if pending.0.is_empty() && pending.1.is_empty() {
                return;
            }
            let chunk = chunks;
            chunks += 1;
            let (left, right) = std::mem::take(pending);
            for k in 0..left.len().max(right.len()) {
                let (l, r) = (left.get(k), right.get(k));
                let kind = match (l, r) {
                    (Some(_), Some(_)) => RowKind::Changed,
                    (Some(_), None) => RowKind::EarlierOnly,
                    _ => RowKind::LaterOnly,
                };
                rows.push(DiffRow {
                    earlier: l.map(|s| s.to_string()),
                    later: r.map(|s| s.to_string()),
                    kind,
                    chunk: Some(chunk),
                    spans: l.zip(r).map(|(l, r)| spans(l, r)),
                });
            }
        };
        while i < n || j < m {
            if i < n && j < m && na[i] == nb[j] {
                flush(&mut pending, &mut rows);
                rows.push(DiffRow {
                    earlier: Some(a[i].to_string()),
                    later: Some(b[j].to_string()),
                    kind: RowKind::Equal,
                    chunk: None,
                    spans: None,
                });
                i += 1;
                j += 1;
            } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
                pending.1.push(b[j]);
                j += 1;
            } else {
                pending.0.push(a[i]);
                i += 1;
            }
        }
        flush(&mut pending, &mut rows);
        BlockDiff { rows, chunks }
    }

    /// The merged block: every equal line as the earlier block has it,
    /// and each chunk's lines from the side `takes` names (`Earlier` for a
    /// chunk past its end).
    pub fn compose(&self, takes: &[Take]) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < self.rows.len() {
            let row = &self.rows[i];
            let Some(c) = row.chunk else {
                out.push_str(row.earlier.as_deref().unwrap_or_default());
                out.push('\n');
                i += 1;
                continue;
            };
            let end = self.rows[i..]
                .iter()
                .position(|r| r.chunk != Some(c))
                .map_or(self.rows.len(), |k| i + k);
            let take = takes.get(c).copied().unwrap_or(Take::Earlier);
            let rows = &self.rows[i..end];
            if matches!(take, Take::Earlier | Take::Both) {
                for l in rows.iter().filter_map(|r| r.earlier.as_deref()) {
                    out.push_str(l);
                    out.push('\n');
                }
            }
            if matches!(take, Take::Later | Take::Both) {
                for l in rows.iter().filter_map(|r| r.later.as_deref()) {
                    out.push_str(l);
                    out.push('\n');
                }
            }
            i = end;
        }
        out
    }

    /// True when `take` keeps the line `earlier` (`true`) or `later`
    /// (`false`) side of a chunk row.
    pub fn keeps(take: Take, earlier: bool) -> bool {
        match take {
            Take::Both => true,
            Take::Earlier => earlier,
            Take::Later => !earlier,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EARLIER: &str = "# privateKeyLocation: keepassxc\nHost P62\n    hostname 192.0.2.62\n    user travis\n    identityfile \"~/.ssh/to_production.pub\"\n    identitiesonly yes\n";
    const LATER: &str = "Host P62\n    HostName 192.0.2.62\n    user travis\n    identityfile \"~/.ssh/to_generic.pub\"\n    identitiesonly yes\n";

    // TESTMASTER: id=cmbdiff-1 tier=? parallel=yes
    #[test]
    fn cmbdiff_1_rows_align_and_chunks_split() {
        let d = BlockDiff::new(EARLIER, LATER);
        let kinds: Vec<(RowKind, Option<usize>)> =
            d.rows.iter().map(|r| (r.kind, r.chunk)).collect();
        assert_eq!(
            kinds,
            vec![
                (RowKind::EarlierOnly, Some(0)),
                (RowKind::Equal, None),
                (RowKind::Equal, None),
                (RowKind::Equal, None),
                (RowKind::Changed, Some(1)),
                (RowKind::Equal, None),
            ]
        );
        assert_eq!(d.chunks, 2);
        let row = &d.rows[4];
        let (a, b) = row.spans.clone().unwrap();
        assert_eq!(&row.earlier.as_deref().unwrap()[a], "production");
        assert_eq!(&row.later.as_deref().unwrap()[b], "generic");
    }

    // TESTMASTER: id=cmbdiff-2 tier=? parallel=yes
    #[test]
    fn cmbdiff_2_compose_takes_each_chunk_from_its_side() {
        let d = BlockDiff::new(EARLIER, LATER);
        assert_eq!(d.compose(&[Take::Earlier, Take::Earlier]), EARLIER);
        assert_eq!(
            d.compose(&[Take::Earlier, Take::Later]),
            "# privateKeyLocation: keepassxc\nHost P62\n    hostname 192.0.2.62\n    user travis\n    identityfile \"~/.ssh/to_generic.pub\"\n    identitiesonly yes\n"
        );
        assert_eq!(
            d.compose(&[Take::Later, Take::Both]),
            "Host P62\n    hostname 192.0.2.62\n    user travis\n    identityfile \"~/.ssh/to_production.pub\"\n    identityfile \"~/.ssh/to_generic.pub\"\n    identitiesonly yes\n"
        );
        let same = BlockDiff::new(LATER, LATER);
        assert_eq!(same.chunks, 0);
        assert_eq!(same.compose(&[]), LATER);
    }

    // TESTMASTER: id=cmbdiff-3 tier=? parallel=yes
    #[test]
    fn cmbdiff_3_spans_stay_on_character_boundaries() {
        let (a, b) = spans("naïve x", "naïf x");
        assert_eq!((&"naïve x"[a], &"naïf x"[b]), ("ve", "f"));
        let (a, b) = spans("abc", "abc d");
        assert_eq!((a, b), (3..3, 3..5));
    }
}
