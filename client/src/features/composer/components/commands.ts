import type { SendShortcut } from "../../../bindings";
import { registerCommand } from "../../shell";

/** What the mounted composer does for its keyboard commands; read at run time. */
export interface ComposerActions {
  focus: () => void;
  canSend: () => boolean;
  send: () => void;
  canRetry: () => boolean;
  retryLast: () => void;
}

/** The send shortcut the `send_shortcut` setting names, in the command registry's grammar. */
export const sendShortcut = (setting: SendShortcut | undefined): string => (setting === "cmd_return" ? "mod+enter" : "enter");

/**
 * Registers `composer.focus` (⌘R), `composer.send` (from `send_shortcut`), and `composer.retry_last`
 * (⌘⇧R); returns their unregister. A plain Return in the text field is handled by the field itself,
 * because the registry never dispatches an unmodified key while a text field has focus.
 */
export function registerComposerCommands(actions: { current: ComposerActions }, setting: SendShortcut | undefined): () => void {
  const unregister = [
    registerCommand({ id: "composer.focus", title: "Focus Composer", scope: "global", defaultShortcut: "mod+r", run: () => actions.current.focus() }),
    registerCommand({
      id: "composer.send",
      title: "Send Message",
      scope: "composer",
      defaultShortcut: sendShortcut(setting),
      enabled: () => actions.current.canSend(),
      run: () => actions.current.send(),
    }),
    registerCommand({
      id: "composer.retry_last",
      title: "Retry Last Unsent Message",
      scope: "global",
      defaultShortcut: "mod+shift+r",
      enabled: () => actions.current.canRetry(),
      run: () => actions.current.retryLast(),
    }),
  ];
  return () => unregister.forEach((unregisterCommand) => unregisterCommand());
}
