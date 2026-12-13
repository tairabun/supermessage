import { useQuery } from "@tanstack/react-query";
import type { Person_Serialize as Person } from "../../../bindings";
import { Button, Dialog } from "../../../ui";
import { formatAddresses } from "../format";
import { contactsAccessQuery } from "../../shell";
import { contactDetailsQuery } from "../queries";
import { Avatar } from "./Avatar";
import styles from "./ContactDetails.module.css";

function ContactCard({ person }: { person: Person }) {
  const { data, isPending, isError, refetch } = useQuery(contactDetailsQuery(person.participant));
  return (
    <article className={styles.card} aria-label={person.name ?? person.address}>
      <div className={styles.identity}>
        <Avatar members={[person]} size={56} />
        <div><h2>{person.name ?? formatAddresses(person.address)}</h2>
          {person.name && <p>{formatAddresses(person.address)}</p>}
        </div>
      </div>
      {isPending ? <p role="status">Loading contact…</p> : isError ? (
        <div role="alert"><p>Contact details did not load.</p><Button onPress={() => void refetch()}>Retry</Button></div>
      ) : data ? (
        <dl className={styles.fields}>{data.fields.map((field, index) => (
          <div key={`${field.kind}-${index}`}><dt>{field.label}</dt><dd>{field.value}</dd></div>
        ))}</dl>
      ) : <p className={styles.hint}>No matching contact is available in Contacts.</p>}
    </article>
  );
}

export function ContactDetails({ members, isOpen, onOpenChange }: { members: Person[]; isOpen: boolean; onOpenChange: (open: boolean) => void }) {
  return <Dialog title="Contact details" isOpen={isOpen} onOpenChange={onOpenChange}>
    <ContactCards members={members} />
    <div className={styles.footer}><Button onPress={() => onOpenChange(false)}>Done</Button></div>
  </Dialog>;
}

function ContactCards({ members }: { members: Person[] }) {
  const { data: access } = useQuery(contactsAccessQuery);
  return <>
    {access && access !== "Authorized" && <p className={styles.hint}>Allow Supermessage to access Contacts in System Settings to see photos and contact details.</p>}
    {members.map((person) => <ContactCard key={person.participant} person={person} />)}
  </>;
}
