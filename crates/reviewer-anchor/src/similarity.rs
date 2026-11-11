//! Line similarity, as integer points so that comparisons and tie-breaks are
//! exact.

/// Identical lines.
pub(crate) const EXACT: u32 = 1000;
/// Lines equal once all whitespace is removed.
pub(crate) const WHITESPACE: u32 = 900;
/// The best a fuzzy match can score (at 100% character similarity, which
/// only happens for whitespace-equal lines anyway).
const FUZZY_MAX: u32 = 850;
/// Fuzzy matches below this character similarity (per mille) do not count.
const FUZZY_MIN_RATIO: u32 = 600;
/// Lines longer than this (without whitespace) only match exactly or
/// whitespace-insensitively, which bounds the cost of fuzzy matching.
const FUZZY_MAX_CHARS: usize = 400;

/// A line prepared for comparison.
#[derive(Clone, Debug)]
pub(crate) struct Line<'a> {
    pub text: &'a str,
    /// The line with every whitespace character removed.
    pub stripped: String,
    /// Carries enough content to locate it on its own: at least two
    /// alphanumeric characters (so not a blank line, `}` or `});`).
    pub informative: bool,
}

impl<'a> Line<'a> {
    pub fn new(text: &'a str) -> Self {
        let stripped = strip_whitespace(text);
        let informative = stripped.chars().filter(|c| c.is_alphanumeric()).count() >= 2;
        Line {
            text,
            stripped,
            informative,
        }
    }
}

pub(crate) fn strip_whitespace(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Similarity of two lines in points: [`EXACT`], [`WHITESPACE`], a fuzzy
/// score below both (only when `fuzzy` and both lines are informative), or 0.
///
/// The fuzzy score is the character similarity of the whitespace-free lines,
/// `2 * LCS / (len_a + len_b)`, scaled to at most 850 points; anything below
/// 60% similarity scores 0.
pub(crate) fn similarity(a: &Line<'_>, b: &Line<'_>, fuzzy: bool) -> u32 {
    if a.text == b.text {
        return EXACT;
    }
    if a.stripped == b.stripped {
        return WHITESPACE;
    }
    if !fuzzy || !a.informative || !b.informative {
        return 0;
    }
    let (x, y): (Vec<char>, Vec<char>) =
        (a.stripped.chars().collect(), b.stripped.chars().collect());
    if x.len() > FUZZY_MAX_CHARS || y.len() > FUZZY_MAX_CHARS {
        return 0;
    }
    let total = (x.len() + y.len()) as u32;
    // Even a perfect LCS (the shorter line) cannot reach the threshold.
    if 2000 * x.len().min(y.len()) as u32 / total < FUZZY_MIN_RATIO {
        return 0;
    }
    let ratio = 2000 * lcs_len(&x, &y) as u32 / total;
    if ratio < FUZZY_MIN_RATIO {
        0
    } else {
        ratio * FUZZY_MAX / 1000
    }
}

/// Length of the longest common subsequence.
fn lcs_len(a: &[char], b: &[char]) -> usize {
    let mut previous = vec![0usize; b.len() + 1];
    let mut current = vec![0usize; b.len() + 1];
    for &ca in a {
        for (j, &cb) in b.iter().enumerate() {
            current[j + 1] = if ca == cb {
                previous[j] + 1
            } else {
                current[j].max(previous[j + 1])
            };
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sim(a: &str, b: &str) -> u32 {
        similarity(&Line::new(a), &Line::new(b), true)
    }

    #[test]
    fn exact_beats_whitespace_beats_fuzzy() {
        assert_eq!(sim("let x = 1;", "let x = 1;"), EXACT);
        assert_eq!(sim("    let x = 1;", "\tlet  x = 1;"), WHITESPACE);
        let fuzzy = sim("timeout = 30", "timeout = 60");
        assert!(fuzzy > 0 && fuzzy < WHITESPACE, "{fuzzy}");
        assert_eq!(sim("timeout = 30", "return render(request)"), 0);
    }

    #[test]
    fn short_or_punctuation_lines_never_match_fuzzily() {
        assert_eq!(sim("}", "})"), 0);
        assert_eq!(sim("", "  "), WHITESPACE);
        assert!(!Line::new("});").informative);
        assert!(Line::new("x = 1").informative);
    }

    #[test]
    fn fuzzy_can_be_disabled() {
        let (a, b) = (Line::new("timeout = 30"), Line::new("timeout = 60"));
        assert_eq!(similarity(&a, &b, false), 0);
    }

    #[test]
    fn lcs() {
        let c = |s: &str| s.chars().collect::<Vec<_>>();
        assert_eq!(lcs_len(&c("abcde"), &c("ace")), 3);
        assert_eq!(lcs_len(&c(""), &c("abc")), 0);
    }
}
