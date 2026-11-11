import { useEffect, useState, type ReactNode } from "react";
import {
  editors as detectEditors,
  preferredEditor,
  preferredTerminal,
  setPreferredEditor,
  setPreferredTerminal,
  terminals as detectTerminals,
  type CatalogOperation,
  type Environment,
  type GitHubStatus,
  type TerminalApp,
  type ToolStatus,
} from "../lib/core";
import { displayPath } from "../lib/format";
import { ViewerSettings } from "./diff/ViewerSettings";
import { LlmSettingsSection } from "./llm/LlmSettings";
import { PricingSection } from "./llm/PricingSettings";
import { AuditLogSection } from "./publish/AuditLog";
import { Badge, Button, Kbd, RichText } from "./ui";
import { toggleShortcutsOverlay } from "./shortcuts/ShortcutsOverlay";

export type Loadable<T> =
  | { state: "loading" }
  | { state: "ready"; value: T }
  | { state: "error"; message: string };

export function SettingsView({
  catalog,
  environment,
  githubStatus,
  banner,
  onClose,
  onOpenUsage,
}: {
  catalog: Loadable<CatalogOperation[]>;
  environment: Environment | null;
  githubStatus: GitHubStatus | null;
  banner?: ReactNode;
  onClose: () => void;
  onOpenUsage?: () => void;
}) {
  return (
    <div className="flex h-full flex-col">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
      >
        <h1 className="text-base font-semibold">Settings</h1>
        <div className="ml-auto flex items-center gap-2">
          {onOpenUsage && <Button onClick={onOpenUsage}>LLM usage</Button>}
          <Button onClick={toggleShortcutsOverlay} title="Show keyboard shortcuts (⌘.)">
            Keyboard shortcuts <Kbd>⌘.</Kbd>
          </Button>
          <Button onClick={onClose} title="Close Settings (Esc)">
            Done
          </Button>
        </div>
      </header>
      {banner}

      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-5xl space-y-8 px-6 py-5">
          <section aria-labelledby="github-access">
            <h2 id="github-access" className="text-lg font-semibold">
              GitHub access
            </h2>
            <p className="mt-1 max-w-3xl text-muted">
              <RichText text="Reviewer reaches GitHub only through your `gh` CLI login, and only with the operations below. Reads keep your local copy current; writes happen only when you publish or send. The last column is the permission a fine-grained personal access token would need." />
            </p>
            <GitHubStatusLine status={githubStatus} />
            <CatalogTable catalog={catalog} />
            <AuditLogSection />
          </section>

          <section aria-labelledby="open-in">
            <h2 id="open-in" className="text-lg font-semibold">
              Open in
            </h2>
            <div className="mt-2 space-y-2">
              <AppSetting
                id="editor-choice"
                label="Editor"
                detect={async () => {
                  const { installed, automatic } = await detectEditors(true);
                  return { installed, automatic };
                }}
                get={preferredEditor}
                set={setPreferredEditor}
                hint="Automatic uses the editor you used most recently."
                none="no editor found"
              />
              <AppSetting
                id="terminal-choice"
                label="Terminal"
                detect={async () => {
                  const { installed, automatic } = await detectTerminals(true);
                  return { installed, automatic };
                }}
                get={preferredTerminal}
                set={setPreferredTerminal}
                hint="Automatic picks the third-party terminal you have installed, otherwise Terminal."
                none="Terminal"
              />
            </div>
          </section>
          <ViewerSettings />
          <LlmSettingsSection />
          <PricingSection />

          <section aria-labelledby="tools">
            <h2 id="tools" className="text-lg font-semibold">
              Tools and storage
            </h2>
            {environment ? (
              <EnvironmentList environment={environment} />
            ) : (
              <p className="mt-2 text-muted">Loading…</p>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}

const COLUMNS = ["Id", "Operation", "When", "API", "Access", "PAT permission"];

function CatalogTable({ catalog }: { catalog: Loadable<CatalogOperation[]> }) {
  if (catalog.state === "loading") return <p className="mt-3 text-muted">Loading…</p>;
  if (catalog.state === "error") return <p className="mt-3 text-danger">{catalog.message}</p>;
  return (
    <div className="mt-3 overflow-hidden rounded-lg border border-separator">
      <table className="w-full border-collapse text-left text-sm">
        <thead className="bg-surface text-xs text-muted">
          <tr>
            {COLUMNS.map((column) => (
              <th key={column} scope="col" className="whitespace-nowrap px-3 py-2 font-medium">
                {column}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-separator">
          {catalog.value.map((operation) => (
            <tr key={operation.id} className="align-top">
              <td className="px-3 py-2 font-mono text-xs text-muted">{operation.id}</td>
              <td className="selectable px-3 py-2">{operation.name}</td>
              <td className="px-3 py-2 text-muted">{operation.when}</td>
              <td className="selectable px-3 py-2 font-mono text-xs">{operation.api}</td>
              <td className="px-3 py-2">
                <Badge tone={operation.access === "read" ? "success" : "warning"}>
                  {operation.access === "read" ? "Read" : "Write"}
                </Badge>
              </td>
              <td className="px-3 py-2 text-muted">{operation.patPermission}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function EnvironmentList({ environment }: { environment: Environment }) {
  return (
    <dl className="mt-3 divide-y divide-separator rounded-lg border border-separator">
      <ToolRow label="git" tool={environment.git} />
      <ToolRow label="GitHub CLI" tool={environment.gh} />
      <Row label="Database">
        <span className="selectable font-mono text-xs">
          {displayPath(environment.databasePath)}
        </span>
      </Row>
      <Row label="Search PATH">
        <details>
          <summary className="text-muted">
            {environment.searchPath.split(":").filter(Boolean).length} folders, from your shell
          </summary>
          <ul className="selectable mt-1 font-mono text-xs text-muted">
            {environment.searchPath
              .split(":")
              .filter(Boolean)
              .map((dir, index) => (
                <li key={`${index}-${dir}`}>{displayPath(dir)}</li>
              ))}
          </ul>
        </details>
      </Row>
    </dl>
  );
}

function ToolRow({ label, tool }: { label: string; tool: ToolStatus }) {
  return (
    <Row label={label}>
      {tool.path ? (
        <span className="selectable font-mono text-xs">{displayPath(tool.path)}</span>
      ) : (
        <span>
          <Badge tone="warning">Not found</Badge>{" "}
          {tool.missingHint && (
            <span className="text-muted">
              <RichText text={tool.missingHint} />
            </span>
          )}
        </span>
      )}
    </Row>
  );
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[9rem_1fr] gap-3 px-3 py-2 text-sm">
      <dt className="text-muted">{label}</dt>
      <dd className="min-w-0">{children}</dd>
    </div>
  );
}

function GitHubStatusLine({ status }: { status: GitHubStatus | null }) {
  const [dot, text] = !status
    ? ["bg-subtle", "Checking your GitHub login…"]
    : status.state === "signedIn"
      ? ["bg-success", `Signed in as @${status.login} through the GitHub CLI.`]
      : status.state === "offline"
        ? ["bg-subtle", status.message]
        : ["bg-warning", status.message];
  return (
    <p className="mt-3 flex items-start gap-2 text-sm">
      <span className={`mt-1.5 h-2 w-2 shrink-0 rounded-full ${dot}`} aria-hidden />
      <span className="selectable">
        <RichText text={text} />
      </span>
    </p>
  );
}

/** Which installed app an "Open" menu item uses: automatic, or a specific one. */
function AppSetting({
  id,
  label,
  detect,
  get,
  set,
  hint,
  none,
}: {
  id: string;
  label: string;
  detect: () => Promise<{ installed: TerminalApp[]; automatic: string | null }>;
  get: () => string | null;
  set: (id: string | null) => void;
  hint: string;
  /** What "Automatic" says when nothing is detected. */
  none: string;
}) {
  const [available, setAvailable] = useState<{
    installed: TerminalApp[];
    automatic: string | null;
  } | null>(null);
  const [choice, setChoice] = useState<string | null>(() => get());

  useEffect(() => {
    // Re-detect on every visit, so a newly installed app shows up.
    detect().then(setAvailable, () => setAvailable({ installed: [], automatic: null }));
    // `detect` is a fresh closure each render; detecting once per visit is enough.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const automaticName =
    available?.installed.find((app) => app.id === available.automatic)?.name ?? none;

  return (
    <div className="flex items-center gap-3">
      <label htmlFor={id} className="w-24 text-sm text-muted">
        {label}
      </label>
      <select
        id={id}
        className="h-7 rounded-md border border-separator bg-raised px-2 text-sm"
        value={choice ?? ""}
        disabled={!available}
        onChange={(event) => {
          const value = event.target.value || null;
          setChoice(value);
          set(value);
        }}
      >
        <option value="">Automatic ({available ? automaticName : "detecting…"})</option>
        {available?.installed.map((app) => (
          <option key={app.id} value={app.id}>
            {app.name}
          </option>
        ))}
      </select>
      <p className="text-sm text-subtle">{hint}</p>
    </div>
  );
}
