import { useMutation, useQuery } from "@tanstack/react-query";
import { type FormEvent, useId, useState } from "react";
import { Input, Label, TextField } from "react-aria-components";
import { queryClient } from "../../../app/providers";
import { commands, type CommandError, type ModelSettings } from "../../../bindings";
import { Button } from "../../../ui";
import { modelQuery } from "../queries";
import styles from "./Assistant.module.css";

/** Hosted services that speak OpenAI's Chat Completions, with where each is and a model it serves. */
const PRESETS = [
  { name: "OpenAI", url: "https://api.openai.com/v1", model: "gpt-4.1-mini" },
  { name: "Anthropic", url: "https://api.anthropic.com/v1", model: "claude-sonnet-4-5" },
  { name: "Google Gemini", url: "https://generativelanguage.googleapis.com/v1beta/openai", model: "gemini-2.5-flash" },
  { name: "OpenRouter", url: "https://openrouter.ai/api/v1", model: "openai/gpt-4.1-mini" },
  { name: "Groq", url: "https://api.groq.com/openai/v1", model: "llama-3.3-70b-versatile" },
  { name: "DeepSeek", url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
];
const OTHER = "Other";

const failures: Record<string, string> = {
  "assistant.invalid_argument": "Enter the service's HTTPS URL, a model name, and an API key.",
  "assistant.keychain": "The API key could not be saved in the Keychain.",
};

/**
 * The Assistant section's content in Settings: the model the Assistant calls, as any HTTPS service
 * that speaks OpenAI's Chat Completions has it (its base URL and the model's name), and the API key
 * for it, which is kept in the Keychain and never shown again.
 */
export function AssistantSettings() {
  const { data: saved } = useQuery(modelQuery);
  // What the reader has typed; `undefined` shows what is saved.
  const [url, setUrl] = useState<string>();
  const [model, setModel] = useState<string>();
  const [key, setKey] = useState("");
  const baseUrl = url ?? saved?.base_url ?? "";
  const modelName = model ?? saved?.model ?? "";
  const preset = PRESETS.find((preset) => preset.url === baseUrl.replace(/\/+$/, ""));
  const save = useMutation<null, CommandError>({
    mutationFn: () => commands.setModel(baseUrl, modelName, key.trim() === "" ? null : key),
    onSuccess: () => {
      // Shown as saved at once, before the event brings the stored values back.
      const shown: ModelSettings = {
        base_url: baseUrl.trim().replace(/\/+$/, ""),
        model: modelName.trim(),
        has_key: key.trim() !== "" || saved?.has_key === true,
      };
      queryClient.setQueryData(modelQuery.queryKey, () => shown);
      setUrl(undefined);
      setModel(undefined);
      setKey("");
    },
  });
  const provider = useId();
  const edited = url !== undefined || model !== undefined || key !== "";
  const submit = (event: FormEvent) => {
    event.preventDefault();
    save.mutate();
  };
  return (
    <form className={styles.settings} onSubmit={submit}>
      <p>
        The Assistant answers from your messages with the model you choose: what it reads to answer is sent to that
        model&rsquo;s service, with your API key, and nowhere else. Any service with an OpenAI-compatible API works.
      </p>
      <div className={styles.field}>
        <label htmlFor={provider}>Service</label>
        <select
          id={provider}
          value={preset?.name ?? OTHER}
          onChange={(event) => {
            const chosen = PRESETS.find((preset) => preset.name === event.target.value);
            if (!chosen) return;
            setUrl(chosen.url);
            setModel(chosen.model);
          }}
        >
          {PRESETS.map((preset) => (
            <option key={preset.name}>{preset.name}</option>
          ))}
          <option>{OTHER}</option>
        </select>
      </div>
      <TextField className={styles.field} value={baseUrl} onChange={setUrl} type="url">
        <Label>Base URL</Label>
        <Input placeholder="https://api.openai.com/v1" spellCheck={false} autoCorrect="off" />
      </TextField>
      <TextField className={styles.field} value={modelName} onChange={setModel}>
        <Label>Model</Label>
        <Input placeholder={preset?.model || "The model's name at the service"} spellCheck={false} autoCorrect="off" />
      </TextField>
      <TextField className={styles.field} value={key} onChange={setKey} type="password">
        <Label>API key</Label>
        <Input placeholder={saved?.has_key ? "Saved in the Keychain" : "Your key from the service"} autoComplete="off" />
      </TextField>
      <div className={styles.buttons}>
        <Button type="submit" isDisabled={!edited || save.isPending}>Save</Button>
      </div>
      {save.isSuccess && !edited && <p role="status">Saved.</p>}
      {save.isError && <p role="alert">{failures[save.error.code] ?? "The model could not be saved."}</p>}
    </form>
  );
}
