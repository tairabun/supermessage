import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Autocomplete, Dialog, Input, Modal, ModalOverlay, TextField } from "react-aria-components";
import { onEvent } from "../../../app/events";
import { events, type Resolution, type SearchRequest, type Sort } from "../../../bindings";
import { Button } from "../../../ui";
import { formatShortcut, useCommand, useTimeZone } from "../../shell";
import { focusComposer, focusSelectedConversation, openAtMessage, selectConversation, useSelectedConversation } from "../../conversations";
import { type PaletteActions, registerSearchCommands } from "../commands";
import { parseQuery, suggestQuery } from "../queries";
import { tokenize } from "../tokens";
import { FilterChips } from "./FilterChips";
import styles from "./Palette.module.css";
import { ResultList } from "./ResultList";
import { SavedSearches, SaveSearchForm } from "./SavedSearches";

const DEBOUNCE_MS = 50;
const SORTS: Sort[] = ["Relevance", "Newest", "Oldest"];

/** A candidate the user picked, with the token's text then: an edit that changes the token drops it for good. */
type Choice = Resolution & { text: string };

function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(timer);
  }, [value, ms]);
  return debounced;
}

/**
 * The search palette (/), an overlay above the window that leaves the draft and scroll position
 * beneath it untouched. Opening first focuses the selected conversation, so closing returns focus
 * there, never to the control that opened it. Typing is parsed after 50 ms; a query without problems
 * is searched, with its typo suggestions in a separate group. ⌘F opens it scoped to the selected
 * conversation: `in:"<title>"`, pinned to that conversation so a similar title never resolves instead.
 */
export function Palette() {
  const commandPalette = useCommand("shell.commands");
  const conversation = useSelectedConversation();
  const [isOpen, setOpen] = useState(false);
  const [text, setText] = useState("");
  const [choices, setChoices] = useState<Choice[]>([]);
  const [sort, setSort] = useState<Sort>("Relevance");
  const [naming, setNaming] = useState(false);
  /** Bumped by `message-store-reset`, which remounts the results so no previous-generation hit stays on screen. */
  const [generation, setGeneration] = useState(0);

  const actions = useRef<PaletteActions>(null!);
  actions.current = {
    open: () => {
      focusSelectedConversation();
      setOpen(true);
    },
    canFind: () => conversation !== undefined,
    find: () => {
      // A `"` would end the quoted value early; the title up to it still matches as a prefix.
      const scope = `in:"${conversation!.title.split('"')[0]}"`;
      actions.current.open();
      setText(`${scope} `);
      setChoices([{ token: 0, target: { Conversation: conversation!.id }, text: scope }]);
    },
    isOpen: () => isOpen,
    canSave: () => isOpen && text.trim() !== "",
    save: () => setNaming(true),
    cycleSort: () => setSort((current) => SORTS[(SORTS.indexOf(current) + 1) % SORTS.length]!),
  };
  useEffect(() => registerSearchCommands(actions), []);
  // Runs after queries.ts has removed the reset's queries; picks name participants of the old generation.
  useEffect(
    () =>
      onEvent(events.messageStoreReset, () => {
        setChoices([]);
        setGeneration((current) => current + 1);
      }),
    [],
  );

  function changeText(value: string): void {
    setText(value);
    const next = tokenize(value);
    setChoices((current) => current.filter((choice) => next[choice.token] === choice.text));
  }

  const query = useDebounced(text, DEBOUNCE_MS);
  const tokens = tokenize(query);
  const resolved = choices.filter((choice) => tokens[choice.token] === choice.text).map(({ token, target }) => ({ token, target }));
  const zone = useTimeZone();
  const { data: parsed } = useQuery({ ...parseQuery(query, resolved, zone), enabled: isOpen && tokens.length > 0 });
  const request: SearchRequest | undefined = parsed?.problems.length === 0 ? { text: query, resolved, sort, time_zone: zone } : undefined;
  const { data: suggestions = [] } = useQuery({ ...suggestQuery(query), enabled: isOpen && request !== undefined });

  /** `opened` a result: that search is over, so the next one starts empty. Escape keeps the query to come back to. */
  function close(opened = false): void {
    setOpen(false);
    setNaming(false);
    if (opened) changeText("");
  }

  return (
    <ModalOverlay isOpen={isOpen} onOpenChange={(open) => open || close()} isDismissable className={styles.overlay}>
      <Modal className={styles.modal}>
        <Dialog aria-label="Search" className={styles.dialog} data-region="palette">
          <Autocomplete inputValue={text} onInputChange={changeText}>
            <div className={styles.top}>
              <div className={styles.bar}>
                <TextField aria-label="Search messages" className={styles.field} autoFocus>
                  <svg className={styles.glass} viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.5" /><path d="m10.5 10.5 3.5 3.5" /></svg>
                  <Input className={styles.input} placeholder="Search messages" />
                  <kbd className={styles.keycap} aria-hidden="true">esc</kbd>
                </TextField>
                <Button onPress={() => actions.current.cycleSort()}>Sort: {sort}</Button>
              </div>
              {parsed && (
                <FilterChips
                  text={query}
                  parsed={parsed}
                  onResolve={(token, target) =>
                    setChoices((current) => [...current.filter((choice) => choice.token !== token), { token, target, text: tokens[token]! }])
                  }
                />
              )}
              {request && suggestions.length > 0 && (
                <div role="group" aria-label="Did you mean" className={styles.suggestions}>
                  Did you mean
                  {suggestions.map(({ term, replacement }) => (
                    <Button
                      key={`${term}:${replacement}`}
                      onPress={() =>
                        changeText(
                          text
                            .split(/(\s+)/)
                            .map((part) => (part === term ? replacement : part))
                            .join(""),
                        )
                      }
                    >
                      {replacement}
                    </Button>
                  ))}
                </div>
              )}
            </div>
            <div className={styles.body}>
              {text.trim() === "" ? (
                <SavedSearches onPick={changeText} />
              ) : (
                request && (
                  <ResultList
                    key={`${generation}:${JSON.stringify(request)}`}
                    request={request}
                    onOpen={(hit) => {
                      openAtMessage(hit.conversation, hit.message);
                      close(true);
                    }}
                    onOpenConversation={(conversation) => {
                      selectConversation(conversation);
                      focusComposer(true);
                      close(true);
                    }}
                  />
                )
              )}
            </div>
          </Autocomplete>
          <footer className={styles.footer} aria-hidden="true">
            <span><kbd>↑↓</kbd> navigate</span><span><kbd>↩</kbd> open</span>
            {commandPalette.shortcut && <span className={styles.commandsHint}><kbd>{formatShortcut(commandPalette.shortcut)}</kbd> commands</span>}
          </footer>
          {naming && <SaveSearchForm text={text} onDone={() => setNaming(false)} />}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
