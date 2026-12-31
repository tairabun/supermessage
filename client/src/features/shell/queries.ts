import { queryOptions, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { onEvent } from "../../app/events";
import { queryClient } from "../../app/providers";
import { commands, events, type SettingUpdate, type Settings } from "../../bindings";

export const startupStateQuery = queryOptions({
  queryKey: ["app_shell", "get_startup_state"],
  queryFn: () => commands.getStartupState(),
});

/** A failed read is not retried when another component mounts, so it keeps crash reports off. */
export const settingsQuery = queryOptions({
  queryKey: ["app_shell", "get_settings"],
  queryFn: () => commands.getSettings(),
  retryOnMount: false,
});

export const sourceStatusQuery = queryOptions({
  queryKey: ["source", "get_source_status"],
  queryFn: () => commands.getSourceStatus(),
});

export const coverageQuery = queryOptions({
  queryKey: ["message_store", "get_coverage"],
  queryFn: () => commands.getCoverage(),
});

export const contactsAccessQuery = queryOptions({
  queryKey: ["message_store", "get_contacts_access"],
  queryFn: () => commands.getContactsAccess(),
});

/** macOS announces no change to Accessibility, so while it is off it is checked again every second. */
export const accessibilityQuery = queryOptions({
  queryKey: ["sending", "get_accessibility"],
  queryFn: () => commands.getAccessibility(),
  refetchInterval: (query) => (query.state.data === false ? 1000 : false),
});

/**
 * The Mac's time zone as it is now. The webview's own (`Intl`'s default) stays the zone the app
 * started in, so a Mac that moved would keep showing times in the zone it left. macOS tells the
 * webview of no change, so it is read again every minute and whenever the window becomes active.
 */
export const timeZoneQuery = queryOptions({
  queryKey: ["app_shell", "get_time_zone"],
  queryFn: () => commands.getTimeZone(),
  refetchInterval: 60_000,
  refetchOnWindowFocus: "always",
});

/** Whether `Intl` formats in `zone`; an unknown zone throws. */
function knownZone(zone: string): boolean {
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: zone });
    return true;
  } catch {
    return false;
  }
}

/** The IANA name of the zone every time is shown in: the Mac's as it is now, until it is read the webview's own. */
export function useTimeZone(): string {
  const { data } = useQuery(timeZoneQuery);
  return data && knownZone(data) ? data : Intl.DateTimeFormat().resolvedOptions().timeZone;
}

/** Never invalidated: `update-available` writes its payload here, so the event cannot trigger another check. */
export const updateQuery = queryOptions({
  queryKey: ["app_shell", "check_for_update"],
  queryFn: () => commands.checkForUpdate(),
});

onEvent(events.sourceStatusChanged, () => void queryClient.invalidateQueries({ queryKey: sourceStatusQuery.queryKey }));
onEvent(events.messageStoreCoverageChanged, () => {
  void queryClient.invalidateQueries({ queryKey: coverageQuery.queryKey });
  void queryClient.invalidateQueries({ queryKey: contactsAccessQuery.queryKey });
});
onEvent(events.messageStoreReset, () => void queryClient.invalidateQueries({ queryKey: coverageQuery.queryKey }));
onEvent(events.updateAvailable, (update) => queryClient.setQueryData(updateQuery.queryKey, update));

/** Shows the system prompt once, then refetches the access. */
export async function requestContactsAccess(): Promise<void> {
  await commands.requestContactsAccess();
  await queryClient.invalidateQueries({ queryKey: contactsAccessQuery.queryKey });
}

const setSettingKey = ["app_shell", "set_setting"];

// While a setting is being saved its local value wins; the last save to settle reconciles.
onEvent(events.settingsChanged, () => {
  if (!queryClient.isMutating({ mutationKey: setSettingKey })) void queryClient.invalidateQueries({ queryKey: settingsQuery.queryKey });
});

/**
 * Shows preference changes at once; onboarding screen changes wait for their write. Snapshots from
 * earlier saves or refetches never overwrite a save still in flight: only the last save refetches.
 */
export function useSetSetting() {
  const client = useQueryClient();
  return useMutation({
    mutationKey: setSettingKey,
    mutationFn: (update: SettingUpdate) => commands.setSetting(update),
    onMutate: async (update) => {
      await client.cancelQueries({ queryKey: settingsQuery.queryKey });
      // Screen changes must wait for persistence; a failed completion must stay on its step.
      if (!("onboarding_completed" in update)) {
        client.setQueryData(settingsQuery.queryKey, (settings): Settings | undefined => settings && { ...settings, ...update });
      }
    },
    onSuccess: (_settings, update) => {
      if ("onboarding_completed" in update) {
        client.setQueryData(settingsQuery.queryKey, (settings): Settings | undefined => settings && { ...settings, ...update });
      }
    },
    onSettled: () => {
      if (client.isMutating({ mutationKey: setSettingKey }) === 1) return client.invalidateQueries({ queryKey: settingsQuery.queryKey });
    },
  });
}
