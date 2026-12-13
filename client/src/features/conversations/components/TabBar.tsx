import { useQuery } from "@tanstack/react-query";
import { Button } from "react-aria-components";
import { useCommand } from "../../shell";
import { formatAddresses } from "../format";
import { ASSISTANT, conversationQuery } from "../queries";
import { closeTab, showTab, useSelection, type Selection } from "../selection";
import styles from "./TabBar.module.css";

/**
 * The open tabs across the window's top beside the traffic lights, as Superhuman shows them, only while
 * there are two or more: each tab's conversation name with a close button on hover, the active tab on the
 * window's color, then a new-tab button. The strip between them drags the window.
 */
export function TabBar() {
  const { tabs, tab: active } = useSelection();
  const newTab = useCommand("conversations.new_tab");
  if (tabs.length < 2) return null;
  return (
    <div className={styles.bar} role="group" aria-label="Tabs" data-tauri-drag-region>
      {tabs.map((conversation, index) => (
        <Tab key={index} conversation={conversation} active={index === active} index={index} />
      ))}
      <Button className={styles.icon} aria-label="New tab" onPress={newTab.run}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3v10M3 8h10" /></svg>
      </Button>
    </div>
  );
}

function Tab({ conversation, active, index }: { conversation: Selection["tabs"][number]; active: boolean; index: number }) {
  const id = typeof conversation === "number" ? conversation : null;
  const { data } = useQuery({ ...conversationQuery(id ?? 0), enabled: id !== null });
  const title = conversation === ASSISTANT ? "Assistant" : data ? formatAddresses(data.title) : "New Tab";
  return (
    <div className={styles.tab} data-active={active || undefined}>
      <Button className={styles.icon} aria-label={`Close ${title}`} onPress={() => closeTab(index)}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m4.5 4.5 7 7m0-7-7 7" /></svg>
      </Button>
      <Button className={styles.title} aria-current={active || undefined} onPress={() => showTab(index)}>
        {title}
      </Button>
    </div>
  );
}
