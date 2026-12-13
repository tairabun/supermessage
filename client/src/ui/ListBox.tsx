import {
  ListBox as AriaListBox,
  ListBoxItem as AriaListBoxItem,
  type ListBoxItemProps,
  type ListBoxProps,
} from "react-aria-components";
import styles from "./ListBox.module.css";

export function ListBox<T extends object>(props: Omit<ListBoxProps<T>, "className">) {
  return <AriaListBox {...props} className={styles.listBox} />;
}

export function ListBoxItem<T extends object>(props: Omit<ListBoxItemProps<T>, "className">) {
  return <AriaListBoxItem {...props} className={styles.item} />;
}
