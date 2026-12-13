import { useQuery } from "@tanstack/react-query";
import { useMemo, type KeyboardEvent, type ReactNode } from "react";
import { Menu, MenuItem, MenuSection, Popover, Separator, type PopoverProps } from "react-aria-components";
import { commands, type ReactionKind, type MessageView_Serialize as MessageView, type ReactionView_Serialize as ReactionView } from "../../../bindings";
import styles from "./MessageMenu.module.css";

/** Messages' six tapbacks by their action names, as its menu draws them. */
const TAPBACKS: Record<string, ReactNode> = {
  Heart: "❤️",
  "Thumbs up": "👍",
  "Thumbs down": "👎",
  "Ha ha!": <span className={styles.haha}>HA<br />HA</span>,
  "Exclamation mark": "‼️",
  "Question mark": "❓",
};
const TAPBACK_OF: Partial<Record<ReactionKind, string>> = {
  Love: "Heart",
  Like: "Thumbs up",
  Dislike: "Thumbs down",
  Laugh: "Ha ha!",
  Emphasize: "Exclamation mark",
  Question: "Question mark",
};
export const ADD_EMOJI = "Add Emoji as Tapback";
/** The tapback Messages' action `label` leaves on a message, or takes off one that has it from the reader; none for any other action. */
export function tapbackOf(label: string): Pick<ReactionView, "kind" | "emoji"> | undefined {
  const kind = (Object.keys(TAPBACK_OF) as ReactionKind[]).find((kind) => TAPBACK_OF[kind] === label);
  return kind ? { kind, emoji: null } : isEmoji(label) ? { kind: "Emoji", emoji: label } : undefined;
}
/** Items that start a new group, as Messages separates them. */
const GROUP_STARTS = new Set(["Show Times", "Hide Times"]);
/** An action named by an emoji: a pictograph, a flag, or a keycap, where Messages' own actions start with a letter. */
const isEmoji = (label: string): boolean => /^(?:\p{Extended_Pictographic}|\p{Regional_Indicator}|[#*\d]\uFE0F?\u20E3)/u.test(label);
/** Each arrow's step in rows and columns. */
const ARROWS: Record<string, [number, number]> = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] };

const icon = (path: string) => (
  <svg viewBox="0 0 16 16" aria-hidden="true" className={styles.icon}>
    <path d={path} />
  </svg>
);
const ICONS: Record<string, ReactNode> = {
  "Reply…": icon("M6.5 3 2.5 7l4 4M2.5 7h7a4 4 0 0 1 4 4v1"),
  Edit: icon("m10.5 2.5 3 3-8 8-3.5.5.5-3.5Z"),
  Copy: icon("M5.5 5.5V3a.5.5 0 0 1 .5-.5h7a.5.5 0 0 1 .5.5v7a.5.5 0 0 1-.5.5h-2.5M3 5.5h7a.5.5 0 0 1 .5.5v7a.5.5 0 0 1-.5.5H3a.5.5 0 0 1-.5-.5V6a.5.5 0 0 1 .5-.5Z"),
  "Show Times": icon("M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11ZM8 5v3.2l2 1.3"),
};
ICONS["Hide Times"] = ICONS["Show Times"];
ICONS[ADD_EMOJI] = icon("M8 2.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11ZM5.5 9.5a3 3 0 0 0 5 0M6 6.5v.5M10 6.5v.5");

/**
 * What Messages last offered for a message, kept from one launch to the next: the menu opens with it
 * while Messages answers for this message, so it is whole from its first frame.
 */
const REMEMBERED = "message-actions";
const remembered = (): string[] =>
  JSON.parse(localStorage.getItem(REMEMBERED) ?? "null") ?? ["Heart", "Thumbs up", "Thumbs down", "Ha ha!", "Exclamation mark", "Question mark", ADD_EMOJI, "Reply…", "Copy", "Show Times"];
/** How long Messages lets the reader edit an iMessage of their own. */
const EDITABLE_MS = 15 * 60_000;
/** What is remembered, as Messages would offer it for `message`: Edit only where the reader can still edit, whatever the last message had. */
const expected = (message: MessageView) => {
  const editable = message.from_me && message.service === "IMessage" && !!message.body && Date.now() - message.sent_at < EDITABLE_MS;
  return remembered().flatMap((action) => (action === "Edit" ? [] : action === "Copy" && editable ? ["Edit", action] : [action]));
};
/** How many emoji Messages offers beside its tapbacks. */
const EMOJI = 5;

