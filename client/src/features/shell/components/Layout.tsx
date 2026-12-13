import type { ConversationKey, Person_Serialize as Person, Service } from "../../../bindings";
import { useEffect, useState } from "react";
import { AssistantChat, AssistantComposer, useAssistantRow } from "../../assistant";
import { AddPeople, Composer, NewMessage, useUnsent } from "../../composer";
import { ConversationHeader, EmojiShortcutHints, listAssistant, Sidebar, TabBar, Timeline, useSelection } from "../../conversations";
import { Palette } from "../../search";
import styles from "./Layout.module.css";

/** The selected conversation's key, its chats' services, newest first, and its members (a `ConversationSummary` fits). */
export interface SelectedConversation {
  key: ConversationKey;
  services: Service[];
  members: Person[];
}

/** The timeline, with the selected conversation's sends on their way after its newest message; a change in them renders it alone. */
function SelectedTimeline({ conversation }: { conversation?: SelectedConversation }) {
  return <Timeline unsent={useUnsent(conversation)} />;
}

/**
 * The window as the design lays it out: the tab bar across the top when there are tabs, then the flush
 * conversation sidebar beside the selected conversation's header, timeline (its sends on their way after its newest message), and composer, or a New Message
 * in place of the timeline and composer, and Add People over a group while people are added to it. The
 * Assistant's chat is listed among the conversations, and shows in a conversation's place as one does: its
 * messages where the timeline is and its message field where the composer is. `data-region` names the command scope a focused element is in.
 */
export function Layout({ sidebarVisible, conversation }: { sidebarVisible: boolean; conversation?: SelectedConversation }) {
  const [active, setActive] = useState(true);
  const { newMessage, assistant } = useSelection();
  const row = useAssistantRow();
  useEffect(() => listAssistant(row), [row]);
  useEffect(() => {
    const focus = () => setActive(true);
    const blur = () => setActive(false);
    window.addEventListener("focus", focus);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("focus", focus);
      window.removeEventListener("blur", blur);
    };
  }, []);
  return (
    <div className={styles.window} data-sidebar={sidebarVisible || undefined} data-inactive={!active || undefined}>
      {/* Empty with one tab, so the layout below can tell whether the tab bar holds the traffic lights. */}
      <div className={styles.tabs}><TabBar /></div>
      {sidebarVisible && (
        <nav className={styles.sidebar} data-region="sidebar" aria-label="Conversations">
          <Sidebar />
        </nav>
      )}
      <main className={styles.conversation}>
        <ConversationHeader />
        <AddPeople />
        {newMessage ? (
          <section className={styles.newMessage} data-region="composer" aria-label="New Message">
            <NewMessage />
          </section>
        ) : (
          <>
            <section className={styles.timeline} data-region="timeline" aria-label="Timeline">
              {assistant ? <AssistantChat /> : <SelectedTimeline conversation={conversation} />}
            </section>
            <section className={styles.composer} data-region="composer" aria-label="Composer">
              {assistant ? <AssistantComposer /> : conversation && <Composer conversation={conversation.key} services={conversation.services} members={conversation.members} />}
              <EmojiShortcutHints />
            </section>
          </>
        )}
      </main>
      <div data-region="palette" hidden>
        <Palette />
      </div>
    </div>
  );
}
