//! Content matching: find the commented lines (with their surroundings) in a
//! newer version of a file.
//!
//! The **needle** is the anchor's `before` context, commented lines and
//! `after` context, in order. Each item scores against a target line with
//! [`similarity`]: commented lines may match fuzzily, context lines only
//! exactly or ignoring whitespace.
//!
//! 1. **Candidates.** Every target line whose whitespace-free text equals an
//!    informative needle line proposes a start position for the commented
//!    lines (its position minus the item's offset in the needle), plus the
//!    expected position itself. They are visited nearest-first and capped at
//!    [`MAX_CANDIDATES`].
//! 2. **Alignment.** Around each candidate, a window of the target is aligned
//!    with the whole needle by dynamic programming: order-preserving, needle
//!    lines may stay unmatched (deleted), target lines may be skipped between
//!    matches at a cost ([`GAP`]) (inserted). The objective is
//!    lexicographic: first the content score (commented lines weigh
//!    [`LINE_WEIGHT`], context lines [`CONTEXT_WEIGHT`], times similarity,
//!    minus gaps), then the smallest total distance of the matched commented
//!    lines from where they were expected.
//! 3. **Choice.** Alignments that match no commented line, score below
//!    [`MIN_CONFIDENCE`], or rest only on uninformative commented lines (blank,
//!    `}`) without at least half their context are dropped. The best of the
//!    rest wins by content score, then distance, then the lower start line.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::similarity::{EXACT, Line, WHITESPACE, similarity};
use crate::view::SideText;

/// Weight of a commented line's similarity.
const LINE_WEIGHT: i64 = 4;
/// Weight of a context line's similarity.
const CONTEXT_WEIGHT: i64 = 1;
/// Cost of each target line skipped between two matched needle lines.
const GAP: i64 = 150;
/// Most candidate positions examined per anchor (nearest first).
const MAX_CANDIDATES: usize = 256;
/// Extra target lines around a candidate window: the number of commented
/// lines, clamped to this range.
const SLACK: (usize, usize) = (3, 20);
/// Below this confidence (percent), a match is not a suggestion.
pub(crate) const MIN_CONFIDENCE: u32 = 40;
/// Probable matches never claim certainty.
const MAX_PROBABLE_CONFIDENCE: u32 = 99;
/// Confidence lost per target line inside the match that is not one of the
/// anchor's lines (inserted or replaced).
const EXTRA_LINE_PENALTY: u32 = 2;
/// Content score and distance combined into one key: content dominates.
const DISTANCE_BITS: u32 = 32;
/// Distance counted per matched line at most, so that the summed distance
/// stays below `2^DISTANCE_BITS` for any realistic range.
const MAX_LINE_DISTANCE: i64 = 1 << 20;

/// The file to search: one side of a file in the new revision.
pub(crate) struct Target<'a> {
    pub text: SideText<'a>,
    prepared: Vec<Vec<Line<'a>>>,
    /// Whitespace-free text of informative lines → their line numbers.
    index: HashMap<String, Vec<u32>>,
}

impl<'a> Target<'a> {
    pub fn new(text: SideText<'a>) -> Self {
        let mut index: HashMap<String, Vec<u32>> = HashMap::new();
        let prepared = text
            .segments
            .iter()
            .map(|seg| {
                seg.lines
                    .iter()
                    .enumerate()
                    .map(|(i, text)| {
                        let line = Line::new(text);
                        if line.informative {
                            index
                                .entry(line.stripped.clone())
                                .or_default()
                                .push(seg.first + i as u32);
                        }
                        line
                    })
                    .collect()
            })
            .collect();
        Target {
            text,
            prepared,
            index,
        }
    }
}

/// What is being looked for.
pub(crate) struct Needle<'n> {
    items: Vec<Item<'n>>,
    before: usize,
    lines: usize,
    after: usize,
}

struct Item<'n> {
    line: Line<'n>,
    commented: bool,
}

