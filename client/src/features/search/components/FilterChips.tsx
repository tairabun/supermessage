import type { FilterTarget, InvalidReason, ParsedQuery, ParseProblem } from "../../../bindings";
import { Button } from "../../../ui";
import { tokenize } from "../tokens";
import styles from "./FilterChips.module.css";

const INVALID: Record<InvalidReason, string> = {
  UnknownFilter: "is not a filter",
  BadDate: "is not a date (YYYY-MM-DD)",
  UnclosedQuote: "needs a closing quote",
  EmptyQuery: "has nothing to search for",
};

/**
 * The parse of `text`: a chip per filter, then each problem. Invalid and incomplete spans are cut
 * from `text` by their UTF-16 offsets; each ambiguous filter offers its candidates.
 */
export function FilterChips({
  text,
  parsed: { chips, problems },
  onResolve,
}: {
  text: string;
  parsed: ParsedQuery;
  onResolve: (token: number, target: FilterTarget) => void;
}) {
  const tokens = tokenize(text);
  return (
    <>
      {chips.length > 0 && (
        <ul className={styles.chips} aria-label="Filters">
          {chips.map(({ token, label }) => (
            <li key={token} className={styles.chip}>
              {label}
            </li>
          ))}
        </ul>
      )}
      {problems.length > 0 && (
        <ul className={styles.problems} aria-label="Problems">
          {problems.map((problem, index) => (
            <li key={index}>
              <Problem problem={problem} text={text} tokens={tokens} onResolve={onResolve} />
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

function Problem({
  problem,
  text,
  tokens,
  onResolve,
}: {
  problem: ParseProblem;
  text: string;
  tokens: string[];
  onResolve: (token: number, target: FilterTarget) => void;
}) {
  if (problem.Invalid) {
    const { start, end, reason } = problem.Invalid;
    return (
      <>
        <mark>{text.slice(start, end)}</mark> {INVALID[reason]}
      </>
    );
  }
  if (problem.Incomplete) {
    return (
      <>
        <mark>{text.slice(problem.Incomplete.start, problem.Incomplete.end)}</mark> needs a value
      </>
    );
  }
  if (problem.NoMatch) return <>Nothing matches “{tokens[problem.NoMatch.token]}”</>;
  const { token, candidates } = problem.Ambiguous;
  const question = `Which “${tokens[token]}”?`;
  return (
    <div role="group" aria-label={question} className={styles.candidates}>
      {question}
      {candidates.map((candidate, index) => (
        <Button key={index} onPress={() => onResolve(token, candidate.target)}>
          {candidate.label} <span className={styles.detail}>{candidate.detail}</span>
        </Button>
      ))}
    </div>
  );
}
