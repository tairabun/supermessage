import type { ReactNode } from "react";
import { Dialog as AriaDialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import styles from "./Dialog.module.css";

/** An `alertdialog` asks for a decision: clicking outside it does not dismiss it. */
export function Dialog({
  title,
  isOpen,
  onOpenChange,
  role = "dialog",
  className,
  modalClassName,
  hideTitle = false,
  children,
}: {
  title: string;
  isOpen: boolean;
  onOpenChange: (isOpen: boolean) => void;
  role?: "dialog" | "alertdialog";
  className?: string;
  modalClassName?: string;
  hideTitle?: boolean;
  children: ReactNode;
}) {
  return (
    <ModalOverlay isOpen={isOpen} onOpenChange={onOpenChange} isDismissable={role === "dialog"} className={styles.overlay}>
      <Modal className={`${styles.modal} ${modalClassName ?? ""}`}>
        <AriaDialog role={role} className={`${styles.dialog} ${className ?? ""}`}>
          <Heading slot="title" className={hideTitle ? styles.visuallyHidden : styles.title}>
            {title}
          </Heading>
          {children}
        </AriaDialog>
      </Modal>
    </ModalOverlay>
  );
}
