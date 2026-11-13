import clsx from "clsx";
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
import { GitHubAccessControls } from "./github/GitHubAccessSettings";
import { ViewerSettings } from "./diff/ViewerSettings";
import { LlmSettingsSection } from "./llm/LlmSettings";
import { PricingSection } from "./llm/PricingSettings";
import { AuditLogSection } from "./publish/AuditLog";
import { Badge, Button, Kbd, RichText, focusRing } from "./ui";
import { usePreference } from "./diff/preferences";

const SETTINGS_TAB = "settings.tab";
import { toggleShortcutsOverlay } from "./shortcuts/ShortcutsOverlay";

export type Loadable<T> =
  | { state: "loading" }
  | { state: "ready"; value: T }
  | { state: "error"; message: string };

/** Settings' tabs; the one shown is remembered on this Mac. */
const SETTINGS_TABS = [
  { id: "general", label: "General" },
  { id: "github", label: "GitHub" },
  { id: "audit", label: "Audit log" },
  { id: "llm", label: "LLM" },
  { id: "system", label: "System" },
] as const;
type SettingsTab = (typeof SETTINGS_TABS)[number]["id"];

/** Which tab holds a section a link asks for ("Set up in Settings › LLM"). */
function tabOf(section: string): SettingsTab | null {
  if (section.startsWith("llm")) return "llm";
  if (section === "audit-log") return "audit";
  if (section.startsWith("github")) return "github";
  if (section === "tools") return "system";
  if (section === "open-in" || section === "diff-viewer" || section.endsWith("-choice")) {
    return "general";
  }
  return null;
}

/**
 * Settings, in tabs: General (Open in, the diff viewer), GitHub (access and the operation
 * catalog), Audit log, LLM (key, model, pricing) and System (tools and storage). A link to a
 * section (`section`, e.g. from "Set up in Settings › LLM") opens its tab and scrolls to it.
 */
export function SettingsView({
  catalog,
  environment,
  githubStatus,
  banner,
  onClose,
  onOpenUsage,
  section,
}: {
  catalog: Loadable<CatalogOperation[]>;
  environment: Environment | null;
  githubStatus: GitHubStatus | null;
  banner?: ReactNode;
  onClose: () => void;
  onOpenUsage?: () => void;
  /** A section to show (its element id), with a serial so the same link works twice. */
  section?: { id: string; serial: number } | null;
}) {
  const [stored, setTab] = usePreference(SETTINGS_TAB, "general");
  const tab: SettingsTab = SETTINGS_TABS.some((t) => t.id === stored)
    ? (stored as SettingsTab)
    : "general";
  useEffect(() => {
    if (!section) return;
    const target = tabOf(section.id);
    if (target) setTab(target);
    const timer = window.setTimeout(
      () => document.getElementById(section.id)?.scrollIntoView({ block: "start" }),
      50,
    );
    return () => window.clearTimeout(timer);
  }, [section, setTab]);

  return (
    <div className="flex h-full flex-col">
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
      >
        <h1 className="text-base font-semibold">Settings</h1>
        <div className="ml-auto flex items-center gap-2">
          <Button onClick={toggleShortcutsOverlay} title="Show keyboard shortcuts (⌘.)">
            Keyboard shortcuts <Kbd>⌘.</Kbd>
          </Button>
          <Button onClick={onClose} title="Close Settings (Esc)">
            Done
          </Button>
        </div>
      </header>
      {banner}
      <div
        role="tablist"
        aria-label="Settings"
        className="flex shrink-0 items-end gap-4 border-b border-separator px-4"
      >
        {SETTINGS_TABS.map(({ id, label }) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            onClick={() => setTab(id)}
            className={clsx(
              "-mb-px inline-flex h-9 items-center border-b-2 px-0.5 text-sm",
              tab === id
                ? "border-accent font-medium text-fg"
                : "border-transparent text-muted hover:text-fg",
              focusRing,
            )}
          >
            {label}
          </button>
        ))}
      </div>

      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-5xl space-y-8 px-6 py-5">
          {tab === "github" && (
          <section aria-labelledby="github-access">
            <h2 id="github-access" className="text-lg font-semibold">
              GitHub access
            </h2>
            <p className="mt-1 max-w-3xl text-muted">
              <RichText text="Reviewer reaches GitHub only through your `gh` CLI login or a restricted personal access token, and only with the operations below. Reads keep your local copy current; writes happen only when you publish or send. The last column is the permission a fine-grained personal access token needs." />
            </p>
            <GitHubAccessControls initialStatus={githubStatus} />
            <CatalogTable catalog={catalog} />
          </section>
          )}
          {tab === "audit" && <AuditLogSection />}

          {tab === "general" && (
          <>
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
          </>
          )}
          {tab === "llm" && (
            <>
              {onOpenUsage && (
                <div className="flex justify-end">
                  <Button onClick={onOpenUsage}>Usage: what each run cost</Button>
                </div>
              )}
              <LlmSettingsSection />
              <PricingSection />
            </>
          )}

          {tab === "system" && (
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
          )}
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
