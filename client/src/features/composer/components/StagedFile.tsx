import { convertFileSrc } from "@tauri-apps/api/core";
import { useState } from "react";
import styles from "./StagedFile.module.css";

const PICTURE = /\.(avif|bmp|gif|heic|heif|jpe?g|png|tiff?|webp)$/i;

export const fileName = (path: string): string => path.slice(path.lastIndexOf("/") + 1);

/** A file staged for sending: its picture when the webview can draw it, else its name. */
export function StagedFile({ path }: { path: string }) {
  const [drawn, setDrawn] = useState(PICTURE.test(path));
  const name = fileName(path);
  return drawn ? <img className={styles.picture} src={convertFileSrc(path)} alt={name} onError={() => setDrawn(false)} /> : name;
}
