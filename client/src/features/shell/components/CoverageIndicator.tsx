import { useMutation, useQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { Button } from "react-aria-components";
import { commands, type HistoryProgress } from "../../../bindings";
import { contactsAccessQuery, coverageQuery, requestContactsAccess, sourceStatusQuery } from "../queries";
import { SourceStatusMessage } from "./SourceStatusMessage";
import styles from "./CoverageIndicator.module.css";

function history(progress: HistoryProgress): string | undefined {
  if (progress === "NotStarted") return "History import has not started";
  if (!progress.Running) return undefined;
  const { done_rows, total_rows } = progress.Running;
  return `Importing history, ${Math.floor((done_rows / Math.max(total_rows, 1)) * 100)}%`;
}

/** What keeps the Messages history from being fully searchable: import progress, source status, and Contacts access. */
export function CoverageIndicator() {
  const { data: coverage } = useQuery(coverageQuery);
  const { data: source } = useQuery(sourceStatusQuery);
  const { data: contacts } = useQuery(contactsAccessQuery);
  const openContacts = useMutation({ mutationFn: () => commands.openSystemSettings("Contacts") });
  const askContacts = useMutation({ mutationFn: requestContactsAccess });
  const progress = coverage && history(coverage.history);
  // Contacts macOS has never asked about (setup finished before it asked, or a new build) is asked for
  // as the window opens, so names sync without the user hunting for a control.
  const asked = useRef(false);
  const { mutate } = askContacts;
  useEffect(() => {
    if (contacts !== "NotDetermined" || asked.current) return;
    asked.current = true;
    mutate();
  }, [contacts, mutate]);
  return (
    <section className={styles.coverage} aria-label="Coverage">
      {source && source !== "Ready" && <SourceStatusMessage status={source} />}
      {progress && <p>{progress}</p>}
      {contacts === "NotDetermined" && (
        <Button className={styles.action} onPress={() => askContacts.mutate()} isDisabled={askContacts.isPending}>
          Show names from Contacts
        </Button>
      )}
      {contacts === "Denied" && (
        <Button className={styles.action} onPress={() => openContacts.mutate()}>
          Allow Contacts in System Settings
        </Button>
      )}
    </section>
  );
}
