/**
 * The query's tokens as search's parser splits them (`tokenize` in `domain/parse.rs`): on
 * whitespace, a `"` starting a phrase that runs to the next `"`, and `key:"quoted value"` as one
 * token. `FilterChip.token` and `ParseProblem` token indexes point into this list.
 */
export const tokenize = (text: string): string[] => text.match(/[A-Za-z]+:"[^"]*"?|"[^"]*"?|[^\s"]+/g) ?? [];
