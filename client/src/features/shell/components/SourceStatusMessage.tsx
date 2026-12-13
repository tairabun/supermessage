import { useMutation } from "@tanstack/react-query";
import { commands, type SourceStatus } from "../../../bindings";
import { Button } from "../../../ui";

/** What the Messages history's status means for the user, and the action that fixes it. */
export function SourceStatusMessage({ status }: { status: SourceStatus }) {
  const open = useMutation({ mutationFn: () => commands.openSystemSettings("FullDiskAccess") });
  if (status === "Ready") return <p>Supermessage can read your Messages history.</p>;
  if (status === "NeedsFullDiskAccess") {
    return (
      <>
        <p>Required to show your conversations: Supermessage reads your Messages history from this Mac.</p>
        <ol>
          <li>Open System Settings.</li>
          <li>Turn on Supermessage under Full Disk Access. If it is missing, add the app you are running with the + button; if it is already on, turn it off and on.</li>
          <li>Come back here; this screen updates on its own. If macOS asks you to quit and reopen Supermessage, do so.</li>
        </ol>
        {open.isError && <p role="alert">System Settings could not be opened.</p>}
        <div>
          <Button onPress={() => open.mutate()}>Open System Settings</Button>
        </div>
      </>
    );
  }
  if (status === "MessagesNotSetUp") {
    return <p>Messages is not set up on this Mac. Open Messages and sign in to iMessage; Supermessage continues on its own.</p>;
  }
  if ("UnsupportedSchema" in status) {
    return <p>This version of macOS stores messages in a way this version of Supermessage cannot read. Update Supermessage.</p>;
  }
  return <p>Supermessage cannot read your Messages history right now ({status.Unreadable.code}). It keeps trying.</p>;
}
