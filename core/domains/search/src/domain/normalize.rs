use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// The normalization version stored in `search_index_state`. Bump it whenever `normalize`
/// changes, so `search-rebuild` re-indexes every kind stored at an older version.
pub const VERSION: i64 = 1;

/// The form stored in the index and used for query terms: NFKC, then lowercase.
pub fn normalize(text: &str) -> String {
    text.nfkc().flat_map(char::to_lowercase).collect()
}

/// `normalize` without the diacritics `unicode61 remove_diacritics 2` removes: those on Latin
/// letters. Greek, Cyrillic, and other scripts keep theirs, as in the index, so vocabulary keys
/// and highlights line up with what the index matched.
pub fn fold(text: &str) -> String {
    let mut folder = Folder::default();
    let mut out = String::new();
    normalize(text)
        .chars()
        .for_each(|c| folder.push(c, &mut out));
    out
}

/// Folds normalized text one character at a time, remembering whether the last base character
/// was Latin, so a combining mark after it is dropped.
#[derive(Default)]
pub struct Folder {
    latin: bool,
}

impl Folder {
    pub fn push(&mut self, c: char, out: &mut String) {
        if is_combining_mark(c) {
            if !self.latin {
                out.push(c);
            }
            return;
        }
        self.latin =
            matches!(c, 'A'..='Z' | 'a'..='z' | '\u{C0}'..='\u{24F}' | '\u{1E00}'..='\u{1EFF}');
        match self.latin {
            true => out.extend(c.nfd().filter(|d| !is_combining_mark(*d))),
            false => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_width_and_compatibility_forms() {
        assert_eq!(normalize("Ｇｉｔｈｕｂ ＡＢＣ ①"), "github abc 1");
        assert_eq!(normalize("ﬁle"), "file");
        assert_eq!(normalize("CAFÉ"), "café");
    }

    #[test]
    fn fold_removes_diacritics_in_either_composition() {
        assert_eq!(fold("Café"), "cafe");
        assert_eq!(fold("Cafe\u{301}"), "cafe");
        assert_eq!(fold("Ångström"), "angstrom");
    }

    #[test]
    fn fold_keeps_non_latin_diacritics_like_the_index() {
        assert_eq!(fold("Άλφα й ñ ø ß ạ"), "άλφα й n ø ß a");
    }

    #[test]
    fn emoji_pass_through_unchanged() {
        assert_eq!(normalize("🎉 Party 👍🏽"), "🎉 party 👍🏽");
        assert_eq!(fold("👨‍👩‍👧"), "👨‍👩‍👧");
    }
}
