import * as Sentry from "@sentry/react";
import type { ErrorEvent } from "@sentry/react";
import { expect, it, vi } from "vitest";
import { beforeSend, initCrashReports, logUncaught, scrub, setCrashReportsEnabled } from "./telemetry";

const logClientError = vi.hoisted(() => vi.fn(async () => null));
vi.mock("../bindings", () => ({ commands: { logClientError } }));

const phone = "+1 (415) 555-0134";
const origin = `${location.protocol}//${location.host}`;

const event: ErrorEvent = {
  type: undefined,
  event_id: "abc",
  release: "supermessage@1.0.0",
  message: `send to ${phone}`,
  breadcrumbs: [{ message: phone }],
  user: { id: phone },
  request: { url: `tauri://localhost/?q=${phone}` },
  tags: { query: phone },
  extra: { body: phone },
  contexts: { app: { app_name: phone } },
  exception: {
    values: [
      {
        type: "TypeError",
        value: `cannot read ${phone}`,
        stacktrace: {
          frames: [
            { function: "send", filename: `${origin}/assets/app.js?q=${phone}#${phone}`, lineno: 3, colno: 9, vars: { body: phone }, context_line: phone },
            { function: "inject", filename: `https://example.com/${phone}.js`, lineno: 1, colno: 1 },
            { function: "eval", filename: "<anonymous>", lineno: 1, colno: 1 },
          ],
        },
      },
    ],
  },
};

it("keeps exception types and app frames as bundle paths and drops every other string", () => {
  const scrubbed = scrub(event);
  expect(JSON.stringify(scrubbed)).not.toContain("555-0134");
  expect(scrubbed.exception?.values).toEqual([
    { type: "TypeError", stacktrace: { frames: [{ function: "send", filename: "/assets/app.js", lineno: 3, colno: 9 }] } },
  ]);
  expect(scrubbed.release).toBe("supermessage@1.0.0");
});

it("drops every event while disabled", () => {
  setCrashReportsEnabled(false);
  expect(beforeSend(event)).toBeNull();
  setCrashReportsEnabled(true);
  expect(beforeSend(event)).toEqual(scrub(event));
});

it("starts no client without a DSN", () => {
  initCrashReports("supermessage@test");
  expect(Sentry.getClient()).toBeUndefined();
});

it("logs an uncaught error as its type and app frames, and a rejected command as its code", () => {
  const error = new TypeError(`cannot read ${phone}`);
  error.stack = `send@${origin}/assets/app.js?q=${phone}:3:9\ninject@https://example.com/${phone}.js:1:1\nrender@${origin}/assets/app.js:7:2`;
  logUncaught(error);
  logUncaught({ code: "sending.busy", retryable: true });
  logUncaught(phone);
  logUncaught({ code: phone });
  logUncaught(Object.assign(new Error(), { name: `SearchError(${phone})`, stack: "" }));
  expect(logClientError.mock.calls).toEqual([
    ["TypeError", ["send /assets/app.js:3:9", "render /assets/app.js:7:2"]],
    ["sending.busy", []],
    ["string", []],
    ["object", []],
    ["object", []],
  ]);
});
