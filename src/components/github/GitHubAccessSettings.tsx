/**
 * Settings › GitHub access: choose between the `gh` CLI login and a restricted fine-grained
 * personal access token (kept only in the macOS Keychain), how to create that token, "Test
 * connection" (reads only, never writes) and the read-only state of a token without write access.
 */
import { useEffect, useState } from "react";
import {
  core,
  errorMessage,
  type ConnectionTest,
  type GitHubAccessMode,
  type GitHubAccessStatus,
  type GitHubStatus,
  type PullRequestRow,
  type Repository,
} from "../../lib/core";
import { setAccessStatus, useGithubAccess } from "../../lib/githubAccess";
import { Badge, Button, RichText } from "../ui";

export function GitHubAccessControls({ initialStatus }: { initialStatus: GitHubStatus | null }) {
  const access = useGithubAccess();
  const [status, setStatus] = useState<GitHubStatus | null>(initialStatus);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setStatus(initialStatus);
  }, [initialStatus]);

  const refreshStatus = () => {
    setStatus(null);
    core.githubStatus().then(setStatus, (e) => setError(errorMessage(e)));
  };

  const change = async (action: () => Promise<GitHubAccessStatus>) => {
    setBusy(true);
    setError(null);
    try {
      setAccessStatus(await action());
      refreshStatus();
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  const mode = access?.mode ?? "gh";

  return (
    <div className="mt-3 space-y-3">
      <GitHubStatusLine status={status} mode={mode} />
      {error && <p className="selectable text-sm text-danger">{error}</p>}

      <div className="divide-y divide-separator rounded-lg border border-separator">
        <div className="grid grid-cols-[9rem_1fr] gap-3 px-3 py-2 text-sm">
          <div className="text-muted">Access</div>
          <div role="radiogroup" aria-label="GitHub access" className="space-y-1">
            <ModeOption
              mode="gh"
              current={mode}
              disabled={busy || !access}
              onChoose={(next) => void change(() => core.setGithubAccessMode(next))}
              label="GitHub CLI (gh)"
              note="Uses your `gh` login (default)."
            />
            <ModeOption
              mode="pat"
              current={mode}
              disabled={busy || !access || !access.token.set}
              onChoose={(next) => void change(() => core.setGithubAccessMode(next))}
              label="Fine-grained personal access token"
              note={
                access?.token.set
                  ? "Uses the token below, scoped to the permissions you gave it."
                  : "Save a token below first."
              }
            />
          </div>
        </div>

        <TokenRow access={access} busy={busy} change={change} />
      </div>

      {access?.readOnly && (
        <div className="rounded-lg border border-warning/50 bg-warning/[0.06] px-3 py-2 text-sm">
          <p className="font-medium">Read-only mode</p>
          <p className="selectable mt-0.5 text-muted">
            <RichText text="This token has no write permission, so publishing, Send now and top-level comments are disabled. Drafts and outbox items are still saved and queued; they go out once you use a token with `Pull requests: write` (or the GitHub CLI)." />
          </p>
          <div className="mt-2">
            <Button
              disabled={busy}
              onClick={() => void change(() => core.setGithubReadOnly(false))}
            >
              Treat as writable again
            </Button>
          </div>
        </div>
      )}

      <TokenGuide />
      <TestConnection
        disabled={busy}
        readOnly={access?.readOnly ?? false}
        onMarkReadOnly={() => void change(() => core.setGithubReadOnly(true))}
      />
    </div>
  );
}

function ModeOption({
  mode,
  current,
  disabled,
  onChoose,
  label,
  note,
}: {
  mode: GitHubAccessMode;
  current: GitHubAccessMode;
  disabled: boolean;
  onChoose: (mode: GitHubAccessMode) => void;
  label: string;
  note: string;
}) {
  return (
    <label className="flex items-center gap-2">
      <input
        type="radio"
        name="github-access-mode"
        checked={current === mode}
        disabled={disabled}
        onChange={() => onChoose(mode)}
      />
      <span>{label}</span>
      <span className="text-subtle">
        <RichText text={note} />
      </span>
    </label>
  );
}

function TokenRow({
  access,
  busy,
  change,
}: {
  access: GitHubAccessStatus | null;
  busy: boolean;
  change: (action: () => Promise<GitHubAccessStatus>) => Promise<void>;
}) {
  const [draft, setDraft] = useState("");
  return (
    <div className="grid grid-cols-[9rem_1fr] gap-3 px-3 py-2 text-sm">
      <label htmlFor="github-token" className="text-muted">
        Token
      </label>
      <div className="space-y-2">
        {access?.token.set && (
          <p>
            Saved in Keychain <span className="font-mono">••••{access.token.last4}</span>
          </p>
        )}
        <form
          className="flex items-center gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (!draft.trim()) return;
            void change(() => core.saveGithubToken(draft)).then(() => setDraft(""));
          }}
        >
          <input
            id="github-token"
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder={access?.token.set ? "Paste a new token to replace it" : "github_pat_…"}
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            className="h-7 w-72 rounded-md border border-separator bg-raised px-2 font-mono text-sm"
          />
          <Button type="submit" variant="primary" disabled={busy || !draft.trim()}>
            Save
          </Button>
          {access?.token.set && (
            <Button
              variant="danger"
              disabled={busy}
              onClick={() => void change(() => core.deleteGithubToken())}
            >
              Delete
            </Button>
          )}
        </form>
        <p className="text-subtle">
          The token is stored only in the macOS Keychain, never in Reviewer's database.
        </p>
      </div>
    </div>
  );
}

