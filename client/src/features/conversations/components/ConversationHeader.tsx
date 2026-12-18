import { formatAddresses } from "../format";
import { useEffect, useState } from "react";
import { Button } from "react-aria-components";
import type { ConversationId, Shared } from "../../../bindings";
import { formatShortcut, useCommand } from "../../shell";
import { registerHeaderCommands } from "../commands";
import { useSelectedConversation, useSelection } from "../selection";
import { AssistantAvatar, Avatar } from "./Avatar";
import { ContactDetails } from "./ContactDetails";
import { GroupInfo } from "./GroupInfo";
import { SharedItems } from "./SharedItems";
import styles from "./ConversationHeader.module.css";

/**
 * As Messages draws the top of a conversation: New Message on the left, the selected conversation's
 * picture over its name in the middle, and its details and search actions on the right; the Assistant's
 * chat has its own picture and name there, and search alone. It stands in for the window's hidden title
 * bar, so dragging it moves the window.
 */
export function ConversationHeader() {
  const conversation = useSelectedConversation();
  const { newMessage, assistant } = useSelection();
  const search = useCommand("search.open");
  const compose = useCommand("conversations.new_message");
  const add = useCommand("conversations.add_people");
  const [panel, setPanel] = useState<"Details" | Shared>();
  const [infoFor, setInfoFor] = useState<ConversationId>();
  const infoOpen = infoFor !== undefined && infoFor === conversation?.id;
  const info = useCommand("conversations.group_info");
  const title = conversation ? formatAddresses(conversation.title) : "Assistant";
  useEffect(() => {
    setPanel(undefined);
    setInfoFor(undefined);
  }, [conversation?.id]);
  useEffect(() => registerHeaderCommands(setPanel, (id) => setInfoFor((open) => open === id ? undefined : id)), []);
  return (
    <>
      <header className={styles.header} data-tauri-drag-region>
        <Button className={styles.button} aria-label="New Message" onPress={compose.run}>
          <svg viewBox="0 0 16 16" aria-hidden="true">
            <path d="M13 9v3.5a1.5 1.5 0 0 1-1.5 1.5h-8A1.5 1.5 0 0 1 2 12.5v-8A1.5 1.5 0 0 1 3.5 3H7" />
            <path d="m11.75 2.25 2 2L8 10H6V8Z" />
          </svg>
        </Button>
        {newMessage && <h1 className={styles.identity}><span className={styles.title}>New Message</span></h1>}
        {(conversation || assistant) && !newMessage && (
          <>
            {conversation?.is_group ? (
              <h1 className={styles.group} aria-label={title} title={info.shortcut ? `Show Group Info (${formatShortcut(info.shortcut)})` : "Show Group Info"}>
                <Button
                  className={styles.trigger}
                  aria-label="Show Group Info"
                  aria-expanded={infoOpen}
                  onPress={info.run}
                >
                  <Avatar members={conversation.members} group size={28} />
                  <span className={styles.title}>{title}</span>
                </Button>
              </h1>
            ) : (
              <div className={styles.identity}>
                {conversation ? <Avatar members={conversation.members} size={28} /> : <AssistantAvatar size={28} />}
                <h1 className={styles.title}>{title}</h1>
              </div>
            )}
            <div className={styles.actions}>
              {conversation && (
                <>
                  <Button className={styles.button} aria-label="Add People" onPress={add.run}>
                    <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="6.5" cy="5.5" r="2.5" /><path d="M2 13.5a4.5 4.5 0 0 1 9 0M12.5 5v4M10.5 7h4" /></svg>
                  </Button>
                  <Button className={styles.button} aria-label="Contact details" onPress={() => setPanel("Details")}>
                    <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6" /><path d="M8 7v4M8 4.5v.5" /></svg>
                  </Button>
                </>
              )}
              <Button className={styles.button} aria-label="Search messages" onPress={search.run}>
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <circle cx="7" cy="7" r="4.5" /><path d="m10.5 10.5 3.5 3.5" />
                </svg>
              </Button>
            </div>
            {conversation && <ContactDetails members={conversation.members} isOpen={panel === "Details"} onOpenChange={(open) => setPanel(open ? "Details" : undefined)} />}
            {conversation && <SharedItems conversation={conversation.id} kind={panel === "Details" ? undefined : panel} onClose={() => setPanel(undefined)} />}
          </>
        )}
      </header>
      {infoOpen && conversation?.is_group && <GroupInfo title={title} members={conversation.members} onClose={info.run} />}
    </>
  );
}
