//! Snippets cut from the original text, highlighted where the normalized query terms match it.

use super::{
    normalize::{Folder, fold, normalize},
    parse::Term,
};
use crate::api::Snippet;

/// UTF-16 units of original text in a snippet, and how many of them precede the first highlight.
const LENGTH: usize = 160;
const LEAD: usize = 40;
const ELLIPSIS: char = '…';

#[derive(Clone, Copy)]
pub enum Field {
    /// Matched by `search_text`: whole words, the last one also as a prefix for a prefix term.
    Words,
    /// Matched by `search_url`: terms match as substrings.
    Url,
}

pub fn snippet(text: &str, terms: &[Term], field: Field) -> Snippet {
    let chars = folded(text);
    let mut ranges: Vec<(usize, usize)> = terms
        .iter()
        .flat_map(|term| match field {
            Field::Words => word_matches(&chars, term),
            Field::Url => substring_matches(&chars, &fold(&term.text)),
        })
        .collect();
    ranges.sort_unstable();
    let mut highlights: Vec<(usize, usize)> = Vec::new();
    for range in ranges {
        match highlights.last_mut() {
            Some(last) if range.0 < last.1 => last.1 = last.1.max(range.1),
            _ => highlights.push(range),
        }
    }
    window(text, &highlights)
}

/// Whether every term matches whole words in at least one of `texts`, as `search_text` requires.
pub fn all_match(texts: &[&str], terms: &[Term]) -> bool {
    let texts: Vec<_> = texts.iter().map(|text| folded(text)).collect();
    terms.iter().all(|term| {
        texts
            .iter()
            .any(|chars| !word_matches(chars, term).is_empty())
    })
}

/// Each folded character with the UTF-16 range of the original character it came from. A
/// character that folds to nothing (a combining mark) widens the previous one's range.
fn folded(text: &str) -> Vec<(char, usize, usize)> {
    let mut out: Vec<(char, usize, usize)> = Vec::new();
    let mut folder = Folder::default();
    let mut at = 0;
    for c in text.chars() {
        let end = at + c.len_utf16();
        let mut buffer = [0; 4];
        let mut folded = String::new();
        for n in normalize(c.encode_utf8(&mut buffer)).chars() {
            folder.push(n, &mut folded);
        }
        if folded.is_empty()
            && let Some(last) = out.last_mut()
        {
            last.2 = end;
        }
        out.extend(folded.chars().map(|f| (f, at, end)));
        at = end;
    }
    out
}

fn word_matches(chars: &[(char, usize, usize)], term: &Term) -> Vec<(usize, usize)> {
    let folded = fold(&term.text);
    let needle: Vec<&str> = words_of(&folded);
    let mut words: Vec<(String, usize, usize)> = Vec::new();
    for (index, &(c, start, end)) in chars.iter().enumerate() {
        match words.last_mut() {
            _ if !c.is_alphanumeric() => continue,
            Some(word) if index > 0 && chars[index - 1].0.is_alphanumeric() => {
                word.0.push(c);
                word.2 = end;
            }
            _ => words.push((c.into(), start, end)),
        }
    }
    let Some(last) = needle.len().checked_sub(1) else {
        return Vec::new();
    };
    words
        .windows(needle.len())
        .filter(|window| {
            window
                .iter()
                .zip(&needle)
                .enumerate()
                .all(|(i, (word, want))| match i == last && term.prefix {
                    true => word.0.starts_with(want),
                    false => word.0 == *want,
                })
        })
        .map(|window| (window[0].1, window[last].2))
        .collect()
}

fn words_of(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect()
}

fn substring_matches(chars: &[(char, usize, usize)], needle: &str) -> Vec<(usize, usize)> {
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }
    chars
        .windows(needle.len())
        .filter(|window| window.iter().map(|c| c.0).eq(needle.iter().copied()))
        .map(|window| (window[0].1, window[needle.len() - 1].2))
        .collect()
}

