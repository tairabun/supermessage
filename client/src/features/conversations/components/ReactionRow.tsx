import type { ReactionKind, ReactionView_Serialize as ReactionView } from "../../../bindings";
import { personName } from "../format";
import styles from "./ReactionRow.module.css";

const SYMBOLS: Record<Exclude<ReactionKind, "Emoji">, string> = {
  Love: "❤️",
  Like: "👍",
  Dislike: "👎",
  Laugh: "😂",
  Emphasize: "‼️",
  Question: "❓",
  Sticker: "Sticker",
};

/** Each tapback's symbol on the bubble's `side` corner, labeled with who reacted; the user's own are blue, and one they have just left (`fresh`) grows into place, as in Messages. */
export function ReactionRow({ reactions, side }: { reactions: (ReactionView & { fresh?: boolean })[]; side: "left" | "right" }) {
  if (reactions.length === 0) return null;
  return (
    <ul className={styles.reactions} data-side={side} aria-label="Reactions">
      {reactions.map((reaction, index) => {
        const who = reaction.from_me ? "You" : reaction.sender ? personName(reaction.sender) : "Unknown";
        const symbol = reaction.kind === "Emoji" ? (reaction.emoji ?? "") : SYMBOLS[reaction.kind];
        return (
          <li key={index} className={styles.reaction} data-mine={reaction.from_me || undefined} data-fresh={reaction.fresh || undefined} aria-label={`${who}: ${symbol}`}>
            {symbol}
          </li>
        );
      })}
    </ul>
  );
}