impl<'n> Needle<'n> {
    pub fn new(before: &'n [String], lines: &'n [String], after: &'n [String]) -> Self {
        let item = |commented: bool| {
            move |text: &'n String| Item {
                line: Line::new(text),
                commented,
            }
        };
        let items = before
            .iter()
            .map(item(false))
            .chain(lines.iter().map(item(true)))
            .chain(after.iter().map(item(false)))
            .collect();
        Needle {
            items,
            before: before.len(),
            lines: lines.len(),
            after: after.len(),
        }
    }

    /// Position of item `k` relative to the first commented line.
    fn offset(&self, k: usize) -> i64 {
        k as i64 - self.before as i64
    }
}

/// The chosen match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// First and last target line matched by a commented line.
    pub start: u32,
    pub end: u32,
    /// Commented lines matched, of `total`.
    pub found: usize,
    pub total: usize,
    pub confidence: u8,
    /// Every needle line matched exactly, on consecutive target lines.
    pub exact_window: bool,
    /// Some commented line matched only ignoring whitespace.
    pub whitespace: bool,
    /// Some commented line matched only fuzzily.
    pub edited: bool,
    /// Matches with the same content score as the chosen one (including it).
    pub ties: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Start,
    Match,
    SkipNeedle,
    SkipTarget,
}

#[derive(Clone, Debug)]
struct Scored {
    /// Lexicographic key: content score, then (negated) distance.
    key: i64,
    content: i64,
    start: u32,
    end: u32,
    found: usize,
    line_sum: u32,
    context_sum: u32,
    extra: u32,
    exact_window: bool,
    whitespace: bool,
    edited: bool,
    informative_found: bool,
}

type Memo = HashMap<(usize, u32), u32>;

/// Find the needle in the target; `expected` is where its first commented
/// line would be if nothing moved.
pub(crate) fn find(needle: &Needle<'_>, target: &Target<'_>, expected: i64) -> Option<Found> {
    if needle.lines == 0 {
        return None;
    }
    let slack = needle.lines.clamp(SLACK.0, SLACK.1) as i64;
    let mut memo = Memo::new();
    let mut results: BTreeMap<(u32, u32), Scored> = BTreeMap::new();
    for p in candidates(needle, target, expected) {
        let lo = p - needle.before as i64 - slack;
        let hi = p + (needle.lines + needle.after) as i64 - 1 + slack;
        for (s, seg) in target.text.segments.iter().enumerate() {
            let first = lo.max(i64::from(seg.first));
            let last = hi.min(i64::from(seg.first) + seg.lines.len() as i64 - 1);
            if first > last {
                continue;
            }
            let window = (s, first as u32, last as u32);
            let Some(scored) = align(needle, target, window, expected, &mut memo) else {
                continue;
            };
            let slot = results
                .entry((scored.start, scored.end))
                .or_insert_with(|| scored.clone());
            if scored.key > slot.key {
                *slot = scored;
            }
        }
    }
    let accepted: Vec<&Scored> = results.values().filter(|s| accepted(needle, s)).collect();
    let best = accepted
        .iter()
        .copied()
        .max_by(|a, b| a.key.cmp(&b.key).then(b.start.cmp(&a.start)))?;
    let ties = accepted
        .iter()
        .filter(|s| s.content == best.content)
        .count();
    Some(Found {
        start: best.start,
        end: best.end,
        found: best.found,
        total: needle.lines,
        confidence: confidence(needle, best) as u8,
        exact_window: best.exact_window,
        whitespace: best.whitespace,
        edited: best.edited,
        ties,
    })
}

/// Candidate start lines, nearest to `expected` first (then lower first).
fn candidates(needle: &Needle<'_>, target: &Target<'_>, expected: i64) -> Vec<i64> {
    let mut starts = BTreeSet::from([expected]);
    for (k, item) in needle.items.iter().enumerate() {
        if !item.line.informative {
            continue;
        }
        if let Some(lines) = target.index.get(&item.line.stripped) {
            starts.extend(lines.iter().map(|&n| i64::from(n) - needle.offset(k)));
        }
    }
    let mut starts: Vec<i64> = starts.into_iter().collect();
    starts.sort_by_key(|p| ((p - expected).abs(), *p));
    starts.truncate(MAX_CANDIDATES);
    starts
}

