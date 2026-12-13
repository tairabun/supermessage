import type { SearchHit_Serialize as SearchHit } from "../../../bindings";
import { MessageContext } from "../../conversations";
import styles from "./PreviewPane.module.css";

/** The messages around the active hit; a recently deleted one is labeled, since it opens only here. */
export function PreviewPane({ hit }: { hit?: SearchHit }) {
  return (
    <aside className={styles.preview} aria-label="Preview">
      {hit?.recently_deleted && <p className={styles.deleted}>Recently deleted in Messages</p>}
      {hit && <MessageContext message={hit.message} />}
    </aside>
  );
}