function TokenGuide() {
  return (
    <details className="rounded-lg border border-separator px-3 py-2 text-sm">
      <summary className="cursor-pointer font-medium">How to create this token</summary>
      <div className="selectable mt-2 space-y-2 text-muted">
        <p>
          <RichText text="On github.com open Settings › Developer settings › Personal access tokens › Fine-grained tokens › Generate new token. Pick the repositories you review (or all of them), then give it these repository permissions and nothing else:" />
        </p>
        <ul className="list-disc space-y-0.5 pl-5">
          <li>
            <strong className="text-fg">Metadata:</strong> read (always on)
          </li>
          <li>
            <strong className="text-fg">Pull requests:</strong> read, plus write if you want to
            publish reviews, send replies and resolve threads
          </li>
          <li>
            <strong className="text-fg">Contents:</strong> read
          </li>
          <li>
            <strong className="text-fg">Checks</strong> and <strong className="text-fg">Commit statuses:</strong>{" "}
            read (for the CI summary)
          </li>
        </ul>
        <p>
          Organizations may require an owner to approve fine-grained tokens (or restrict them
          entirely): if Test connection says a repository isn't accessible, ask an admin to approve
          the token. Without write permission Reviewer runs read-only.
        </p>
      </div>
    </details>
  );
}

function TestConnection({
  disabled,
  readOnly,
  onMarkReadOnly,
}: {
  disabled: boolean;
  readOnly: boolean;
  onMarkReadOnly: () => void;
}) {
  const [repositories, setRepositories] = useState<Repository[]>([]);
  const [repositoryId, setRepositoryId] = useState<number | null>(null);
  const [pullRequests, setPullRequests] = useState<PullRequestRow[]>([]);
  const [number, setNumber] = useState("");
  const [result, setResult] = useState<ConnectionTest | "testing" | string | null>(null);

  useEffect(() => {
    core.listRepositories().then((all) => {
      setRepositories(all);
      setRepositoryId((current) => current ?? all[0]?.id ?? null);
    }, () => {});
  }, []);

  useEffect(() => {
    if (repositoryId === null) return;
    setPullRequests([]);
    setNumber("");
    core.pullRequestList(repositoryId, "allOpen").then(
      (list) => {
        setPullRequests(list.pullRequests);
        setNumber(list.pullRequests[0] ? String(list.pullRequests[0].number) : "");
      },
      () => {},
    );
  }, [repositoryId]);

  const parsed = Number.parseInt(number, 10);
  const ready = repositoryId !== null && Number.isFinite(parsed) && parsed > 0;

  const run = async () => {
    if (repositoryId === null || !ready) return;
    setResult("testing");
    try {
      setResult(await core.testGithubConnection(repositoryId, parsed));
    } catch (failure) {
      setResult(errorMessage(failure));
    }
  };

  return (
    <div className="rounded-lg border border-separator px-3 py-2 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-medium">Test connection</span>
        <select
          aria-label="Repository"
          className="h-7 rounded-md border border-separator bg-raised px-2 text-sm"
          value={repositoryId ?? ""}
          onChange={(event) => setRepositoryId(Number(event.target.value))}
        >
          {repositories.length === 0 && <option value="">No repositories yet</option>}
          {repositories.map((repository) => (
            <option key={repository.id} value={repository.id}>
              {repository.fullName}
            </option>
          ))}
        </select>
        {pullRequests.length > 0 ? (
          <select
            aria-label="Pull request"
            className="h-7 max-w-64 rounded-md border border-separator bg-raised px-2 text-sm"
            value={number}
            onChange={(event) => setNumber(event.target.value)}
          >
            {pullRequests.map((pr) => (
              <option key={pr.number} value={pr.number}>
                #{pr.number} {pr.title}
              </option>
            ))}
          </select>
        ) : (
          <input
            aria-label="Pull request number"
            inputMode="numeric"
            placeholder="PR number"
            value={number}
            onChange={(event) => setNumber(event.target.value)}
            className="h-7 w-24 rounded-md border border-separator bg-raised px-2 text-sm"
          />
        )}
        <Button disabled={disabled || !ready || result === "testing"} onClick={() => void run()}>
          {result === "testing" ? "Testing…" : "Run"}
        </Button>
      </div>
      <p className="mt-1 text-subtle">
        Runs each read operation (R1–R11) on that PR. It never writes: whether the token can write
        shows up on the first publish or send, or you can mark it read-only yourself.
      </p>

      {typeof result === "string" && result !== "testing" && (
        <p className="selectable mt-2 text-danger">{result}</p>
      )}
      {result !== null && typeof result === "object" && (
        <div className="mt-2 space-y-2">
          <ul className="divide-y divide-separator rounded-md border border-separator">
            {result.checks.map((check) => (
              <li key={check.operation} className="flex items-start gap-2 px-2 py-1.5">
                <Badge tone={check.passed ? "success" : "warning"}>
                  {check.passed ? "Pass" : "Fail"}
                </Badge>
                <span className="w-8 shrink-0 font-mono text-xs text-muted">{check.operation}</span>
                <span className="selectable min-w-0">
                  {check.name}
                  {check.message && <span className="block text-xs text-danger">{check.message}</span>}
                  {check.missingPermission && (
                    <span className="block text-xs text-warning">
                      Missing permission: {check.missingPermission}
                    </span>
                  )}
                </span>
              </li>
            ))}
          </ul>
          <p className={result.allPassed ? "text-success" : "text-warning"}>
            {result.allPassed
              ? `All reads work on ${result.repository} #${result.number}.`
              : "Some reads failed: give the token the permissions named above."}
          </p>
          {!readOnly && (
            <Button disabled={disabled} onClick={onMarkReadOnly}>
              This token can't write: switch to read-only
            </Button>
          )}
        </div>
      )}
    </div>
  );
}

function GitHubStatusLine({
  status,
  mode,
}: {
  status: GitHubStatus | null;
  mode: GitHubAccessMode;
}) {
  const via = mode === "pat" ? "with your access token" : "through the GitHub CLI";
  const [dot, text] = !status
    ? ["bg-subtle", "Checking your GitHub login…"]
    : status.state === "signedIn"
      ? ["bg-success", `Signed in as @${status.login} ${via}.`]
      : status.state === "offline"
        ? ["bg-subtle", status.message]
        : ["bg-warning", status.message];
  return (
    <p className="flex items-start gap-2 text-sm">
      <span className={`mt-1.5 h-2 w-2 shrink-0 rounded-full ${dot}`} aria-hidden />
      <span className="selectable">
        <RichText text={text} />
      </span>
    </p>
  );
}
