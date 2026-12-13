import { useMutation } from "@tanstack/react-query";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { commands } from "../../../bindings";
import { Button } from "../../../ui";
import { SetupScreen } from "./SetupScreen";
import styles from "./Screen.module.css";

/** Shown when the database was upgraded by a newer Supermessage than this one. */
export function RecoveryScreen({ found, known }: { found: number; known: number }) {
  const restore = useMutation({ mutationFn: () => commands.restoreRecoveryCopy() });
  return (
    <SetupScreen icon="warning" title="A newer Supermessage opened this library">
      <p>
        The library is at version {found}, and this version of Supermessage reads up to version {known}. Install the newer
        version, or restore the copy saved before that upgrade; restoring discards Supermessage changes made since then and
        never touches your Messages history.
      </p>
      {restore.isError && <p role="alert">The saved copy could not be restored.</p>}
      <div className={styles.actions}>
        <Button variant="secondary" onPress={() => void getCurrentWindow().destroy()}>Quit</Button>
        <Button onPress={() => restore.mutate()} isDisabled={restore.isPending}>
          Restore
        </Button>
      </div>
    </SetupScreen>
  );
}
