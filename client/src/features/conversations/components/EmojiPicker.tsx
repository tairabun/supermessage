import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Autocomplete, Dialog, Header, Input, ListBox, ListBoxItem, ListBoxSection, Popover, SearchField, type PopoverProps } from "react-aria-components";
import { emojiQuery, searchEmoji, type Emoji } from "../emoji";
import styles from "./EmojiPicker.module.css";

/** Messages' categories in its picker's order, each with the emojibase groups it holds. */
const CATEGORIES: [string, number[]][] = [
  ["Smileys & People", [0, 1]],
  ["Animals & Nature", [3]],
  ["Food & Drink", [4]],
  ["Activity", [6]],
  ["Travel & Places", [5]],
  ["Objects", [7]],
  ["Symbols", [8]],
  ["Flags", [9]],
];

const item = ({ emoji, label }: Emoji) => (
  <ListBoxItem key={emoji} id={emoji} textValue={label} aria-label={label} className={styles.emoji}>
    {emoji}
  </ListBoxItem>
);

/**
 * Every emoji Messages offers, as a tapback or to type, by category as its own picker lists them, under a search
 * field that takes the keys: typing finds emoji by name or keyword ("happy", "thumbs up"), arrows
 * move over the grid, Return chooses, and Escape clears the search, then closes. Choosing closes the
 * picker and calls `onChoose` with the emoji. It opens where `popover` puts it and keeps that place
 * and its size whatever the search finds.
 */
export function EmojiPicker({ onChoose, ...popover }: PopoverProps & { onChoose: (emoji: string) => void }) {
  return (
    <Popover {...popover} shouldFlip={false} className={styles.popover}>
      <Dialog aria-label="Emoji" className={styles.dialog}>
        <Grid
          onChoose={(emoji) => {
            popover.onOpenChange?.(false);
            onChoose(emoji);
          }}
        />
      </Dialog>
    </Popover>
  );
}

/** Mounted while the picker is open, so each opening starts with an empty search. It lists nothing until the emoji have loaded. */
function Grid({ onChoose }: { onChoose: (emoji: string) => void }) {
  const [text, setText] = useState("");
  const { data: all = [], isSuccess } = useQuery(emojiQuery);
  const searching = text.trim() !== "";
  return (
    <Autocomplete inputValue={text} onInputChange={setText}>
      <SearchField aria-label="Search emoji" autoFocus className={styles.search}>
        <Input placeholder="Search emoji" className={styles.input} />
      </SearchField>
      <ListBox aria-label="Emoji" layout="grid" className={styles.grid} data-searching={searching || undefined} onAction={(emoji) => onChoose(String(emoji))} renderEmptyState={() => isSuccess && <p className={styles.empty}>No emoji found</p>}>
        {searching
          ? searchEmoji(all, text).map(item)
          : CATEGORIES.map(([name, groups]) => (
              <ListBoxSection key={name} className={styles.section}>
                <Header className={styles.heading}>{name}</Header>
                {all.filter(({ group }) => groups.includes(group)).map(item)}
              </ListBoxSection>
            ))}
      </ListBox>
    </Autocomplete>
  );
}
