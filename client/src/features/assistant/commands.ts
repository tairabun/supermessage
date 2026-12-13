import { focusComposer, showAssistant } from "../conversations";
import { registerCommand } from "../shell";

/** Registers the Assistant's command, which shows its chat with the keyboard in its message field; returns its unregister. */
export function registerAssistantCommands(): () => void {
  return registerCommand({
    id: "assistant.open",
    title: "Ask the Assistant",
    scope: "global",
    defaultShortcut: "mod+shift+k",
    run: () => {
      showAssistant();
      focusComposer(true);
    },
  });
}
