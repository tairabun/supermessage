import { getVersion } from "@tauri-apps/api/app";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../ui/tokens.css";
import { App } from "./App";
import { initCrashReports, logUncaught } from "./telemetry";
import { eventsReady } from "./events";
import { Providers } from "./providers";

window.addEventListener("error", (event) => logUncaught(event.error));
window.addEventListener("unhandledrejection", (event) => logUncaught(event.reason));

// Reporting stays off until the Shell reads the `crash_reports` setting.
void getVersion().then((version) => initCrashReports(`supermessage@${version}`));

// A rejection stays unhandled on purpose: the window stays empty rather than showing data whose
// invalidation is not wired, and the failure surfaces as an unhandled rejection.
void eventsReady().then(() =>
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <Providers>
        <App />
      </Providers>
    </StrictMode>,
  ),
);
