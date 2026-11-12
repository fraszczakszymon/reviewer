import clsx from "clsx";
import { useEffect, useState, type FormEvent } from "react";
import {
  core,
  errorMessage,
  type MatchScope,
  type NoiseFile,
  type NoiseSettings,
  type NoiseSource,
  type Repository,
  type TestSettings,
} from "../../lib/core";
import { bumpNoiseVersion } from "../../lib/noiseVersion";
import { useFollowedPrsOf } from "../prs/sync";
import { Badge, Button, focusRing } from "../ui";
/**
 * The repository's Settings tab: noise files, test files (the Guided view's only per-repository
 * input) and how applied state matches across PRs.
 */
export function RepositorySettings({
  repository,
  onError,
}: {
  repository: Repository;
  onError: (error: unknown) => void;
}) {
  return (
    <div className="space-y-8">
      <NoiseSection repository={repository} onError={onError} />
      <TestFilesSection repository={repository} onError={onError} />
      <AppliedStateSection repository={repository} onError={onError} />
    </div>
  );
}

function NoiseSection({
  repository,
  onError,
}: {
  repository: Repository;
  onError: (error: unknown) => void;
}) {
  const [settings, setSettings] = useState<NoiseSettings | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setSettings(null);
    core.noiseSettings(repository.id).then(
      (loaded) => !cancelled && setSettings(loaded),
      (error) => !cancelled && onError(error),
    );
    return () => {
      cancelled = true;
    };
  }, [repository.id, onError]);

  // Saves, then tells open diffs of this repository to reload.
  const save = async (next: () => Promise<NoiseSettings>) => {
    setBusy(true);
    try {
      setSettings(await next());
      bumpNoiseVersion(repository.id);
    } catch (error) {
      onError(error);
    } finally {
      setBusy(false);
    }
  };

  const edit = (patch: Partial<Pick<NoiseSettings, "patterns" | "optOuts">>) => {
    if (settings) void save(() => core.setNoiseSettings(repository.id, { ...settings, ...patch }));
  };

  const customised =
    settings !== null && (settings.patterns.length > 0 || settings.optOuts.length > 0);

  return (
    <section aria-labelledby="noise-files" className="space-y-3">
      <div className="flex items-center gap-2">
        <h2 id="noise-files" className="text-sm font-semibold text-muted">
          Noise files
        </h2>
        <Button
          className="ml-auto"
          disabled={busy || !customised}
          onClick={() => void save(() => core.resetNoiseSettings(repository.id))}
          title="Remove your patterns and opt-outs"
        >
          Reset to defaults
        </Button>
      </div>
      <p className="text-sm text-muted">
        Noise files are collapsed in the diff and count as a single change block, so they don't
        drown out real changes. A file is noise when <code>.gitattributes</code> marks it{" "}
        <code>linguist-generated</code> or <code>-diff</code>, or when it matches a built-in
        pattern (lockfiles, snapshots, minified files) or one of your patterns. Migrations are
        never noise. Changing these rules changes change block identities, so blocks you applied
        to a file under the old rules may need applying again.
      </p>
      {settings === null ? (
        <p className="text-sm text-subtle">Loading…</p>
      ) : (
        <>
          <PatternList
            title="Your noise patterns"
            hint="Extra globs that make a file noise, such as docs/api/*.json or gen/."
            patterns={settings.patterns}
            disabled={busy}
            onChange={(patterns) => edit({ patterns })}
          />
          <PatternList
            title="Never noise"
            hint="Globs that are never noise, even when a built-in or your own pattern matches, such as Cargo.lock."
            patterns={settings.optOuts}
            disabled={busy}
            onChange={(optOuts) => edit({ optOuts })}
          />
          <details className="rounded-lg border border-separator px-3 py-2 text-sm">
            <summary className="cursor-pointer text-muted">
              Built-in patterns ({settings.defaultPatterns.length})
            </summary>
            <ul className="mt-2 flex flex-wrap gap-1.5">
              {settings.defaultPatterns.map((pattern) => (
                <li key={pattern}>
                  <Badge>
                    <span className="font-mono">{pattern}</span>
                  </Badge>
                </li>
              ))}
            </ul>
          </details>
          <NoisePreview repository={repository} settings={settings} />
        </>
      )}
    </section>
  );
}