/// Align the whole needle against target lines `first..=last` of segment `s`.
fn align(
    needle: &Needle<'_>,
    target: &Target<'_>,
    (s, first, last): (usize, u32, u32),
    expected: i64,
    memo: &mut Memo,
) -> Option<Scored> {
    let seg_first = target.text.segments[s].first;
    let lines = &target.prepared[s];
    let width = (last - first + 1) as usize + 1;
    let m = needle.items.len();
    let mut key = vec![0i64; (m + 1) * width];
    let mut step = vec![Step::Start; (m + 1) * width];
    let mut sims = vec![0u32; (m + 1) * width];
    for k in 1..=m {
        let item = &needle.items[k - 1];
        let weight = if item.commented {
            LINE_WEIGHT
        } else {
            CONTEXT_WEIGHT
        };
        let row = k * width;
        let up = (k - 1) * width;
        key[row] = key[up];
        step[row] = Step::SkipNeedle;
        for j in 1..width {
            let n = first + j as u32 - 1;
            let sim = *memo.entry((k - 1, n)).or_insert_with(|| {
                similarity(&item.line, &lines[(n - seg_first) as usize], item.commented)
            });
            let mut best = key[up + j];
            let mut how = Step::SkipNeedle;
            if sim > 0 {
                let mut value = key[up + j - 1] + ((weight * i64::from(sim)) << DISTANCE_BITS);
                if item.commented {
                    value -= (i64::from(n) - (expected + needle.offset(k - 1)))
                        .abs()
                        .min(MAX_LINE_DISTANCE);
                }
                if value >= best {
                    best = value;
                    how = Step::Match;
                }
            }
            let skip = key[row + j - 1] - (GAP << DISTANCE_BITS);
            if skip > best {
                best = skip;
                how = Step::SkipTarget;
            }
            key[row + j] = best;
            step[row + j] = how;
            sims[row + j] = sim;
        }
    }
    let end_row = m * width;
    let mut j = 0;
    for jj in 1..width {
        if key[end_row + jj] > key[end_row + j] {
            j = jj;
        }
    }
    let total = key[end_row + j];
    let mut pairs: Vec<(usize, u32, u32)> = Vec::new();
    let mut k = m;
    while k > 0 {
        match step[k * width + j] {
            Step::Match => {
                pairs.push((k - 1, first + j as u32 - 1, sims[k * width + j]));
                k -= 1;
                j -= 1;
            }
            Step::SkipNeedle => k -= 1,
            Step::SkipTarget => j -= 1,
            Step::Start => break,
        }
    }
    pairs.reverse();
    score(needle, &pairs, total)
}

fn score(needle: &Needle<'_>, pairs: &[(usize, u32, u32)], key: i64) -> Option<Scored> {
    let commented: Vec<&(usize, u32, u32)> = pairs
        .iter()
        .filter(|(k, _, _)| needle.items[*k].commented)
        .collect();
    let (&&(_, start, _), &&(_, end, _)) = (commented.first()?, commented.last()?);
    let line_sum = commented.iter().map(|(_, _, sim)| sim).sum();
    let context_sum = pairs
        .iter()
        .filter(|(k, _, _)| !needle.items[*k].commented)
        .map(|(_, _, sim)| sim)
        .sum();
    let (first, last) = (pairs[0].1, pairs[pairs.len() - 1].1);
    let extra = (last - first + 1) - pairs.len() as u32;
    // key = content · 2^DISTANCE_BITS − distance, with 0 ≤ distance < 2^DISTANCE_BITS.
    let content =
        key.div_euclid(1 << DISTANCE_BITS) + i64::from(key.rem_euclid(1 << DISTANCE_BITS) != 0);
    Some(Scored {
        key,
        content,
        start,
        end,
        found: commented.len(),
        line_sum,
        context_sum,
        extra,
        exact_window: pairs.len() == needle.items.len()
            && extra == 0
            && pairs.iter().all(|(_, _, sim)| *sim == EXACT),
        whitespace: commented.iter().any(|(_, _, sim)| *sim == WHITESPACE),
        edited: commented.iter().any(|(_, _, sim)| *sim < WHITESPACE),
        informative_found: commented
            .iter()
            .any(|(k, _, _)| needle.items[*k].line.informative),
    })
}

