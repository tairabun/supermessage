import type { Person_Serialize as Person } from "../../../bindings";
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { contactDetailsQuery } from "../queries";
import { initials } from "../format";
import styles from "./Avatar.module.css";

/** The silhouette Messages shows for someone who is not a contact. */
function Silhouette() {
  return (
    <svg viewBox="0 0 40 40" aria-hidden="true" className={styles.silhouette}>
      <circle cx="20" cy="15.5" r="7.5" />
      <path d="M20 26c-8.4 0-14.2 4.3-15.6 9.6A20 20 0 0 0 20 43a20 20 0 0 0 15.6-7.4C34.2 30.3 28.4 26 20 26Z" />
    </svg>
  );
}

function Face({ person, className }: { person: Person | undefined; className: string | undefined }) {
  const { data } = useQuery({ ...contactDetailsQuery(person?.participant ?? 0), enabled: !!person?.name });
  const [failedPhoto, setFailedPhoto] = useState<string>();
  // A cached profile outlives a revocation; without a contact name there is no photo to show.
  const photo = person?.name ? data?.photo : undefined;
  const letters = person && initials(person.name);
  // The local participant ID keeps one decorative color across every surface; no contact color is inferred.
  // Golden-angle hue steps and three lightness tiers keep nearby IDs far apart on the color wheel.
  const tone = person && `oklch(${[0.5, 0.57, 0.64][Math.abs(person.participant) % 3]} 0.14 ${(person.participant * 137.508) % 360})`;
  return <span className={className} style={tone ? { backgroundColor: tone } : undefined}>{photo && photo !== failedPhoto && /^data:image\/(png|jpeg|gif);base64,/.test(photo)
    ? <img className={styles.photo} src={photo} alt="" onError={() => setFailedPhoto(photo)} />
    : letters ?? <Silhouette />}</span>;
}

/** The Assistant's picture, where a person's is: a sparkle on the color of the reader's own bubbles. */
export function AssistantAvatar({ size = 40 }: { size?: 28 | 40 }) {
  return (
    <span className={styles.avatar} data-size={size} aria-hidden="true">
      <span className={styles.face} style={{ backgroundColor: "var(--color-bubble-imessage)" }}>
        <svg viewBox="0 0 40 40" className={styles.silhouette}>
          <path d="M20 9c1 6.5 4.5 10 11 11-6.5 1-10 4.5-11 11-1-6.5-4.5-10-11-11 6.5-1 10-4.5 11-11Z" />
        </svg>
      </span>
    </span>
  );
}

/**
 * A conversation's picture: a contact's initials, a silhouette for an address with no contact name,
 * or two overlapping faces for a group. Decorative; the title beside it names the conversation.
 */
export function Avatar({ members, group = false, size = 40 }: { members: Person[]; group?: boolean; size?: 28 | 30 | 40 | 44 | 56 }) {
  return (
    <span className={styles.avatar} data-size={size} aria-hidden="true">
      {group && members.length > 1 ? (
        <>
          <Face person={members[0]} className={styles.back} />
          <Face person={members[1]} className={styles.front} />
        </>
      ) : (
        <Face person={members[0]} className={styles.face} />
      )}
    </span>
  );
}
