import { useMutation, useQuery } from "@tanstack/react-query";
import { commands } from "../../../bindings";
import { Button } from "../../../ui";
import { updateQuery } from "../queries";
import styles from "./UpdateBanner.module.css";

const FAILURES: Record<string, string> = {
  "app_shell.update_busy": "A message is still being sent. Try again in a moment.",
  "app_shell.update": "The update could not be downloaded. Try again later.",
};

/** Offers a newer signed version once a check or `update-available` finds one. */
export function UpdateBanner() {
  const { data: update } = useQuery(updateQuery);
  const install = useMutation({ mutationFn: () => commands.installUpdate() });
  if (!update) return null;
  const failure = install.error && (FAILURES[(install.error as { code?: string }).code ?? ""] ?? "The update could not be installed.");
  return (
    <div className={styles.banner} role="status">
      <span>Supermessage {update.version} is available.</span>
      {failure && <span role="alert">{failure}</span>}
      <Button onPress={() => install.mutate()} isDisabled={install.isPending}>
        {install.isPending ? "Installing…" : "Install and Relaunch"}
      </Button>
    </div>
  );
}
