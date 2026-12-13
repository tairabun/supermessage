import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Form, Input, Label, TextField } from "react-aria-components";
import type { CommandError } from "../../../bindings";
import { Button } from "../../../ui";
import { savedSearchesQuery, useDeleteSavedSearch, useSaveSearch } from "../queries";
import styles from "./SavedSearches.module.css";

const failure = (error: Error | null): string | undefined => (error ? ((error as unknown as CommandError).code ?? "unknown") : undefined);

/** Every saved search; choosing one runs its text. */
export function SavedSearches({ onPick }: { onPick: (text: string) => void }) {
  const { data: saved = [], isError, refetch } = useQuery(savedSearchesQuery);
  const remove = useDeleteSavedSearch();
  return (
    <section className={styles.saved} aria-label="Saved searches">
      {isError ? (
        <p className={styles.error} role="alert">
          Saved searches did not load. <Button onPress={() => void refetch()}>Retry</Button>
        </p>
      ) : (
        saved.length === 0 && <p className={styles.empty}>Type to search. ⌘S saves a search.</p>
      )}
      <ul className={styles.list}>
        {saved.map(({ id, name, text }) => (
          <li key={id} className={styles.row}>
            <Button onPress={() => onPick(text)}>{name}</Button>
            <span className={styles.text}>{text}</span>
            <Button aria-label={`Delete ${name}`} onPress={() => remove.mutate(id)}>
              Delete
            </Button>
          </li>
        ))}
      </ul>
      {remove.error && (
        <p className={styles.error} role="alert">
          Not deleted ({failure(remove.error)})
        </p>
      )}
    </section>
  );
}

/** Names `text` and saves it; a taken name keeps the form open with an error. */
export function SaveSearchForm({ text, onDone }: { text: string; onDone: () => void }) {
  const [name, setName] = useState("");
  const save = useSaveSearch();
  const code = failure(save.error);
  return (
    <Form
      className={styles.form}
      onSubmit={(event) => {
        event.preventDefault();
        if (name.trim()) save.mutate({ name: name.trim(), text }, { onSuccess: onDone });
      }}
    >
      <TextField className={styles.field} value={name} onChange={setName} autoFocus>
        <Label>Save search as</Label>
        <Input className={styles.input} />
      </TextField>
      <Button type="submit" isDisabled={save.isPending}>
        Save
      </Button>
      {code && (
        <p className={styles.error} role="alert">
          {code === "search.name_taken" ? `A saved search is already named “${name.trim()}”.` : `Not saved (${code})`}
        </p>
      )}
    </Form>
  );
}
