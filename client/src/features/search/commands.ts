import { registerCommand } from "../shell";

/** What the mounted palette does for its keyboard commands; read at run time. */
export interface PaletteActions {
  open: () => void;
  canFind: () => boolean;
  find: () => void;
  isOpen: () => boolean;
  canSave: () => boolean;
  save: () => void;
  cycleSort: () => void;
}

/** Registers `search.open` (/), `search.find` (⌘F), `search.save` (⌘S), and `search.sort.cycle` (⌘⇧S); returns their unregister. */
export function registerSearchCommands(actions: { current: PaletteActions }): () => void {
  const unregister = [
    registerCommand({ id: "search.open", title: "Search Messages", scope: "global", defaultShortcut: "/", run: () => actions.current.open() }),
    registerCommand({
      id: "search.find",
      title: "Search This Conversation",
      scope: "global",
      defaultShortcut: "mod+f",
      enabled: () => actions.current.canFind(),
      run: () => actions.current.find(),
    }),
    registerCommand({
      id: "search.save",
      title: "Save Search",
      scope: "palette",
      defaultShortcut: "mod+s",
      enabled: () => actions.current.canSave(),
      run: () => actions.current.save(),
    }),
    registerCommand({
      id: "search.sort.cycle",
      title: "Change Search Order",
      scope: "palette",
      defaultShortcut: "mod+shift+s",
      enabled: () => actions.current.isOpen(),
      run: () => actions.current.cycleSort(),
    }),
  ];
  return () => unregister.forEach((unregisterCommand) => unregisterCommand());
}
