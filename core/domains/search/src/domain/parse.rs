//! The query language → [`Query`]: words, `prefix*`, `"quoted phrases"`, and the filters
//! `from:`, `in:`, `after:`, `before:`, `has:`, and `domain:`, all combined with AND.

use jiff::{civil::Date, tz::TimeZone};
use sm_ids::{ConversationId, ParticipantId, UnixMs};

use super::normalize::normalize;
use crate::api::{
    Candidate, FilterChip, FilterTarget, InvalidReason, ParseProblem, ParsedQuery, Resolution,
};

const MAX_CANDIDATES: usize = 10;

/// A word or quoted phrase, normalized. `prefix` also matches its last word as a prefix.
#[derive(Clone, Debug, PartialEq)]
pub struct Term {
    pub text: String,
    pub prefix: bool,
}

/// A query without problems, ready for retrieval.
#[derive(Debug, Default, PartialEq)]
pub struct Query {
    pub terms: Vec<Term>,
    pub from: Vec<FilterTarget>,
    pub conversations: Vec<ConversationId>,
    /// `sent_at >= after`
    pub after: Option<UnixMs>,
    /// `sent_at < before`
    pub before: Option<UnixMs>,
    pub has_link: bool,
    pub has_attachment: bool,
    pub domains: Vec<String>,
}

/// Who `from:` and `in:` can name.
#[derive(Default)]
pub struct Directory {
    pub people: Vec<Person>,
    pub conversations: Vec<Conversation>,
}

pub struct Person {
    pub id: ParticipantId,
    pub name: Option<String>,
    pub address: String,
}

pub struct Conversation {
    pub id: ConversationId,
    pub title: String,
    pub members: String,
}

#[derive(Clone, Copy)]
enum Key {
    From,
    In,
    After,
    Before,
    Has,
    Domain,
}

enum Kind<'a> {
    Word(&'a str),
    Phrase(&'a str),
    Filter(Key, &'a str),
    UnknownFilter,
    Unclosed,
}

struct Token<'a> {
    start: u16,
    end: u16,
    kind: Kind<'a>,
}

pub struct Syntax<'a> {
    tokens: Vec<Token<'a>>,
    len: u16,
}

/// Splits `text` on whitespace into tokens; a `"` starts a phrase that runs to the next `"`.
pub fn tokenize(text: &str) -> Syntax<'_> {
    // UTF-16 offsets counted forward from the previous one, so the text is walked once.
    let (mut byte, mut unit) = (0, 0usize);
    let mut utf16 = |to: usize| {
        unit += text[byte..to].encode_utf16().count();
        byte = to;
        u16::try_from(unit).unwrap_or(u16::MAX)
    };
    let mut tokens = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let start = text.len() - rest.len();
        let (len, kind) = scan(rest);
        let (start, end) = (utf16(start), utf16(start + len));
        tokens.push(Token { start, end, kind });
        rest = rest[len..].trim_start();
    }
    Syntax {
        tokens,
        len: utf16(text.len()),
    }
}

/// The byte length and kind of the token at the start of `rest`.
fn scan(rest: &str) -> (usize, Kind<'_>) {
    if rest.starts_with('"') {
        return quoted(rest, 0, Kind::Phrase);
    }
    let len = rest
        .find(|c: char| c.is_whitespace() || c == '"')
        .unwrap_or(rest.len());
    let word = &rest[..len];
    // `https://…` and `10:30` are words, not filters.
    let Some((key, value)) = word.split_once(':').filter(|(key, value)| {
        !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphabetic()) && !value.starts_with('/')
    }) else {
        return (len, Kind::Word(word));
    };
    let key = match key.to_ascii_lowercase().as_str() {
        "from" => Some(Key::From),
        "in" => Some(Key::In),
        "after" => Some(Key::After),
        "before" => Some(Key::Before),
        "has" => Some(Key::Has),
        "domain" => Some(Key::Domain),
        _ => None,
    };
    let quoted_value = value.is_empty() && rest[len..].starts_with('"');
    match (key, quoted_value) {
        (Some(key), true) => quoted(rest, len, |value| Kind::Filter(key, value)),
        (Some(key), false) => (len, Kind::Filter(key, value)),
        (None, true) => quoted(rest, len, |_| Kind::UnknownFilter),
        // A trailing colon, as in "Re:", is punctuation.
        (None, false) if value.is_empty() => (len, Kind::Word(word)),
        (None, false) => (len, Kind::UnknownFilter),
    }
}

