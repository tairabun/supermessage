import { useQuery } from "@tanstack/react-query";
import { convertFileSrc } from "@tauri-apps/api/core";
import type { ReactNode } from "react";
import type { AttachmentView_Serialize as AttachmentView } from "../../../bindings";
import { openAttachment, thumbnailQuery } from "../queries";
import styles from "./AttachmentTile.module.css";

const UNAVAILABLE = { NotDownloaded: "Not downloaded", Missing: "Missing" } as const;

// Quick Look can draw a document's first page, too. Only media should lose its filename to a preview.
function isMedia({ uti, name }: AttachmentView, mime: string | undefined): boolean {
  if (mime && mime !== "application/octet-stream") return /^(image|video|audio)\//.test(mime);
  if (uti === "com.adobe.pdf") return false;
  return (
    /^public\.(image|jpeg|png|heic|heif|tiff|movie|video|mpeg-4|audio|mp3|mpeg-4-audio)$/i.test(uti ?? "") ||
    /^com\.(compuserve\.gif|apple\.(quicktime-movie|coreaudio-format))$/i.test(uti ?? "") ||
    /\.(avif|bmp|gif|heic|heif|jpe?g|png|tiff?|webp|dng|m4v|mov|mp4|mpeg|mpg|avi|mkv|webm|3gp|aac|aiff?|caf|flac|m4a|mp3|ogg|opus|wav)$/i.test(name ?? "")
  );
}

function fileSize(bytes: number): string {
  if (bytes < 1000) return `${bytes} ${bytes === 1 ? "byte" : "bytes"}`;
  const unit = Math.min(4, Math.floor(Math.log10(bytes) / 3));
  return `${Number((bytes / 1000 ** unit).toFixed(1))} ${["bytes", "KB", "MB", "GB", "TB"][unit]}`;
}

function filePreview({ uti, total_bytes, availability }: AttachmentView, name: string, mime: string | undefined) {
  const dot = name.lastIndexOf(".");
  const suffix = dot > 0 ? name.slice(dot) : "";
  const pdf = uti === "com.adobe.pdf" || mime === "application/pdf";
  const type = pdf ? "PDF" : suffix.slice(1).toUpperCase();
  const fallback = mime && mime !== "application/octet-stream" ? mime : "File";
  const format = type === "PDF" ? "PDF Document" : type ? `${type} File` : fallback;
  const size = total_bytes !== null && total_bytes >= 0 ? fileSize(total_bytes) : null;
  const details = availability !== "Available" ? UNAVAILABLE[availability] : size ? `${format} · ${size}` : format;
  return {
    file: true,
    label: `${name}, ${details}`,
    preview: (
      <>
        <svg aria-hidden="true" viewBox="0 0 36 48" width="36" height="48">
          <path fill="#fafafa" d="M3 0h21l12 12v33q0 3-3 3H3q-3 0-3-3V3q0-3 3-3Z" />
          <path fill="#ccc" d="M24 0v10q0 2 2 2h10Z" />
          <path stroke="#aaa" strokeWidth="2" d="M9 18h18M9 23h18M9 28h12" />
          {type.length <= 5 && <text x="18" y="41" fill="#666" fontSize="8" textAnchor="middle">{type}</text>}
        </svg>
        <span className={styles.info}>
          <strong title={name}>
            <span>{suffix ? name.slice(0, dot) : name}</span>
            {suffix && <span>{suffix}</span>}
          </strong>
          <small>{details}</small>
        </span>
      </>
    ),
  };
}

/**
 * The attachment's accessible name and its file card, media thumbnail or labeled placeholder.
 */
export function useAttachmentPreview(attachment: AttachmentView): { label: string; preview: ReactNode; file?: boolean } {
  const { availability } = attachment;
  const mime = attachment.mime_type?.split(";")[0]?.trim().toLowerCase();
  const media = isMedia(attachment, mime);
  const { data } = useQuery({ ...thumbnailQuery(attachment.id, "Large"), enabled: media && availability === "Available" });
  const name = attachment.name || "Attachment";
  if (!media) return filePreview(attachment, name, mime);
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
  const { label, preview, file } = useAttachmentPreview(attachment);
  return (
    <div
      role="button"
      tabIndex={0}
      className={styles.tile}
      data-file={file}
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
