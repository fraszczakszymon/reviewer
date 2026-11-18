/**
 * Settings › LLM: the Anthropic API key (kept in the macOS Keychain), the model and the prompt
 * cache TTL. Nothing here calls the API except the "Test key" button, and nothing reads the key
 * except it: what shows ("Saved in Keychain ••••abcd") is what Reviewer recorded (story 203).
 */
import { Select } from "../Select";
import { useEffect, useState } from "react";
import {
  core,
  errorMessage,
  type CacheTtl,
  type LlmKeyStatus,
  type LlmKeyTest,
  type LlmModelId,
  type LlmSettings,
  type PricingView,
} from "../../lib/core";
import { Button } from "../ui";
import { MODEL_NAMES, formatPrice } from "./format";
import { setLlmKeySet } from "./keyState";

const MODELS: LlmModelId[] = [
  "claude-opus-5-5",
  "claude-sonnet-5-5",
  "claude-haiku-5-5",
];

export function LlmSettingsSection() {
  const [key, setKey] = useState<LlmKeyStatus | null>(null);
  const [settings, setSettings] = useState<LlmSettings | null>(null);
  const [pricing, setPricing] = useState<PricingView | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    core.llmKeyStatus().then(setKey, (e) => setError(errorMessage(e)));
    core.llmSettings().then(setSettings, (e) => setError(errorMessage(e)));
    core.llmPricing().then(setPricing, (e) => setError(errorMessage(e)));
  }, []);

  const save = (next: LlmSettings) => {
    setSettings(next);
    core
      .setLlmSettings(next)
      .then(setSettings, (e) => setError(errorMessage(e)));
  };

  return (
    <section aria-labelledby="llm-settings">
      <h2 id="llm-settings" className="text-lg font-semibold">
        LLM
      </h2>
      <p className="mt-1 max-w-3xl text-muted">
        LLM runs only start when you click Generate; nothing runs automatically. The key is read
        from the Keychain only then (macOS may ask for your password once), never on opening a
        PR; without a key, Generate and Usage don't show.
      </p>
      {error && <p className="selectable mt-2 text-danger">{error}</p>}

      <div className="mt-3 divide-y divide-separator rounded-lg border border-separator">
        <ApiKeyRow
          status={key}
          onChange={(status) => {
            setKey(status);
            setLlmKeySet(status.set);
          }}
          onError={setError}
        />

        <div className="grid grid-cols-[9rem_1fr] gap-3 px-3 py-2 text-sm">
          <div className="text-muted">Model</div>
          <div role="radiogroup" aria-label="Model" className="space-y-1">
            {MODELS.map((id) => {
              const rates = pricing?.table.models[id]?.rates;
              return (
                <label key={id} className="flex items-center gap-2">
                  <input
                    type="radio"
                    name="llm-model"
                    checked={settings?.model === id}
                    disabled={!settings}
                    onChange={() =>
                      settings && save({ ...settings, model: id })
                    }
                  />
                  <span>
                    {MODEL_NAMES[id]}
                    {id === "claude-opus-5-5" && (
                      <span className="text-subtle"> (default)</span>
                    )}
                  </span>
                  {rates && (
                    <span className="text-subtle">
                      {formatPrice(rates.input)} in ·{" "}
                      {formatPrice(rates.output)} out per million tokens
                    </span>
                  )}
                </label>
              );
            })}
          </div>
        </div>

        <div className="grid grid-cols-[9rem_1fr] gap-3 px-3 py-2 text-sm">
          <label htmlFor="llm-cache-ttl" className="text-muted">
            Cache TTL
          </label>
          <div className="flex items-center gap-3">
            <Select<CacheTtl>
              id="llm-cache-ttl"
              value={settings?.cacheTtl ?? "FiveMinutes"}
              disabled={!settings}
              options={[
                { value: "FiveMinutes", label: "5 minutes (default)" },
                { value: "OneHour", label: "1 hour" },
              ]}
              onChange={(cacheTtl) => settings && save({ ...settings, cacheTtl })}
            />
            <p className="text-subtle">
              How long a run's prompt stays cached for follow-ups. A longer TTL
              costs more to write.
            </p>
          </div>
        </div>
      </div>
    </section>
  );
}

function ApiKeyRow({
  status,
  onChange,
  onError,
}: {
  status: LlmKeyStatus | null;
  onChange: (status: LlmKeyStatus) => void;
  onError: (message: string | null) => void;
}) {
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [test, setTest] = useState<LlmKeyTest | "testing" | null>(null);

  const run = async (action: () => Promise<LlmKeyStatus>) => {
    setBusy(true);
    setTest(null);
    onError(null);
    try {
      onChange(await action());
      setDraft("");
    } catch (error) {
      onError(errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  const runTest = async () => {
    setTest("testing");
    try {
      setTest(await core.testLlmKey());
    } catch (error) {
      setTest({ result: "error", message: errorMessage(error) });
    }
  };

  return (
    <div className="grid grid-cols-[9rem_1fr] gap-3 px-3 py-2 text-sm">
      <label htmlFor="llm-api-key" className="text-muted">
        Anthropic API key
      </label>
      <div className="space-y-2">
        {status?.set && (
          <p>
            Saved in Keychain{" "}
            <span className="font-mono">••••{status.last4}</span>
          </p>
        )}
        <form
          className="flex items-center gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (draft.trim()) void run(() => core.setLlmKey(draft));
          }}
        >
          <input
            id="llm-api-key"
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder={
              status?.set ? "Paste a new key to replace it" : "sk-ant-…"
            }
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            className="h-7 w-72 rounded-md border border-separator bg-raised px-2 font-mono text-sm"
          />
          <Button
            type="submit"
            variant="primary"
            disabled={busy || !draft.trim()}
          >
            Save
          </Button>
          {status?.set && (
            <>
              <Button
                disabled={busy || test === "testing"}
                onClick={() => void runTest()}
              >
                Test key
              </Button>
              <Button
                variant="danger"
                disabled={busy}
                onClick={() => void run(() => core.deleteLlmKey())}
              >
                Delete
              </Button>
            </>
          )}
        </form>
        <p aria-live="polite" className="text-subtle">
          {test === "testing" ? (
            "Testing…"
          ) : test === null ? (
            "Stored only in the macOS Keychain, never in Reviewer's database or logs. Test key sends one tiny token-count request, only when you click it."
          ) : test.result === "ok" ? (
            <span className="text-success">Key works.</span>
          ) : test.result === "invalid" ? (
            <span className="text-danger">
              Anthropic rejected this key (invalid or revoked).
            </span>
          ) : test.result === "offline" ? (
            "Couldn't reach Anthropic. You appear to be offline."
          ) : test.result === "noKey" ? (
            "No key is saved."
          ) : (
            <span className="text-danger">{test.message}</span>
          )}
        </p>
      </div>
    </div>
  );
}