/// The quoted value starting at byte `open` of `rest`, through its closing quote.
fn quoted<'a>(
    rest: &'a str,
    open: usize,
    kind: impl FnOnce(&'a str) -> Kind<'a>,
) -> (usize, Kind<'a>) {
    let inner = &rest[open + 1..];
    match inner.find('"') {
        Some(close) => (open + close + 2, kind(&inner[..close])),
        None => (rest.len(), Kind::Unclosed),
    }
}

impl Syntax<'_> {
    /// Whether resolving needs participants and conversations.
    pub fn needs_directory(&self) -> bool {
        self.tokens.iter().any(|token| match token.kind {
            Kind::Filter(Key::From, value) => {
                !value.is_empty() && !value.eq_ignore_ascii_case("me")
            }
            Kind::Filter(Key::In, value) => !value.is_empty(),
            _ => false,
        })
    }

    /// Unquoted, non-prefix words made only of letters: the only words typo suggestions may replace.
    pub fn plain_words(&self) -> impl Iterator<Item = &str> {
        self.tokens.iter().filter_map(|token| match token.kind {
            Kind::Word(word) if word.chars().all(char::is_alphabetic) => Some(word),
            _ => None,
        })
    }

    /// Every word (without a trailing `*`) and phrase, or `None` when the query has a filter or a
    /// problem: what conversation names are matched against.
    pub fn words(&self) -> Option<Vec<&str>> {
        self.tokens
            .iter()
            .map(|token| match token.kind {
                Kind::Word(word) => Some(word.trim_end_matches('*')),
                Kind::Phrase(phrase) => Some(phrase),
                _ => None,
            })
            .collect()
    }

    /// Resolves filters against `directory` and the user's `resolved` choices. The query is
    /// complete only when `problems` is empty.
    pub fn resolve(
        &self,
        resolved: &[Resolution],
        time_zone: &str,
        directory: &Directory,
    ) -> (ParsedQuery, Query) {
        let mut parsed = ParsedQuery {
            chips: Vec::new(),
            problems: Vec::new(),
        };
        let mut query = Query::default();
        let zone = TimeZone::get(time_zone).ok();
        for (index, token) in self.tokens.iter().enumerate() {
            let index = u16::try_from(index).unwrap_or(u16::MAX);
            let (start, end) = (token.start, token.end);
            let invalid = |reason| ParseProblem::Invalid { start, end, reason };
            match token.kind {
                // An unquoted word is a prefix ("monit" finds "monitor"), unless it is a single
                // character without `*`, which has no prefix index to keep a keystroke cheap.
                Kind::Word(word) => {
                    let stem = word.trim_end_matches('*');
                    let prefix = stem.len() < word.len() || stem.chars().count() > 1;
                    push_term(&mut query, stem, prefix);
                }
                Kind::Phrase(phrase) => push_term(&mut query, phrase, false),
                Kind::Unclosed => parsed.problems.push(invalid(InvalidReason::UnclosedQuote)),
                Kind::UnknownFilter => parsed.problems.push(invalid(InvalidReason::UnknownFilter)),
                Kind::Filter(_, "") => parsed
                    .problems
                    .push(ParseProblem::Incomplete { start, end }),
                Kind::Filter(key, value) => {
                    let filter = Filter {
                        query: &mut query,
                        token: index,
                        start,
                        end,
                        choice: resolved.iter().find(|r| r.token == index).map(|r| r.target),
                        zone: zone.as_ref(),
                        directory,
                    };
                    match filter.apply(key, value) {
                        Ok(label) => parsed.chips.push(FilterChip {
                            token: index,
                            label,
                        }),
                        Err(problem) => parsed.problems.push(problem),
                    }
                }
            }
        }
        let nothing = query.terms.is_empty()
            && self
                .tokens
                .iter()
                .all(|token| matches!(token.kind, Kind::Word(_) | Kind::Phrase(_)));
        if nothing {
            parsed.problems.push(ParseProblem::Invalid {
                start: 0,
                end: self.len,
                reason: InvalidReason::EmptyQuery,
            });
        }
        (parsed, query)
    }
}

impl Query {
    /// The `search_text` MATCH expression: every term as an FTS5 string, ANDed, so no user text
    /// is ever read as FTS5 syntax. A prefix term also matches exactly, so bm25 ranks whole-word
    /// hits above prefix-only ones. `None` when there are no terms.
    pub fn text_match(&self) -> Option<String> {
        let terms = self.terms.iter().map(|term| {
            let text = fts_string(&term.text);
            match term.prefix {
                true => format!("({text} OR {text} *)"),
                false => text,
            }
        });
        (!self.terms.is_empty()).then(|| terms.collect::<Vec<_>>().join(" AND "))
    }

