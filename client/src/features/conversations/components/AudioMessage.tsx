import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { queryClient } from "../../../app/providers";
import type { AttachmentId, AttachmentView_Serialize as AttachmentView } from "../../../bindings";
import { audioMessageQuery, openAttachment } from "../queries";
import { AttachmentTile } from "./AttachmentTile";
import styles from "./AudioMessage.module.css";

/** What plays audio messages, one at a time: starting another ends the one playing, and a row scrolled away plays on. */
const player = new Audio();
/** The audio message the player holds. */
let current: AttachmentId | undefined;
/** The player as of its last change: read from the player itself, its time would differ between two reads. */
let playback = { attachment: current, playing: false, time: 0 };
const IDLE = playback;
// A recording played to its end starts over the next time, as in Messages.
player.addEventListener("ended", () => (player.currentTime = 0));

const CHANGES = ["play", "pause", "timeupdate", "emptied"];
CHANGES.forEach((change) => player.addEventListener(change, () => (playback = { attachment: current, playing: !player.paused, time: player.currentTime })));
const subscribe = (listener: () => void) => {
  CHANGES.forEach((change) => player.addEventListener(change, listener));
  return () => CHANGES.forEach((change) => player.removeEventListener(change, listener));
};

/** Whether the attachment is a recording Messages made, an audio message, with its file here to play. */
export const isAudioMessage = (attachment: AttachmentView): boolean => attachment.uti === "com.apple.coreaudio-format" && attachment.availability === "Available";

/** Plays the audio message, or pauses it while it plays. One that cannot play here opens as any other file does. */
export function toggleAudioMessage(attachment: AttachmentId): void {
  const load = async () => {
    if (current === attachment) return;
    const { blob } = await queryClient.fetchQuery(audioMessageQuery(attachment));
    URL.revokeObjectURL(player.src);
    current = attachment;
    player.src = URL.createObjectURL(blob);
  };
  load()
    .then(() => (player.paused ? player.play() : player.pause()))
    .catch(() => openAttachment(attachment));
}

/** A length of time as Messages writes an audio message's: minutes and seconds, two digits each. */
const clock = (seconds: number): string => [seconds / 60, seconds % 60].map((part) => String(Math.floor(part)).padStart(2, "0")).join(":");

/**
 * An audio message as Messages draws it, in a bubble (`className`): a button that plays or pauses it,
 * its waveform, filled as far as it has played, and its length, or how far it has played. Space while
 * it is focused plays it too (`conversations.open_attachment`). `part` names it within its message, and
 * `selected` shades it while ↑ and ↓ have selected it. A recording that cannot be read is shown as any other file.
 */
export function AudioMessage({ attachment, part, selected, className }: { attachment: AttachmentView; part: string; selected: boolean; className?: string }) {
  const { data, isError } = useQuery(audioMessageQuery(attachment.id));
  const { playing, time } = useSyncExternalStore(subscribe, () => (playback.attachment === attachment.id ? playback : IDLE));
  if (isError) return <AttachmentTile attachment={attachment} part={part} selected={selected} />;
  return (
    <div role="group" aria-label="Audio message" className={className} tabIndex={-1} data-attachment={attachment.id} data-audio data-part={part} data-focused={selected || undefined}>
      <div className={styles.audio}>
        <button type="button" className={styles.play} tabIndex={-1} aria-label={playing ? "Pause" : "Play"} disabled={!data} onClick={() => toggleAudioMessage(attachment.id)}>
          <svg viewBox="0 0 12 12" aria-hidden="true">
            <path d={playing ? "M2.5 2h2.5v8H2.5zM7 2h2.5v8H7z" : "M3.5 1.5v9l7-4.5z"} />
          </svg>
        </button>
        <span className={styles.waveform} aria-hidden="true">
          {data?.peaks.map((peak, bar, { length }) => (
            <i key={bar} style={{ height: `${peak * 100}%` }} data-played={bar / length < time / data.duration || undefined} />
          ))}
        </span>
        <time>{clock(time || (data?.duration ?? 0))}</time>
      </div>
    </div>
  );
}
