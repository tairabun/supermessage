import { useMutation, useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { commands } from "../../../bindings";
import { Button, Switch } from "../../../ui";
import { automationStatusQuery, requestAutomation } from "../../composer";
import { accessibilityQuery, contactsAccessQuery, requestContactsAccess, settingsQuery, sourceStatusQuery, useSetSetting } from "../queries";
import { PermissionStatus, SetupScreen } from "./SetupScreen";
import { SourceStatusMessage } from "./SourceStatusMessage";
import styles from "./Screen.module.css";

const STEPS = 5;

/**
 * Every permission Supermessage uses, one a step, each with what needs it: Full Disk Access (required),
 * then Contacts, Automation, and Accessibility (each can wait), then the crash-report notice; finishing
 * completes onboarding.
 */
export function Onboarding() {
  const [step, setStep] = useState<"access" | "contacts" | "automation" | "accessibility" | "crash_reports">("access");
  if (step === "access") return <AccessStep onContinue={() => setStep("contacts")} />;
  if (step === "contacts") return <ContactsStep onContinue={() => setStep("automation")} />;
  if (step === "automation") return <AutomationStep onContinue={() => setStep("accessibility")} />;
  if (step === "accessibility") return <AccessibilityStep onContinue={() => setStep("crash_reports")} />;
  return <CrashReportsStep />;
}

function AccessStep({ onContinue }: { onContinue: () => void }) {
  const { data: status, isPending, isError, isFetching, refetch } = useQuery({ ...sourceStatusQuery, retryOnMount: false });
  return (
    <SetupScreen icon="messages" title="Allow Full Disk Access" step={[0, STEPS]}>
      {isPending && <p role="status">Checking access to Messages…</p>}
      {isError && (
        <>
          <p role="alert">Access to Messages could not be checked.</p>
          <div>
            <Button variant="secondary" onPress={() => void refetch()} isDisabled={isFetching}>Try Again</Button>
          </div>
        </>
      )}
      {status === "Ready" ? <PermissionStatus allowed>Full Disk Access is on. Supermessage can read your Messages history.</PermissionStatus>
        : status && <SourceStatusMessage status={status} />}
      <div className={styles.actions}>
        <Button onPress={onContinue} isDisabled={isError || status !== "Ready"}>
          Continue
        </Button>
      </div>
    </SetupScreen>
  );
}

function ContactsStep({ onContinue }: { onContinue: () => void }) {
  const { data: access, isError, isFetching, refetch } = useQuery(contactsAccessQuery);
  const request = useMutation({ mutationFn: requestContactsAccess, onSuccess: onContinue });
  const open = useMutation({ mutationFn: () => commands.openSystemSettings("Contacts") });
  // Arriving here from Full Disk Access shows the macOS Contacts prompt at once, so setup is one guided path.
  const asked = useRef(false);
  const { mutate } = request;
  useEffect(() => {
    if (access !== "NotDetermined" || asked.current) return;
    asked.current = true;
    mutate();
  }, [access, mutate]);
  return (
    <SetupScreen icon="contacts" title="Show names from Contacts" step={[1, STEPS]}>
      <p>Optional, for names and photos in place of phone numbers and email addresses; your contacts never leave this Mac.</p>
      {request.isPending && <PermissionStatus allowed={false}>Choose Allow in the Contacts prompt macOS shows.</PermissionStatus>}
      {access === "Authorized" && <PermissionStatus allowed>Contacts access is on.</PermissionStatus>}
      {access === "Denied" && (
        <PermissionStatus allowed={false}>
          Contacts access is off. Turn on Supermessage under Contacts in System Settings; this screen updates on its own.
        </PermissionStatus>
      )}
      {isError && (
        <>
          <p role="alert">Contacts access could not be checked. You can try again or skip this step.</p>
          <div>
            <Button variant="secondary" onPress={() => void refetch()} isDisabled={isFetching}>Try Again</Button>
          </div>
        </>
      )}
      {request.isError && <p role="alert">Contacts access could not be requested. Try again or choose Not Now.</p>}
      {open.isError && <p role="alert">System Settings could not be opened.</p>}
      <div className={styles.actions}>
        <Button variant={access === "Authorized" ? "primary" : "secondary"} onPress={onContinue} isDisabled={request.isPending}>
          {access === "Authorized" ? "Continue" : "Not Now"}
        </Button>
        {access === "NotDetermined" && (
          <Button onPress={() => request.mutate()} isDisabled={request.isPending}>
            {request.isPending ? "Waiting for Contacts…" : "Allow Access"}
          </Button>
        )}
        {access === "Denied" && <Button onPress={() => open.mutate()}>Open System Settings</Button>}
      </div>
    </SetupScreen>
  );
}

function AutomationStep({ onContinue }: { onContinue: () => void }) {
  // macOS announces no change to Automation, so while it is off it is checked again every second.
  const { data: status, isError, isFetching, refetch } = useQuery({ ...automationStatusQuery, refetchInterval: (query) => (query.state.data === "Denied" ? 1000 : false) });
  const request = useMutation({ mutationFn: requestAutomation });
  const open = useMutation({ mutationFn: () => commands.openSystemSettings("Automation") });
  // Arriving here shows the macOS prompt once, so it is not first asked at the first send.
  const asked = useRef(false);
  const { mutate } = request;
  useEffect(() => {
    if (status !== "NotAsked" || asked.current) return;
    asked.current = true;
    mutate();
  }, [status, mutate]);
  return (
    <SetupScreen icon="send" title="Allow sending through Messages" step={[2, STEPS]}>
      <p>Needed to send messages: Supermessage asks Messages to send what you write.</p>
      {request.isPending && <PermissionStatus allowed={false}>Choose Allow in the prompt macOS shows.</PermissionStatus>}
      {status === "Granted" && <PermissionStatus allowed>Sending through Messages is on.</PermissionStatus>}
      {status === "Denied" && (
        <PermissionStatus allowed={false}>
          Sending through Messages is off. Turn on Messages under Supermessage in Automation in System Settings; this screen
          updates on its own.
        </PermissionStatus>
      )}
      {isError && (
        <>
          <p role="alert">Automation could not be checked. You can try again or skip this step.</p>
          <div>
            <Button variant="secondary" onPress={() => void refetch()} isDisabled={isFetching}>Try Again</Button>
          </div>
        </>
      )}
      {request.isError && <p role="alert">macOS could not be asked. Try again or choose Not Now.</p>}
      {open.isError && <p role="alert">System Settings could not be opened.</p>}
      <div className={styles.actions}>
        <Button variant={status === "Granted" ? "primary" : "secondary"} onPress={onContinue} isDisabled={request.isPending}>
          {status === "Granted" ? "Continue" : "Not Now"}
        </Button>
        {status === "NotAsked" && (
          <Button onPress={() => request.mutate()} isDisabled={request.isPending}>
            {request.isPending ? "Waiting for macOS…" : "Allow Access"}
          </Button>
        )}
        {status === "Denied" && <Button onPress={() => open.mutate()}>Open System Settings</Button>}
      </div>
    </SetupScreen>
  );
}

function AccessibilityStep({ onContinue }: { onContinue: () => void }) {
  const { data: allowed, isError, isFetching, refetch } = useQuery(accessibilityQuery);
  const open = useMutation({ mutationFn: () => commands.openSystemSettings("Accessibility") });
  // Arriving here shows the macOS Accessibility prompt once, so it is not first asked mid-use.
  const asked = useRef(false);
  useEffect(() => {
    if (allowed !== false || asked.current) return;
    asked.current = true;
    void commands.requestAccessibility();
  }, [allowed]);
  return (
    <SetupScreen icon="accessibility" title="Allow Accessibility" step={[3, STEPS]}>
      <p>Needed for tapbacks and replies: Supermessage chooses them in Messages for you, and uses it on nothing else.</p>
      {allowed && <PermissionStatus allowed>Accessibility is on.</PermissionStatus>}
      {allowed === false && (
        <PermissionStatus allowed={false}>
          Accessibility is off. Turn on Supermessage under Accessibility in System Settings (if it is already on, turn it off
          and on); this screen updates on its own.
        </PermissionStatus>
      )}
      {isError && (
        <>
          <p role="alert">Accessibility could not be checked. You can try again or skip this step.</p>
          <div>
            <Button variant="secondary" onPress={() => void refetch()} isDisabled={isFetching}>Try Again</Button>
          </div>
        </>
      )}
      {open.isError && <p role="alert">System Settings could not be opened.</p>}
      <div className={styles.actions}>
        <Button variant={allowed ? "primary" : "secondary"} onPress={onContinue}>
          {allowed ? "Continue" : "Not Now"}
        </Button>
        {allowed === false && <Button onPress={() => open.mutate()}>Open System Settings</Button>}
      </div>
    </SetupScreen>
  );
}

function CrashReportsStep() {
  const { data: settings } = useQuery(settingsQuery);
  const choice = useSetSetting();
  const finish = useSetSetting();
  return (
    <SetupScreen icon="report" title="Crash reports" step={[4, STEPS]}>
      <p>
        When Supermessage crashes, it sends a report with the stack trace, app version, macOS version, and Mac model. A report
        never contains message content, names, addresses, or searches. You can change this in Settings at any time.
      </p>
      <Switch isSelected={settings?.crash_reports ?? true} isDisabled={choice.isPending || finish.isPending} onChange={(value) => choice.mutate({ crash_reports: value })}>
        Send crash reports
      </Switch>
      {choice.isError && <p role="alert">Your crash-report preference could not be saved. Please choose it again.</p>}
      {finish.isError && <p role="alert">Setup could not be saved. Choose Get Started to try again.</p>}
      <div className={styles.actions}>
        <Button onPress={() => finish.mutate({ onboarding_completed: true })} isDisabled={choice.isPending || finish.isPending}>
          {finish.isPending ? "Saving setup…" : "Get Started"}
        </Button>
      </div>
    </SetupScreen>
  );
}
