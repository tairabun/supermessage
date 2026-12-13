import { Button } from "../../../ui";
import { SetupScreen } from "./SetupScreen";
import styles from "./Screen.module.css";

/** A failed setup read stays visible and can be retried without changing local data. */
export function SetupError({ title, retry, pending }: { title: string; retry: () => void; pending: boolean }) {
  return (
    <SetupScreen icon="warning" title={title}>
      <p role="alert">Supermessage could not load this information. Your local data has not been changed.</p>
      <div className={styles.actions}>
        <Button onPress={retry} isDisabled={pending}>Try Again</Button>
      </div>
    </SetupScreen>
  );
}
