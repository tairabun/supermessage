import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { onEvent } from "../../../app/events";
import { commands, events } from "../../../bindings";
import { registerAssistantCommands } from "../../assistant";
import { registerConversationCommands, useSelectedConversation } from "../../conversations";
import { settingsQuery, sourceStatusQuery, startupStateQuery, useSetSetting } from "../queries";
import { type CommandId, dispatchKeydown, effectiveShortcut, formatShortcut, registerCommand, runCommand, setKeyboardOverrides, useRegistry } from "../registry";
import { CommandList } from "./CommandList";
import { CoverageIndicator } from "./CoverageIndicator";
import { KeyboardShortcuts } from "./KeyboardShortcuts";
import { Layout } from "./Layout";
import { Onboarding } from "./Onboarding";
import { RecoveryScreen } from "./RecoveryScreen";
import { Settings } from "./Settings";
import { SetupError } from "./SetupError";
import styles from "./Shell.module.css";
import { UpdateBanner } from "./UpdateBanner";

// The menu bar's Commands menu runs a command the way the command list does.
onEvent(events.menuCommandSelected, (id) => runCommand(id as CommandId));

/**
 * The screen for the startup state, and the `crash_reports` and `keyboard_overrides` settings applied
 * as they load and change. Reporting is on only once settings have loaded with `crash_reports`: never
 * while they load, after a failed read, or in recovery.
 */
export function Shell({ onCrashReportsChange }: { onCrashReportsChange: (enabled: boolean) => void }) {
  const { data: startup, isError, isFetching, refetch } = useQuery(startupStateQuery);
  const ready = startup === "Ready";
  const { data: settings, isError: settingsError } = useQuery({ ...settingsQuery, enabled: ready });
  const crashReports = ready && !settingsError && settings?.crash_reports === true;
  useEffect(() => onCrashReportsChange(crashReports), [crashReports, onCrashReportsChange]);
  useEffect(() => setKeyboardOverrides(settings?.keyboard_overrides ?? {}), [settings?.keyboard_overrides]);

  if (isError) return <SetupError title="Supermessage could not start" retry={() => void refetch()} pending={isFetching} />;
  if (startup === undefined) return <p role="status">Starting Supermessage…</p>;
  return ready ? <Screen /> : <RecoveryScreen {...startup.NewerSchema} />;
}

/**
 * Onboarding until it is completed, else the main window. Full Disk Access going missing afterwards
 * (macOS withdraws every permission from an updated app, which it takes for a new one) makes
 * onboarding incomplete again, so each permission is asked for in turn there, not in the middle of use.
 */
function Screen() {
  const { data: settings, isPending, isError, isFetching, refetch } = useQuery(settingsQuery);
  const { data: source } = useQuery(sourceStatusQuery);
  const { mutate } = useSetSetting();
  const lost = settings?.onboarding_completed === true && source === "NeedsFullDiskAccess";
  useEffect(() => {
    if (lost) mutate({ onboarding_completed: false });
  }, [lost, mutate]);
  if (isError) return <SetupError title="Settings could not be loaded" retry={() => void refetch()} pending={isFetching} />;
  if (isPending) return <p role="status">Loading settings…</p>;
  return lost || settings?.onboarding_completed === false ? <Onboarding /> : <Main />;
}

/**
 * Rebuilds the menu bar's Commands menu whenever a command or its effective shortcut changes. Items show
 * the shortcut in their text but carry no key equivalent, so keydown dispatch alone handles the keyboard.
 */
function useMenuBar() {
  const { commands: registered, overrides } = useRegistry();
  useEffect(() => {
    const items = [...registered.values()].map((command) => {
      const shortcut = effectiveShortcut(command, overrides);
      return { id: command.id, title: shortcut ? `${command.title} (${formatShortcut(shortcut)})` : command.title };
    });
    commands.setMenu(items).catch(() => {});
  }, [registered, overrides]);
}

function Main() {
  const [dialog, setDialog] = useState<"settings" | "commands" | "shortcuts" | "emoji">();
  const [sidebarVisible, setSidebarVisible] = useState(true);
  useEffect(() => {
    const unregister = [
      registerCommand({ id: "shell.settings", title: "Settings…", scope: "global", defaultShortcut: "mod+,", run: () => setDialog("settings") }),
      registerCommand({ id: "shell.commands", title: "Show All Commands", scope: "global", defaultShortcut: "mod+k", run: () => setDialog("commands") }),
      registerCommand({ id: "shell.shortcuts", title: "Keyboard Shortcuts…", scope: "global", defaultShortcut: "mod+/", run: () => setDialog("shortcuts") }),
      registerCommand({ id: "shell.emoji_shortcuts", title: "Emoji Shortcuts…", scope: "global", defaultShortcut: "mod+shift+j", run: () => setDialog("emoji") }),
      registerCommand({
        id: "shell.toggle_sidebar",
        title: "Toggle Sidebar",
        scope: "global",
        defaultShortcut: "mod+ctrl+s",
        run: () => setSidebarVisible((visible) => !visible),
      }),
      registerConversationCommands(),
      registerAssistantCommands(),
    ];
    document.addEventListener("keydown", dispatchKeydown);
    return () => {
      document.removeEventListener("keydown", dispatchKeydown);
      unregister.forEach((unregisterCommand) => unregisterCommand());
    };
  }, []);
  useMenuBar();
  const conversation = useSelectedConversation();
  const close = (isOpen: boolean) => isOpen || setDialog(undefined);
  return (
    <div className={styles.main}>
      {/* Keep the first grid row present when no update is available. */}
      <div><UpdateBanner /></div>
      <Layout sidebarVisible={sidebarVisible} conversation={conversation} />
      <CoverageIndicator />
      <Settings isOpen={dialog === "settings"} onOpenChange={close} />
      <CommandList isOpen={dialog === "commands"} onOpenChange={close} />
      <KeyboardShortcuts isOpen={dialog === "shortcuts" || dialog === "emoji"} emoji={dialog === "emoji"} onOpenChange={close} />
    </div>
  );
}