/**
 * The selected message's menu, laid out as Messages lays out its own: the six tapbacks, then a row of
 * emoji, then its items in groups. The tapbacks and items are the ones Messages offers for this message
 * and finishes without its own interface (`getMessageActions`); choosing one closes the menu and calls
 * `onAction` with its name. It opens
 * where `popover` puts it and stays on that side.
 */
export function MessageMenu({
  message,
  showTimes,
  onAction,
  ...popover
}: PopoverProps & {
  message: MessageView;
  showTimes: boolean;
  onAction: (action: string) => void;
}) {
  const { data: actions = expected(message) } = useQuery({
    queryKey: ["sending", "get_message_actions", message.guid],
    queryFn: async () => {
      const offered = await commands.getMessageActions(message.guid);
      localStorage.setItem(REMEMBERED, JSON.stringify(offered));
      return offered;
    },
    enabled: popover.isOpen,
    retry: false,
    gcTime: 0,
  });
  const mine = new Set(message.reactions.filter((reaction) => reaction.from_me).map((reaction) => (reaction.kind === "Emoji" ? reaction.emoji : TAPBACK_OF[reaction.kind])));
  const tapbacks = Object.keys(TAPBACKS).filter((label) => actions.includes(label));
  // Messages offers each message its own emoji, known only once it has answered, so the row is never
  // its answer: it is the emoji the reader left on this message, then those Messages last offered for
  // any, as they were when the menu opened. Each can be left on any message (`tapbackEmoji`).
  const offered = useMemo(() => remembered().filter(isEmoji), [message.guid, popover.isOpen]);
  const own = message.reactions.flatMap((reaction) => (reaction.from_me && reaction.emoji ? [reaction.emoji] : []));
  const emoji = [...[...new Set([...own, ...offered])].slice(0, EMOJI), ...(actions.includes(ADD_EMOJI) ? [ADD_EMOJI] : [])];
  const groups: string[][] = [];
  for (const label of actions.filter((label) => !(label in TAPBACKS) && !isEmoji(label) && label !== ADD_EMOJI)) {
    const shown = label === "Show Times" || label === "Hide Times" ? (showTimes ? "Hide Times" : "Show Times") : label;
    if (groups.length === 0 || GROUP_STARTS.has(shown)) groups.push([]);
    groups.at(-1)!.push(shown);
  }
  const grid = [tapbacks, emoji].filter((row) => row.length > 0);

  // Arrows move as the menu is drawn: ← and → along a row of tapbacks, ↑ and ↓ to the row above or below
  // (wrapping), keeping the column where that row has one.
  const rows = [...grid, ...groups.flat().map((label) => [label])];
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const key = (event.target as HTMLElement).dataset.key ?? "";
    const row = rows.findIndex((labels) => labels.includes(key));
    const step = ARROWS[event.key];
    if (row < 0 || !step) return;
    event.preventDefault();
    event.stopPropagation();
    const target = rows.at((row + step[0]) % rows.length)!;
    const label = target[Math.max(0, Math.min(rows[row]!.indexOf(key) + step[1], target.length - 1))]!;
    event.currentTarget.querySelector<HTMLElement>(`[data-key="${CSS.escape(label)}"]`)?.focus();
  };

  const choose = (action: string) => {
    popover.onOpenChange?.(false);
    onAction(action);
  };
  const tapback = (label: string) => (
    <MenuItem key={label} id={label} aria-label={label} textValue={label} className={mine.has(label) ? `${styles.tapback} ${styles.mine}` : styles.tapback}>
      {TAPBACKS[label] ?? ICONS[label] ?? label}
    </MenuItem>
  );
  return (
    <Popover {...popover} shouldFlip={false} className={styles.popover}>
      <div onKeyDownCapture={move}>
        <Menu aria-label="Message actions" autoFocus="first" className={styles.menu} onAction={(key) => choose(String(key))}>
          {grid.map((row, index) => (
            <MenuSection key={`row${index}`} className={styles.tapbacks} aria-label={index === 0 ? "Tapbacks" : "Recent emoji"}>
              {row.map(tapback)}
            </MenuSection>
          ))}
          {groups.flatMap((group, index) => [
            ...(index > 0 ? [<Separator key={`separator${index}`} className={styles.separator} />] : []),
            <MenuSection key={group[0]}>
              {group.map((label) => (
                <MenuItem key={label} id={label} textValue={label} className={styles.item}>
                  {ICONS[label] ?? <span className={styles.icon} />}
                  {label}
                </MenuItem>
              ))}
            </MenuSection>,
          ])}
        </Menu>
      </div>
    </Popover>
  );
}
