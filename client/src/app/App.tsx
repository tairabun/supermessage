import { Shell } from "../features/shell";
import styles from "./App.module.css";
import { setCrashReportsEnabled } from "./telemetry";

export function App() {
  return (
    <>
      <div className={styles.titlebar} data-tauri-drag-region />
      <Shell onCrashReportsChange={setCrashReportsEnabled} />
    </>
  );
}