/** Extra test-file globs: tests, fakes, fixtures and factories the built-in globs miss. */
function TestFilesSection({
  repository,
  onError,
}: {
  repository: Repository;
  onError: (error: unknown) => void;
}) {
  const [settings, setSettings] = useState<TestSettings | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    setSettings(null);
    core.testSettings(repository.id).then(
      (loaded) => !cancelled && setSettings(loaded),
      (error) => !cancelled && onError(error),
    );
    return () => {
      cancelled = true;
    };
  }, [repository.id, onError]);

  // Saves, then tells open Guided views of this repository to rebuild.
  const save = async (globs: string[]) => {
    setBusy(true);
    try {
      setSettings(await core.setTestSettings(repository.id, globs));
      bumpNoiseVersion(repository.id);
    } catch (error) {
      onError(error);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-labelledby="test-files" className="space-y-3">
      <h2 id="test-files" className="text-sm font-semibold text-muted">
        Test files
      </h2>
      <p className="text-sm text-muted">
        The Guided view puts each test right after the code it tests. Test files are recognised
        by the built-in globs for the common ecosystems; add your own conventions here, such as a
        folder of factories (<code>seed/**</code>).
      </p>
      {settings === null ? (
        <p className="text-sm text-subtle">Loading…</p>
      ) : (
        <>
          <PatternList
            title="Your test globs"
            hint="Extra globs that mark test files, fakes, fixtures or factories."
            patterns={settings.globs}
            disabled={busy}
            onChange={(globs) => void save(globs)}
          />
          <details className="rounded-lg border border-separator px-3 py-2 text-sm">
            <summary className="cursor-pointer text-muted">
              Built-in globs ({settings.defaultGlobs.length})
            </summary>
            <ul className="mt-2 flex flex-wrap gap-1.5">
              {settings.defaultGlobs.map((glob) => (
                <li key={glob}>
                  <Badge>
                    <span className="font-mono">{glob}</span>
                  </Badge>
                </li>
              ))}
            </ul>
          </details>
        </>
      )}
    </section>
  );
}

function PatternList({
  title,
  hint,
  patterns,
  disabled,
  onChange,
}: {
  title: string;
  hint: string;
  patterns: string[];
  disabled: boolean;
  onChange: (patterns: string[]) => void;
}) {
  const [draft, setDraft] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const pattern = draft.trim();
    if (!pattern) return;
    if (!patterns.includes(pattern)) onChange([...patterns, pattern]);
    setDraft("");
  };
  return (
    <div className="rounded-lg border border-separator">
      <div className="border-b border-separator px-3 py-2">
        <h3 className="text-sm font-medium">{title}</h3>
        <p className="text-xs text-muted">{hint}</p>
      </div>
      {patterns.length === 0 ? (
        <p className="px-3 py-2 text-sm text-subtle">None.</p>
      ) : (
        <ul className="divide-y divide-separator">
          {patterns.map((pattern) => (
            <li key={pattern} className="flex items-center gap-2 px-3 py-1.5">
              <span className="selectable truncate font-mono text-sm">{pattern}</span>
              <button
                type="button"
                disabled={disabled}
                aria-label={`Remove ${pattern}`}
                onClick={() => onChange(patterns.filter((p) => p !== pattern))}
                className={clsx(
                  "ml-auto rounded px-1.5 text-sm text-muted hover:text-danger disabled:opacity-50",
                  focusRing,
                )}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
      <form onSubmit={submit} className="flex gap-2 border-t border-separator px-3 py-2">
        <input
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          aria-label={`Add to ${title.toLowerCase()}`}
          placeholder="Add a pattern…"
          spellCheck={false}
          className={clsx(
            "h-7 min-w-0 flex-1 rounded-md border border-separator bg-raised px-2 font-mono text-sm",
            focusRing,
          )}
        />
        <Button type="submit" disabled={disabled || draft.trim() === ""}>
          Add
        </Button>
      </form>
    </div>
  );
}

/** Pick a followed PR of this repository and see which of its files are noise, and why. */
function NoisePreview({
  repository,
  settings,
}: {
  repository: Repository;
  settings: NoiseSettings;
}) {
  const followed = useFollowedPrsOf(repository.id);
  const numbers = [...followed.keys()].sort((a, b) => b - a);
  const [chosen, setChosen] = useState<number | null>(null);
  const number = chosen !== null && followed.has(chosen) ? chosen : (numbers[0] ?? null);
  const [files, setFiles] = useState<NoiseFile[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  useEffect(() => {
    if (number === null) return;
    let cancelled = false;
    core.noisePreview(repository.id, number).then(
      (result) => {
        if (cancelled) return;
        setFiles(result);
        setFailure(null);
      },
      (error) => {
        if (cancelled) return;
        setFiles(null);
        setFailure(errorMessage(error));
      },
    );
    return () => {
      cancelled = true;
    };
  }, [repository.id, number, settings]);

  return (
    <div className="rounded-lg border border-separator">
      <div className="flex items-center gap-2 border-b border-separator px-3 py-2">
        <h3 className="text-sm font-medium">Preview</h3>
        {numbers.length > 0 && (
          <select
            aria-label="Followed pull request to preview"
            value={number ?? ""}
            onChange={(event) => setChosen(Number(event.target.value))}
            className={clsx(
              "ml-auto h-7 min-w-0 max-w-sm rounded-md border border-separator bg-raised px-2 text-sm",
              focusRing,
            )}
          >
            {numbers.map((n) => (
              <option key={n} value={n}>
                #{n} {followed.get(n)?.title}
              </option>
            ))}
          </select>
        )}
      </div>
      {number === null ? (
        <p className="px-3 py-2 text-sm text-subtle">
          Follow a pull request of this repository to preview which of its files are noise.
        </p>
      ) : failure ? (
        <p className="px-3 py-2 text-sm text-danger">{failure}</p>
      ) : files === null ? (
        <p className="px-3 py-2 text-sm text-subtle">Loading…</p>
      ) : files.length === 0 ? (
        <p className="px-3 py-2 text-sm text-subtle">This pull request changes no files.</p>
      ) : (
        <ul className="max-h-72 divide-y divide-separator overflow-y-auto">
          {files.map((file) => (
            <li key={file.path} className="flex items-center gap-2 px-3 py-1.5 text-sm">
              <span
                className={clsx(
                  "selectable truncate font-mono",
                  file.noise ? "text-muted" : "text-fg",
                )}
                title={file.path}
              >
                {file.path}
              </span>
              <span className="ml-auto shrink-0">
                {file.noise ? (
                  <Badge>Noise: {describe(file.noise)}</Badge>
                ) : file.neverNoise ? (
                  <span className="text-xs text-muted">{describe(file.neverNoise)}</span>
                ) : (
                  <span className="text-xs text-subtle">Reviewed normally</span>
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function describe(source: NoiseSource): string {
  switch (source.kind) {
    case "generated":
      return ".gitattributes (linguist-generated)";
    case "diffDisabled":
      return ".gitattributes (-diff)";
    case "defaultPattern":
      return `default pattern ${source.pattern}`;
    case "yourPattern":
      return `your pattern ${source.pattern}`;
    case "migration":
      return "migration (never noise)";
    case "optedOut":
      return `never noise: ${source.pattern}`;
  }
}

/**
 * Whether a change applied in one PR counts as applied in the repository's other PRs (the
 * default, because lower stack PRs are merged into their parent) or only in the same PR.
 */
function AppliedStateSection({
  repository,
  onError,
}: {
  repository: Repository;
  onError: (error: unknown) => void;
}) {
  const [scope, setScope] = useState<MatchScope | null>(null);

  useEffect(() => {
    let cancelled = false;
    setScope(null);
    core.appliedMatchScope(repository.id).then(
      (loaded) => !cancelled && setScope(loaded),
      (error) => !cancelled && onError(error),
    );
    return () => {
      cancelled = true;
    };
  }, [repository.id, onError]);

  const choose = async (next: MatchScope) => {
    const previous = scope;
    setScope(next);
    try {
      setScope(await core.setAppliedMatchScope(repository.id, next));
      bumpNoiseVersion(repository.id); // open diffs reload their review state
    } catch (error) {
      setScope(previous);
      onError(error);
    }
  };

  return (
    <section aria-labelledby="applied-state" className="space-y-3">
      <h2 id="applied-state" className="text-sm font-semibold text-muted">
        Applied state
      </h2>
      <fieldset
        disabled={scope === null}
        className="rounded-lg border border-separator px-3 py-2.5"
      >
        <legend className="px-1 text-sm text-muted">Match applied changes across</legend>
        <label className="mr-4 inline-flex items-center gap-1.5 text-sm">
          <input
            type="radio"
            name="applied-scope"
            checked={scope === "repository"}
            onChange={() => void choose("repository")}
          />
          All PRs of this repository
        </label>
        <label className="inline-flex items-center gap-1.5 text-sm">
          <input
            type="radio"
            name="applied-scope"
            checked={scope === "samePr"}
            onChange={() => void choose("samePr")}
          />
          The same PR only
        </label>
      </fieldset>
      <p className="max-w-2xl text-sm text-subtle">
        With all PRs, a change you applied in one PR shows as applied wherever the same change
        appears, for example after the upper PRs of a stack are merged into the bottom one. It
        shows where it was applied ("applied in #4 · a1b2c3d"). Un-applying it only affects the
        PR you're in.
      </p>
    </section>
  );
}
