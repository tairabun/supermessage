import { useMutation, useQuery } from "@tanstack/react-query";
import { save } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import { commands, type SendShortcut } from "../../../bindings";
import { Button, Dialog, Radio, RadioGroup, Switch } from "../../../ui";
import { AssistantSettings } from "../../assistant";
import { settingsQuery, useSetSetting } from "../queries";
import { formatShortcut, useCommand } from "../registry";
import styles from "./Settings.module.css";

export function Settings({ isOpen, onOpenChange }: { isOpen: boolean; onOpenChange: (isOpen: boolean) => void }) {
  const { data: settings } = useQuery(settingsQuery);
  const { mutate } = useSetSetting();
  const shortcuts = useCommand("shell.shortcuts");
  return (
    <Dialog title="Settings" isOpen={isOpen} onOpenChange={onOpenChange}>
      {settings && (
        <>
          <RadioGroup
            label="Send messages with"
            value={settings.send_shortcut}
            onChange={(value) => mutate({ send_shortcut: value as SendShortcut })}
          >
            <Radio value="return">Return</Radio>
            <Radio value="cmd_return">⌘Return</Radio>
          </RadioGroup>
          <Switch isSelected={settings.open_at_login} onChange={(value) => mutate({ open_at_login: value })}>
            Open at login
          </Switch>
          <Switch isSelected={settings.crash_reports} onChange={(value) => mutate({ crash_reports: value })}>
            Send crash reports (never message content)
          </Switch>
          <section className={styles.section} aria-label="Assistant">
            <AssistantSettings />
          </section>
          <ReviewSetup />
          <section className={styles.section} aria-label="Keyboard shortcuts">
            <p>Change the shortcut of any command, and choose the emoji each emoji shortcut types or leaves as a tapback.</p>
            <Button onPress={shortcuts.run}>Keyboard Shortcuts…{shortcuts.shortcut && ` (${formatShortcut(shortcuts.shortcut)})`}</Button>
          </section>
          <Diagnostics />
          <DeleteLocalData />
        </>
      )}
    </Dialog>
  );
}

function ReviewSetup() {
  const setup = useSetSetting();
  return (
    <section className={styles.section} aria-label="Setup">
      <p>Review permissions and crash reports. Your index, drafts, and preferences are kept.</p>
      <Button onPress={() => setup.mutate({ onboarding_completed: false })} isDisabled={setup.isPending}>Review Setup…</Button>
      {setup.isError && <p role="alert">Setup could not be opened. Please try again.</p>}
    </section>
  );
}

/** Shows exactly what a diagnostics bundle holds, then saves it where the user chooses. */
function Diagnostics() {
  const preview = useMutation({ mutationFn: () => commands.previewDiagnostics() });
  const saving = useMutation({
    mutationFn: async () => {
      const destination = await save({ defaultPath: "Supermessage Diagnostics.zip", filters: [{ name: "Zip archive", extensions: ["zip"] }] });
      if (destination) await commands.saveDiagnostics(destination);
      return destination !== null;
    },
  });
  return (
    <section className={styles.section} aria-label="Diagnostics">
      <p>A diagnostics file holds versions, status codes, counts, and logs without message content. Nothing is sent.</p>
      {preview.data ? (
        <>
          <ul className={styles.files}>
            {preview.data.map((file) => (
              <li key={file.name}>
                <details>
                  <summary>{file.name}</summary>
                  <pre>{file.content}</pre>
                </details>
              </li>
            ))}
          </ul>
          <Button onPress={() => saving.mutate()} isDisabled={saving.isPending}>
            Save…
          </Button>
        </>
      ) : (
        <Button onPress={() => preview.mutate()} isDisabled={preview.isPending}>
          Preview Diagnostics
        </Button>
      )}
      {saving.data && <p role="status">Saved.</p>}
      {(preview.isError || saving.isError) && <p role="alert">Diagnostics could not be {preview.isError ? "assembled" : "saved"}.</p>}
    </section>
  );
}

/** Deletes Supermessage's own data after a confirmation; Messages and iCloud are never touched. */
function DeleteLocalData() {
  const [confirming, setConfirming] = useState(false);
  const remove = useMutation({ mutationFn: () => commands.deleteLocalData() });
  return (
    <section className={styles.section} aria-label="Local data">
      <Button onPress={() => setConfirming(true)}>Delete Local Data…</Button>
      <Dialog title="Delete local data?" role="alertdialog" isOpen={confirming} onOpenChange={setConfirming}>
        <p>
          This deletes Supermessage's index, drafts, pins, saved searches, the Assistant's chat, and settings on this Mac, including the Assistant's model and API key, then restarts Supermessage.
          Your messages in Messages and iCloud are not touched.
        </p>
        <div className={styles.actions}>
          <Button onPress={() => setConfirming(false)}>Cancel</Button>
          <Button onPress={() => remove.mutate()} isDisabled={remove.isPending}>
            Delete
          </Button>
        </div>
      </Dialog>
    </section>
  );
}
