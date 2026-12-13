import { useInfiniteQuery } from "@tanstack/react-query";
import { ListBox, ListBoxItem } from "react-aria-components";
import type { AttachmentId, AttachmentView_Serialize as AttachmentView, ConversationId, LinkId, Shared } from "../../../bindings";
import { Button, Dialog } from "../../../ui";
import { openAttachment, openLink, sharedQuery } from "../queries";
import { useAttachmentPreview } from "./AttachmentTile";
import styles from "./SharedItems.module.css";

/**
 * The conversation's shared photos and videos (⌘P) or links (⌘L), newest first; open while `kind` is set.
 * The newest is selected on open, arrows move the selection, and Return or a click opens it.
 */
export function SharedItems({ conversation, kind, onClose }: { conversation: ConversationId; kind?: Shared; onClose: () => void }) {
  return (
    <Dialog title={kind ?? ""} isOpen={kind !== undefined} onOpenChange={(open) => open || onClose()}>
      {kind && <Items conversation={conversation} kind={kind} />}
      <div className={styles.footer}><Button onPress={onClose}>Done</Button></div>
    </Dialog>
  );
}

function Items({ conversation, kind }: { conversation: ConversationId; kind: Shared }) {
  const { data, isPending, isError, refetch, hasNextPage, fetchNextPage, isFetchingNextPage } = useInfiniteQuery(sharedQuery(conversation, kind));
  if (isPending) return <p role="status">Loading {kind.toLowerCase()}…</p>;
  if (isError) return <div role="alert"><p>{kind} did not load.</p><Button onPress={() => void refetch()}>Retry</Button></div>;
  const messages = data.pages.flatMap((page) => page.messages);
  if (!messages.length) return <p className={styles.hint}>No {kind.toLowerCase()} in this conversation.</p>;
  return (
    <>
      {kind === "Photos" ? (
        // A grid layout moves the selection by what is visually above, below, and beside it.
        <ListBox aria-label={kind} className={styles.photos} layout="grid" autoFocus="first" items={messages.flatMap((message) => message.attachments)} onAction={(id) => openAttachment(id as AttachmentId)}>
          {(attachment) => <Photo attachment={attachment} />}
        </ListBox>
      ) : (
        <ListBox aria-label={kind} className={styles.links} autoFocus="first" items={messages.flatMap((message) => message.links)} onAction={(id) => openLink(id as LinkId)}>
          {(link) => {
            const title = link.title ?? link.site_name ?? link.domain;
            return (
              <ListBoxItem className={styles.link} textValue={title}>
                <strong>{title}</strong>
                <span>{link.url}</span>
              </ListBoxItem>
            );
          }}
        </ListBox>
      )}
      {hasNextPage && <Button variant="secondary" isDisabled={isFetchingNextPage} onPress={() => void fetchNextPage()}>Show More</Button>}
    </>
  );
}

/** `data-attachment` lets Space (`conversations.open_attachment`) open the selected photo as it opens a timeline tile. */
function Photo({ attachment }: { attachment: AttachmentView }) {
  const { label, preview } = useAttachmentPreview(attachment);
  return <ListBoxItem id={attachment.id} className={styles.photo} data-attachment={attachment.id} aria-label={label} textValue={label}>{preview}</ListBoxItem>;
}