    /// The `search_url` MATCH expression: every term as a substring. `None` when any term is shorter
    /// than a trigram, so a short fragment matches no URL instead of scanning them all.
    pub fn url_match(&self) -> Option<String> {
        let usable =
            !self.terms.is_empty() && self.terms.iter().all(|term| term.text.chars().count() >= 3);
        usable.then(|| {
            self.terms
                .iter()
                .map(|term| fts_string(&term.text))
                .collect::<Vec<_>>()
                .join(" AND ")
        })
    }
}

/// An FTS5 string literal: double quotes, with inner quotes doubled.
fn fts_string(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Keeps a term only if it has something the word index can match.
fn push_term(query: &mut Query, text: &str, prefix: bool) {
    let text = normalize(text);
    if text.chars().any(char::is_alphanumeric) {
        query.terms.push(Term { text, prefix });
    }
}

struct Filter<'a> {
    query: &'a mut Query,
    token: u16,
    start: u16,
    end: u16,
    choice: Option<FilterTarget>,
    zone: Option<&'a TimeZone>,
    directory: &'a Directory,
}

impl Filter<'_> {
    /// Adds the filter to the query and returns its chip label.
    fn apply(self, key: Key, value: &str) -> Result<String, ParseProblem> {
        let (start, end) = (self.start, self.end);
        let invalid = move |reason| ParseProblem::Invalid { start, end, reason };
        let lower = value.to_lowercase();
        let starts = |text: &str| text.to_lowercase().starts_with(&lower);
        match key {
            Key::From if lower == "me" => {
                self.query.from.push(FilterTarget::Me);
                Ok("From me".into())
            }
            Key::From => {
                let people = self.directory.people.iter();
                let picked = self.pick(
                    people
                        .filter(|p| p.name.as_deref().is_some_and(starts) || starts(&p.address))
                        .map(|p| Candidate {
                            target: FilterTarget::Participant(p.id),
                            label: p.name.clone().unwrap_or_else(|| p.address.clone()),
                            detail: p.address.clone(),
                        })
                        .collect(),
                )?;
                self.query.from.push(picked.target);
                Ok(format!("From {}", picked.label))
            }
            Key::In => {
                let conversations = self.directory.conversations.iter();
                let picked = self.pick(
                    conversations
                        .filter(|c| starts(&c.title))
                        .map(|c| Candidate {
                            target: FilterTarget::Conversation(c.id),
                            label: c.title.clone(),
                            detail: c.members.clone(),
                        })
                        .collect(),
                )?;
                if let FilterTarget::Conversation(id) = picked.target {
                    self.query.conversations.push(id);
                }
                Ok(format!("In {}", picked.label))
            }
            Key::After | Key::Before => {
                let date = date(value).ok_or(invalid(InvalidReason::BadDate))?;
                let at = self
                    .zone
                    .and_then(|zone| date.to_zoned(zone.clone()).ok())
                    .ok_or(invalid(InvalidReason::BadDate))?
                    .timestamp()
                    .as_millisecond();
                let shown = date.strftime("%b %-d, %Y");
                Ok(match key {
                    Key::After => {
                        self.query.after = Some(self.query.after.map_or(at, |after| after.max(at)));
                        format!("After {shown}")
                    }
                    _ => {
                        self.query.before =
                            Some(self.query.before.map_or(at, |before| before.min(at)));
                        format!("Before {shown}")
                    }
                })
            }
            Key::Has => match lower.as_str() {
                "link" => {
                    self.query.has_link = true;
                    Ok("Has link".into())
                }
                "attachment" => {
                    self.query.has_attachment = true;
                    Ok("Has attachment".into())
                }
                _ => Err(invalid(InvalidReason::UnknownFilter)),
            },
            Key::Domain => {
                let domain = normalize(value);
                let domain = domain.strip_prefix("www.").unwrap_or(&domain).to_owned();
                let label = format!("Domain {domain}");
                self.query.domains.push(domain);
                Ok(label)
            }
        }
    }

    /// The user's choice if it is still a candidate, else the only candidate.
    fn pick(&self, mut candidates: Vec<Candidate>) -> Result<Candidate, ParseProblem> {
        if let Some(chosen) = candidates
            .iter()
            .position(|c| Some(c.target) == self.choice)
        {
            return Ok(candidates.swap_remove(chosen));
        }
        let token = self.token;
        match candidates.len() {
            0 => Err(ParseProblem::NoMatch { token }),
            1 => Ok(candidates.remove(0)),
            _ => {
                candidates.sort_by_cached_key(|c| (c.label.to_lowercase(), c.detail.clone()));
                candidates.truncate(MAX_CANDIDATES);
                Err(ParseProblem::Ambiguous { token, candidates })
            }
        }
    }
}

