import { useLayoutEffect, useRef, useState } from "react";
import { Button } from "react-aria-components";
import type { ParticipantId, Person_Serialize as Person } from "../../../bindings";
import { useCommand } from "../../shell";
import { formatAddresses, personName } from "../format";
import { Avatar } from "./Avatar";
import { ContactDetails } from "./ContactDetails";
import styles from "./GroupInfo.module.css";

/** Messages' Info inspector: a button for each member, then Add, beside the transcript. */
export function GroupInfo({ title, members, onClose }: { title: string; members: Person[]; onClose: () => void }) {
  const add = useCommand("conversations.add_people");
  const [participant, setParticipant] = useState<ParticipantId>();
  const person = members.find((member) => member.participant === participant);
  const panel = useRef<HTMLElement>(null);
  const close = useRef<HTMLButtonElement>(null);

  useLayoutEffect(() => {
    const previous = document.activeElement;
    const inspector = panel.current;
    close.current?.focus({ preventScroll: true });
    return () => {
      // Don't steal focus back if the reader already moved to another pane.
      if (inspector?.contains(document.activeElement) && previous instanceof HTMLElement) previous.focus({ preventScroll: true });
    };
  }, []);

  return (
    <aside
      ref={panel}
      className={styles.panel}
      aria-label="Group Info"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.repeat && !person) onClose();
      }}
    >
      <Button ref={close} className={styles.close} aria-label="Close Group Info" onPress={onClose}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m3 3 10 10M3 13 13 3" /></svg>
      </Button>
      <Avatar members={members} group size={56} />
      <h2 className={styles.title} title={title}>{title}</h2>
      <ul className={styles.members} aria-label="Group members">
        {members.map((member) => {
          const name = personName(member);
          const label = member.name ? `${name}, ${formatAddresses(member.address)}` : name;
          return (
            <li key={member.participant} title={label}>
              <Button className={styles.tile} aria-label={label} onPress={() => setParticipant(member.participant)}>
                <Avatar members={[member]} size={56} />
                <span className={styles.name}>{member.name?.trim().split(/\s+/)[0] || name}</span>
              </Button>
            </li>
          );
        })}
        <li>
          <Button className={styles.tile} onPress={add.run}>
            <span className={styles.plus}><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2 12h20M12 2v20" /></svg></span>
            Add
          </Button>
        </li>
      </ul>
      {person && <ContactDetails members={[person]} isOpen onOpenChange={(open) => { if (!open) setParticipant(undefined); }} />}
    </aside>
  );
}
