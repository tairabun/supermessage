import type { ReactNode } from "react";
import {
  RadioGroup as AriaRadioGroup,
  Label,
  RadioButton,
  RadioField,
  type RadioGroupProps,
} from "react-aria-components";
import styles from "./RadioGroup.module.css";

export function RadioGroup({ label, children, ...props }: Omit<RadioGroupProps, "className" | "children"> & { label: string; children: ReactNode }) {
  return (
    <AriaRadioGroup {...props} className={styles.group}>
      <Label>{label}</Label>
      {children}
    </AriaRadioGroup>
  );
}

export function Radio({ value, children }: { value: string; children: ReactNode }) {
  return (
    <RadioField value={value}>
      <RadioButton className={styles.radio}>
        <span className={styles.dot} />
        {children}
      </RadioButton>
    </RadioField>
  );
}
