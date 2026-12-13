import { useQuery } from "@tanstack/react-query";
import type { MessageId } from "../../../bindings";
import { formatAddresses } from "../format";
import { contextQuery } from "../queries";
import { MessageBubble, partsOf } from "./MessageBubble";
import styles from "./MessageContext.module.css";

/** Up to 10 messages either side of `message`, which is highlighted; the search palette's preview pane. */
export function MessageContext({ message }: { message: MessageId }) {
  const { data } = useQuery(contextQuery(message));
  if (!data) return null;
  return (
    <section className={styles.context} aria-label={`Messages with ${data.conversation.title}`}>
      <h2 className={styles.title}>{formatAddresses(data.conversation.title)}</h2>
      {data.messages.map((view, index) => (
        <MessageBubble
          key={view.id}
          message={view}
          previous={data.messages[index - 1]}
          next={data.messages[index + 1]}
          group={data.conversation.is_group}
          selected={view.id === data.focus ? partsOf(view)[0]?.key : undefined}
        />
      ))}
    </section>
  );
}