/// `YYYY-MM-DD` exactly, and a real calendar day.
fn date(value: &str) -> Option<Date> {
    let shaped = value.len() == 10
        && value.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    shaped.then(|| value.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory() -> Directory {
        let person = |id, name: Option<&str>, address: &str| Person {
            id: ParticipantId(id),
            name: name.map(Into::into),
            address: address.into(),
        };
        Directory {
            people: vec![
                person(1, Some("Alex Kim"), "+15550001"),
                person(2, Some("Alex Kim"), "alex@example.com"),
                person(3, Some("Sam Lee"), "+15550003"),
                person(4, None, "jo@example.com"),
            ],
            conversations: vec![
                Conversation {
                    id: ConversationId(7),
                    title: "Weekend Plans".into(),
                    members: "Alex Kim, Sam Lee".into(),
                },
                Conversation {
                    id: ConversationId(8),
                    title: "Sam Lee".into(),
                    members: "Sam Lee".into(),
                },
            ],
        }
    }

    fn parse(text: &str) -> (ParsedQuery, Query) {
        parse_with(text, &[], "UTC")
    }

    fn parse_with(text: &str, resolved: &[Resolution], zone: &str) -> (ParsedQuery, Query) {
        tokenize(text).resolve(resolved, zone, &directory())
    }

    fn term(text: &str, prefix: bool) -> Term {
        Term {
            text: text.into(),
            prefix,
        }
    }

    fn invalid(start: u16, end: u16, reason: InvalidReason) -> ParseProblem {
        ParseProblem::Invalid { start, end, reason }
    }

    #[test]
    fn a_valid_query_has_terms_filters_and_chips() {
        let text = r#"Dinner proj* "See You" from:sam in:week after:2026-01-01 before:2026-02-01 has:link has:ATTACHMENT domain:www.GitHub.com from:me"#;
        let (parsed, query) = parse(text);
        assert_eq!(parsed.problems, []);
        let labels: Vec<_> = parsed
            .chips
            .iter()
            .map(|chip| (chip.token, chip.label.as_str()))
            .collect();
        assert_eq!(
            labels,
            [
                (3, "From Sam Lee"),
                (4, "In Weekend Plans"),
                (5, "After Jan 1, 2026"),
                (6, "Before Feb 1, 2026"),
                (7, "Has link"),
                (8, "Has attachment"),
                (9, "Domain github.com"),
                (10, "From me"),
            ]
        );
        assert_eq!(
            query,
            Query {
                terms: vec![
                    term("dinner", true),
                    term("proj", true),
                    term("see you", false)
                ],
                from: vec![
                    FilterTarget::Participant(ParticipantId(3)),
                    FilterTarget::Me
                ],
                conversations: vec![ConversationId(7)],
                after: Some(1_767_225_600_000),
                before: Some(1_769_904_000_000),
                has_link: true,
                has_attachment: true,
                domains: vec!["github.com".into()],
            }
        );
    }

    #[test]
    fn quoted_filter_values_and_addresses_resolve() {
        let (parsed, query) = parse(r#"from:"alex kim" from:JO@"#);
        assert!(matches!(
            parsed.problems[..],
            [ParseProblem::Ambiguous { token: 0, .. }]
        ));
        assert_eq!(query.from, [FilterTarget::Participant(ParticipantId(4))]);
        assert_eq!(
            parsed.chips,
            [FilterChip {
                token: 1,
                label: "From jo@example.com".into()
            }]
        );
    }

    #[test]
    fn incomplete_filters_are_reported_with_utf16_offsets() {
        let (parsed, _) = parse("🎉 from: in:");
        assert_eq!(
            parsed.problems,
            [
                ParseProblem::Incomplete { start: 3, end: 8 },
                ParseProblem::Incomplete { start: 9, end: 12 }
            ]
        );
    }

    #[test]
    fn ambiguous_names_list_candidates_until_resolved() {
        let (parsed, query) = parse("hi from:alex");
        let ParseProblem::Ambiguous { token, candidates } = &parsed.problems[0] else {
            panic!("ambiguous: {parsed:?}");
        };
        assert_eq!(*token, 1);
        let details: Vec<_> = candidates.iter().map(|c| c.detail.as_str()).collect();
        assert_eq!(details, ["+15550001", "alex@example.com"]);
        assert!(query.from.is_empty() && parsed.chips.is_empty());

        let chosen = Resolution {
            token: 1,
            target: FilterTarget::Participant(ParticipantId(2)),
        };
        let (parsed, query) = parse_with("hi from:alex", &[chosen], "UTC");
        assert_eq!(parsed.problems, []);
        assert_eq!(query.from, [FilterTarget::Participant(ParticipantId(2))]);

        let stale = Resolution {
            token: 1,
            target: FilterTarget::Participant(ParticipantId(3)),
        };
        let (parsed, _) = parse_with("hi from:alex", &[stale], "UTC");
        assert!(
            matches!(parsed.problems[0], ParseProblem::Ambiguous { .. }),
            "a choice that no longer matches is ignored"
        );
    }

    #[test]
    fn unmatched_names_report_no_match() {
        let (parsed, _) = parse("from:zed in:nowhere");
        assert_eq!(
            parsed.problems,
            [
                ParseProblem::NoMatch { token: 0 },
                ParseProblem::NoMatch { token: 1 }
            ]
        );
    }

    #[test]
    fn invalid_inputs_name_their_reason_and_span() {
        let cases = [
            ("color:red x", invalid(0, 9, InvalidReason::UnknownFilter)),
            (
                r#"x color:"dark red""#,
                invalid(2, 18, InvalidReason::UnknownFilter),
            ),
            ("x has:photo", invalid(2, 11, InvalidReason::UnknownFilter)),
            ("x after:2026-02-30", invalid(2, 18, InvalidReason::BadDate)),
            ("x before:2026-1-01", invalid(2, 18, InvalidReason::BadDate)),
            (
                r#"x "open phrase"#,
                invalid(2, 14, InvalidReason::UnclosedQuote),
            ),
            (
                r#"x from:"Alex"#,
                invalid(2, 12, InvalidReason::UnclosedQuote),
            ),
            ("", invalid(0, 0, InvalidReason::EmptyQuery)),
            ("  * - ", invalid(0, 6, InvalidReason::EmptyQuery)),
        ];
        for (text, problem) in cases {
            assert_eq!(parse(text).0.problems, [problem], "{text}");
        }
    }

    #[test]
    fn an_unknown_time_zone_is_a_bad_date() {
        let (parsed, _) = parse_with("x after:2026-01-01", &[], "Mars/Olympus");
        assert_eq!(parsed.problems, [invalid(2, 18, InvalidReason::BadDate)]);
    }

    #[test]
    fn dates_start_at_midnight_in_the_given_zone() {
        let (_, query) = parse_with(
            "x after:2026-01-01 before:2026-07-01",
            &[],
            "America/Los_Angeles",
        );
        assert_eq!(
            query.after,
            Some(1_767_225_600_000 + 8 * 3_600_000),
            "PST is UTC-8"
        );
        assert_eq!(
            query.before,
            Some(1_782_864_000_000 + 7 * 3_600_000),
            "PDT is UTC-7"
        );
    }

    #[test]
    fn colons_in_words_and_urls_are_not_filters() {
        let (parsed, query) = parse("Re: 10:30 https://github.com/a :x");
        assert_eq!(parsed.problems, []);
        let terms: Vec<_> = query.terms.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(terms, ["re:", "10:30", "https://github.com/a", ":x"]);
    }

    #[test]
    fn match_expressions_quote_every_term() {
        let (parsed, query) = parse(r#"OR NEAR( -x* a a* "b c""#);
        assert_eq!(parsed.problems, []);
        assert_eq!(
            query.text_match().unwrap(),
            r#"("or" OR "or" *) AND ("near(" OR "near(" *) AND ("-x" OR "-x" *) AND "a" AND ("a" OR "a" *) AND "b c""#,
            "words are prefixes too, except one character without `*`; phrases are exact"
        );
        assert_eq!(
            query.url_match(),
            None,
            "a term under three characters skips the URL index"
        );
        let (_, query) = parse("pull/123 git*");
        assert_eq!(query.url_match().unwrap(), r#""pull/123" AND "git""#);
        let quoted = Query {
            terms: vec![term(r#"say "hi""#, false)],
            ..Query::default()
        };
        assert_eq!(quoted.text_match().unwrap(), r#""say ""hi""""#);
    }

    #[test]
    fn only_plain_unquoted_words_get_suggestions() {
        let syntax = tokenize(r#"meetnig "quoted wrod" prefx* from:alx github.com 123 cafe"#);
        assert_eq!(
            syntax.plain_words().collect::<Vec<_>>(),
            ["meetnig", "cafe"]
        );
    }
}