/// Per mille of the context found (all of it when there is none).
fn context_part(needle: &Needle<'_>, s: &Scored) -> u32 {
    let context = (needle.before + needle.after) as u32;
    s.context_sum.checked_div(context).unwrap_or(EXACT)
}

/// Percent: three quarters for the commented lines, one quarter for the
/// context, less [`EXTRA_LINE_PENALTY`] per extra line, at most
/// [`MAX_PROBABLE_CONFIDENCE`].
fn confidence(needle: &Needle<'_>, s: &Scored) -> u32 {
    let line_part = s.line_sum / needle.lines as u32;
    let raw = (75 * line_part + 25 * context_part(needle, s)) / 1000;
    raw.saturating_sub(EXTRA_LINE_PENALTY * s.extra)
        .min(MAX_PROBABLE_CONFIDENCE)
}

fn accepted(needle: &Needle<'_>, s: &Scored) -> bool {
    confidence(needle, s) >= MIN_CONFIDENCE
        && (s.informative_found || context_part(needle, s) >= EXACT / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| (*s).to_owned()).collect()
    }

    fn find_in(
        file: &[&str],
        before: &[&str],
        lines: &[&str],
        after: &[&str],
        expected: i64,
    ) -> Option<Found> {
        let file = strings(file);
        let (before, lines, after) = (strings(before), strings(lines), strings(after));
        let target = Target::new(SideText::full(&file));
        find(&Needle::new(&before, &lines, &after), &target, expected)
    }

    #[test]
    fn finds_shifted_lines_exactly() {
        let found = find_in(
            &["x", "a", "b", "fn call()", "c", "d"],
            &["a", "b"],
            &["fn call()"],
            &["c", "d"],
            2,
        )
        .unwrap();
        assert_eq!((found.start, found.end), (4, 4));
        assert!(found.exact_window);
        assert_eq!(found.ties, 1);
    }

    #[test]
    fn nearest_of_identical_copies_wins() {
        let file: Vec<String> = (0..30)
            .map(|i| {
                if i % 10 == 5 {
                    "retry(conn)".to_owned()
                } else {
                    format!("filler {i}")
                }
            })
            .collect();
        let refs: Vec<&str> = file.iter().map(String::as_str).collect();
        // Copies at lines 6, 16 and 26; no context, so all tie on content.
        for (expected, want) in [(1, 6), (12, 16), (21, 16), (22, 26), (40, 26)] {
            let found = find_in(&refs, &[], &["retry(conn)"], &[], expected).unwrap();
            assert_eq!(found.start, want, "expected {expected}");
            assert_eq!(found.ties, 3);
        }
    }

    #[test]
    fn partially_surviving_range() {
        let found = find_in(
            &["p", "alpha one", "gamma three", "q"],
            &["p"],
            &["alpha one", "beta two", "gamma three"],
            &["q"],
            2,
        )
        .unwrap();
        assert_eq!(
            (found.start, found.end, found.found, found.total),
            (2, 3, 2, 3)
        );
        assert!(!found.exact_window);
    }

    #[test]
    fn gone_lines_are_not_found() {
        assert_eq!(
            find_in(&["p", "q", "r"], &["p"], &["deleted line here"], &["q"], 2),
            None
        );
    }

    #[test]
    fn uninformative_lines_need_their_context() {
        assert_eq!(
            find_in(&["x", "}", "y"], &["a", "b"], &["}"], &["c"], 2),
            None
        );
        let found = find_in(&["a", "b", "}", "c"], &["a", "b"], &["}"], &["c"], 2).unwrap();
        assert_eq!(found.start, 3);
    }
}
