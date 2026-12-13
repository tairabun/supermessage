import { useQuery } from "@tanstack/react-query";
import { convertFileSrc } from "@tauri-apps/api/core";
import type { ReactNode } from "react";
import type { AttachmentView_Serialize as AttachmentView } from "../../../bindings";
import { openAttachment, thumbnailQuery } from "../queries";
import styles from "./AttachmentTile.module.css";

const UNAVAILABLE = { NotDownloaded: "Not downloaded", Missing: "Missing" } as const;

/**
 * The attachment's accessible name, and its thumbnail or a labeled placeholder while it renders,
 * when it cannot be rendered, or when the file is not downloaded or missing.
 */
export function useAttachmentPreview(attachment: AttachmentView): { label: string; preview: ReactNode } {
  const { availability } = attachment;
  const { data } = useQuery({ ...thumbnailQuery(attachment.id, "Large"), enabled: availability === "Available" });
  const name = attachment.name ?? "Attachment";
  const label = availability !== "Available" ? UNAVAILABLE[availability] : data === undefined || data === "Pending" ? "Preparing preview" : undefined;
  const preview =
    data instanceof Object ? (
      <img className={styles.image} src={convertFileSrc(data.Ready.path)} alt="" />
    ) : (
      <span className={styles.placeholder}>
        {name}
        {label && <small>{label}</small>}
      </span>
    );
  return { label: label ? `${name}, ${label}` : name, preview };
}

/**
 * The attachment's preview; click, or Space while focused (`conversations.open_attachment`), opens the original file.
 * `part` names it within its message, and `selected` shades it while ↑ and ↓ have selected it.
 */
export function AttachmentTile({ attachment, part, selected }: { attachment: AttachmentView; part: string; selected: boolean }) {
  const { label, preview } = useAttachmentPreview(attachment);
  return (
    <div
      role="button"
      tabIndex={0}
      className={styles.tile}
      data-attachment={attachment.id}
      data-part={part}
      data-focused={selected || undefined}
      aria-label={label}
      onClick={() => openAttachment(attachment.id)}
    >
      {preview}
    </div>
  );
}
