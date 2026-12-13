import type { ReactNode } from "react";
import { SwitchButton, SwitchField, type SwitchFieldProps } from "react-aria-components";
import styles from "./Switch.module.css";

export function Switch({ children, ...props }: Omit<SwitchFieldProps, "className" | "children"> & { children: ReactNode }) {
  return (
    <SwitchField {...props}>
      <SwitchButton className={styles.switch}>
        <span className={styles.track} />
        {children}
      </SwitchButton>
    </SwitchField>
  );
}
