import * as Sentry from "@sentry/react";
import type { ErrorEvent, Exception } from "@sentry/react";
import { commands } from "../bindings";
import type { CommandError } from "../bindings";

/** Off until app-shell's Shell has read `crash_reports`, so an opt-out holds from the first moment. */
let enabled = false;

/** Starts `@sentry/react` once; reports nothing when the build has no DSN. */
export function initCrashReports(release: string): void {
  if (!__SENTRY_DSN__) return;
  Sentry.init({
    dsn: __SENTRY_DSN__,
    release,
    dataCollection: { userInfo: false },
    maxBreadcrumbs: 0,
    defaultIntegrations: false,
    integrations: [Sentry.globalHandlersIntegration()],
    beforeSend,
  });
}

/** Takes effect for the next event: while disabled, every event is dropped. */
export function setCrashReportsEnabled(value: boolean): void {
  enabled = value;
}

export function beforeSend(event: ErrorEvent): ErrorEvent | null {
  return enabled ? scrub(event) : null;
}

/** The path of a frame in the app's own bundle; any other location, or anything not a URL, is `undefined`. */
function appPath(filename: string | undefined): string | undefined {
  if (!filename || !URL.canParse(filename)) return undefined;
  const url = new URL(filename);
  return `${url.protocol}//${url.host}` === `${location.protocol}//${location.host}` ? url.pathname : undefined;
}

/** An exception's type and the app's own stack frames (function, bundle path, line, column). */
function scrubException({ type, stacktrace }: Exception): Exception {
  return {
    type,
    stacktrace: stacktrace && {
      frames: stacktrace.frames?.flatMap(({ function: name, filename, lineno, colno }) => {
        const path = appPath(filename);
        return path ? [{ function: name, filename: path, lineno, colno }] : [];
      }),
    },
  };
}

/**
 * Keeps exception types and the app's own stack frames plus the release; drops everything else,
 * including frames from any other location.
 */
export function scrub(event: ErrorEvent): ErrorEvent {
  return {
    type: undefined,
    event_id: event.event_id,
    timestamp: event.timestamp,
    level: event.level,
    platform: event.platform,
    release: event.release,
    exception: { values: event.exception?.values?.map(scrubException) },
  };
}

/** The shape of an error type or a command code: letters, `_` and `.` only, so no address, number or sentence passes. */
const NAME = /^[A-Za-z_.]+$/;

/**
 * Writes an uncaught error or unhandled rejection to the app's log file under the scrubber's rules:
 * the error's type, or a rejected command's code, and the app's own frames, the throw site first.
 * A type or code that is not shaped like one is logged as the thrown value's JavaScript type.
 */
export function logUncaught(thrown: unknown): void {
  const { type, stacktrace } = thrown instanceof Error ? scrubException(Sentry.exceptionFromError(Sentry.defaultStackParser, thrown)) : {};
  const name = [type, (thrown as Partial<CommandError> | null)?.code].find((value) => typeof value === "string" && NAME.test(value));
  const frames = stacktrace?.frames?.map((frame) => `${frame.function ?? "?"} ${frame.filename}:${frame.lineno}:${frame.colno}`);
  // A failure to log is dropped: reporting it would arrive back here.
  commands.logClientError(name ?? typeof thrown, frames?.reverse() ?? []).catch(() => {});
}
