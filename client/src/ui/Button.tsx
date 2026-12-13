import { Button as AriaButton, type ButtonProps } from "react-aria-components";
import styles from "./Button.module.css";

/** A push button: `primary` (the default) is filled with the accent color, `secondary` sits on the window. */
export function Button({ variant = "primary", ...props }: Omit<ButtonProps, "className"> & { variant?: "primary" | "secondary" }) {
  return <AriaButton {...props} className={styles.button} data-variant={variant} />;
}