/// At most `LENGTH` units of `text` starting `LEAD` units before the first highlight, with an
/// ellipsis on each cut side, and the highlights clipped to it.
fn window(text: &str, highlights: &[(usize, usize)]) -> Snippet {
    // (byte, utf16) at every char boundary, including the end.
    let mut bounds = vec![(0, 0)];
    for (byte, c) in text.char_indices() {
        bounds.push((
            byte + c.len_utf8(),
            bounds[bounds.len() - 1].1 + c.len_utf16(),
        ));
    }
    let total = bounds[bounds.len() - 1].1;
    let first = highlights.first().map_or(0, |h| h.0);
    let start = first.saturating_sub(LEAD).min(total.saturating_sub(LENGTH));
    let floor = |unit: usize| bounds[bounds.partition_point(|b| b.1 <= unit) - 1];
    let (from, start) = floor(start);
    let (to, end) = floor(start + LENGTH);
    let lead = if from > 0 {
        ELLIPSIS.to_string()
    } else {
        String::new()
    };
    let shift = lead.encode_utf16().count();
    let trail = if to < text.len() {
        ELLIPSIS.to_string()
    } else {
        String::new()
    };
    Snippet {
        text: format!("{lead}{}{trail}", &text[from..to]),
        highlights: highlights
            .iter()
            .map(|h| (h.0.max(start), h.1.min(end)))
            .filter(|h| h.0 < h.1)
            .map(|h| ((h.0 - start + shift) as u16, (h.1 - start + shift) as u16))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(text: &str, prefix: bool) -> Term {
        Term {
            text: text.into(),
            prefix,
        }
    }

    /// The UTF-16 range of the first `needle` in `text`.
    fn range(text: &str, needle: &str) -> (u16, u16) {
        let byte = text.find(needle).unwrap();
        let start = text[..byte].encode_utf16().count() as u16;
        (start, start + needle.encode_utf16().count() as u16)
    }

    #[test]
    fn highlights_original_text_in_utf16_units() {
        let text = "🎉 Café with the Ｔｅａｍ at noon";
        let snippet = snippet(
            text,
            &[term("cafe", false), term("team", false)],
            Field::Words,
        );
        assert_eq!(snippet.text, text);
        assert_eq!(
            snippet.highlights,
            [range(text, "Café"), range(text, "Ｔｅａｍ")]
        );
    }

    #[test]
    fn decomposed_accents_stay_inside_the_highlight() {
        let text = "a cafe\u{301} b";
        let snippet = snippet(text, &[term("café", false)], Field::Words);
        assert_eq!(snippet.highlights, [range(text, "cafe\u{301}")]);
    }

    #[test]
    fn phrases_need_consecutive_words_and_prefixes_match_the_last_one() {
        let text = "see you soon, see you later";
        let phrase = snippet(text, &[term("see you la", true)], Field::Words);
        assert_eq!(phrase.highlights, [range(text, "see you later")]);
        let whole = snippet(text, &[term("so", false)], Field::Words);
        assert!(
            whole.highlights.is_empty(),
            "a word matches whole words only"
        );
    }

    #[test]
    fn url_terms_match_substrings() {
        let url = "https://GitHub.com/acme/pull/123";
        let snippet = snippet(
            url,
            &[term("pull/123", false), term("github", false)],
            Field::Url,
        );
        assert_eq!(
            snippet.highlights,
            [range(url, "GitHub"), range(url, "pull/123")]
        );
    }

    #[test]
    fn long_text_is_cut_around_the_first_match() {
        let text = format!("{} needle {}", "word ".repeat(100), "tail ".repeat(100));
        let snippet = snippet(&text, &[term("needle", false)], Field::Words);
        assert!(snippet.text.starts_with('…') && snippet.text.ends_with('…'));
        assert_eq!(snippet.text.encode_utf16().count(), LENGTH + 2);
        let [(start, end)] = snippet.highlights[..] else {
            panic!("one highlight")
        };
        let shown: Vec<u16> = snippet.text.encode_utf16().collect();
        assert_eq!(
            String::from_utf16(&shown[start as usize..end as usize]).unwrap(),
            "needle"
        );
        assert_eq!(start as usize, LEAD + 1);
    }

    #[test]
    fn overlapping_matches_merge_and_disjoint_ones_stay_apart() {
        let text = "see you later, alligator";
        let snippet = snippet(
            text,
            &[
                term("see you", false),
                term("you later", false),
                term("alligator", false),
            ],
            Field::Words,
        );
        assert_eq!(
            snippet.highlights,
            [range(text, "see you later"), range(text, "alligator")]
        );
    }

    #[test]
    fn a_highlight_crossing_the_window_edge_is_clipped() {
        let text = format!("needle {}end of the phrase", "x ".repeat(78));
        let phrase = format!("{}end of", "x ".repeat(3));
        let snippet = snippet(
            &text,
            &[term("needle", false), term(&phrase, false)],
            Field::Words,
        );
        let visible = snippet.text.encode_utf16().count() as u16 - 1;
        let last = *snippet.highlights.last().unwrap();
        assert!(snippet.text.ends_with('…'));
        assert_eq!(last.1, visible, "clipped at the cut, before the ellipsis");
        assert!(last.0 < last.1);
    }

    #[test]
    fn all_match_needs_every_term_in_some_field() {
        let terms = [term("fix", false), term("github", false)];
        assert!(all_match(&["Fix the build", "github.com"], &terms));
        assert!(!all_match(&["Fix the build"], &terms));
    }

    #[test]
    fn no_terms_show_the_start() {
        let snippet = snippet("hello", &[], Field::Words);
        assert_eq!(
            (snippet.text.as_str(), snippet.highlights.len()),
            ("hello", 0)
        );
    }
}
