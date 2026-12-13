import type { ReactNode } from "react";
import styles from "./Screen.module.css";

const icons = {
  messages: <path d="M14 4C7.4 4 2 8.5 2 14c0 3 1.6 5.7 4.2 7.6-.2 1.6-1 3.2-2.2 4.4 2.6 0 4.8-1 6.3-2.3 1.2.3 2.4.4 3.7.4 6.6 0 12-4.5 12-10S20.6 4 14 4Z" />,
  contacts: (
    <>
      <circle cx="14" cy="10.5" r="5" />
      <path d="M4.5 24c1-4.6 5-7.5 9.5-7.5s8.5 2.9 9.5 7.5Z" />
    </>
  ),
  send: <path d="M25 3.5 3 12.6l7.6 2.9 9.2-7.3-6.4 8.6 5 7.7Z" />,
  accessibility: (
    <>
      <circle cx="14" cy="5.5" r="2.5" />
      <path d="m5 9.5 9 1.5 9-1.5.5 2.2-6.5 1.8V18l2.5 7.5-2.2.8L14 19l-2.3 7.3-2.2-.8L12 18v-4.5l-6.5-1.8Z" />
    </>
  ),
  report: <path d="M14 2 4 6v7c0 6.2 4.3 11.2 10 13 5.7-1.8 10-6.8 10-13V6Zm-1.6 17.2-5-5 2-2 3 3 6.2-6.2 2 2Z" />,
  warning: <path d="M14 3 1.5 25h25Zm-1.4 8h2.8l-.4 7.5h-2Zm1.4 12a1.7 1.7 0 1 1 0-3.4 1.7 1.7 0 0 1 0 3.4Z" />,
};

/** A setup screen: a centered card with an icon, a title, and, during onboarding, its step of `steps`. */
export function SetupScreen({ icon, title, step, children }: { icon: keyof typeof icons; title: string; step?: [number, number]; children: ReactNode }) {
  return (
    <main className={styles.screen}>
      <section className={styles.card} aria-labelledby="setup-title">
        {step && (
          <p className={styles.progress}>
            <span aria-hidden="true" className={styles.dots}>
              {Array.from({ length: step[1] }, (_, i) => <span key={i} data-done={i <= step[0] || undefined} />)}
            </span>
            Step {step[0] + 1} of {step[1]}
          </p>
        )}
        <svg viewBox="0 0 28 28" aria-hidden="true" className={styles.icon} data-icon={icon}>
          {icons[icon]}
        </svg>
        <h1 id="setup-title" className={styles.title}>{title}</h1>
        {children}
      </section>
    </main>
  );
}

/** Whether a permission is on; it updates as macOS reports a change, so the user never has to check again. */
export function PermissionStatus({ allowed, children }: { allowed: boolean; children: ReactNode }) {
  return (
    <p role="status" className={styles.status} data-allowed={allowed || undefined}>
      {children}
    </p>
  );
}
