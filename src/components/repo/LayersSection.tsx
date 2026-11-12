import clsx from "clsx";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  core,
  errorMessage,
  type LayerEntry,
  type LayerFile,
  type LayerRulesView,
  type Repository,
} from "../../lib/core";
import { bumpNoiseVersion } from "../../lib/noiseVersion";
import { useFollowedPrsOf } from "../prs/sync";
import { Badge, Button, focusRing } from "../ui";

/** A layer being edited: a stable key for React and drag, the name, one glob per line, and
 * whether it claims its files first. */
interface DraftLayer {
  key: number;
  name: string;
  globs: string;
  priority: boolean;
}

function toDraft(layers: LayerEntry[], nextKey: () => number): DraftLayer[] {
  return layers.map((layer) => ({
    key: nextKey(),
    name: layer.name,
    globs: layer.globs.join("\n"),
    priority: layer.priority,
  }));
}

function toEntries(draft: DraftLayer[]): LayerEntry[] {
  return draft.map((layer) => ({
    name: layer.name,
    globs: layer.globs
      .split("\n")
      .map((glob) => glob.trim())
      .filter((glob) => glob !== ""),
    // Same key order as the core's JSON, so "dirty" compares like for like.
    priority: layer.priority,
  }));
}

/**
 * The repository's layer rules: an ordered list of layers (name, globs, priority). Reading order
 * follows the list, and so does the wrong-direction check of the Layers view. A priority layer
 * claims its files before the layers above it; a `**` layer takes whatever is left.
 */
export function LayersSection({
  repository,
  onError,
}: {
  repository: Repository;
  onError: (error: unknown) => void;
}) {
  const keys = useRef(0);
  const nextKey = () => ++keys.current;
  const [view, setView] = useState<LayerRulesView | null>(null);
  const [draft, setDraft] = useState<DraftLayer[]>([]);
  const [busy, setBusy] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [dragging, setDragging] = useState<number | null>(null);

  const adopt = (loaded: LayerRulesView) => {
    setView(loaded);
    setDraft(toDraft(loaded.layers, nextKey));
    setSaveError(null);
  };

  useEffect(() => {
    let cancelled = false;
    setView(null);
    core.layerRules(repository.id).then(
      (loaded) => !cancelled && adopt(loaded),
      (error) => !cancelled && onError(error),
    );
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [repository.id, onError]);

  const entries = useMemo(() => toEntries(draft), [draft]);
  const dirty = view !== null && JSON.stringify(entries) !== JSON.stringify(view.layers);

  // Saving or resetting tells open Layers views of this repository to reload.
  const run = async (action: () => Promise<LayerRulesView>) => {
    setBusy(true);
    try {
      adopt(await action());
      bumpNoiseVersion(repository.id);
    } catch (error) {
      setSaveError(errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  const update = (key: number, patch: Partial<DraftLayer>) =>
    setDraft((layers) => layers.map((l) => (l.key === key ? { ...l, ...patch } : l)));
  const move = (from: number, to: number) =>
    setDraft((layers) => {
      if (to < 0 || to >= layers.length || from === to) return layers;
      const next = [...layers];
      next.splice(to, 0, ...next.splice(from, 1));
      return next;
    });

  const origin = view?.customised
    ? "Custom"
    : view?.preset
      ? `Detected preset: ${view.preset}`
      : "No preset detected";

  return (
    <section aria-labelledby="layers" className="space-y-3">
      <div className="flex items-center gap-2">
        <h2 id="layers" className="text-sm font-semibold text-muted">
          Layers
        </h2>
        {view && <Badge>{origin}</Badge>}
        <Button
          className="ml-auto"
          disabled={busy || !view?.customised}
          onClick={() => void run(() => core.resetLayerRules(repository.id))}
          title={
            view?.preset
              ? `Restore ${view.preset}`
              : "Remove your layers and detect the preset again"
          }
        >
          Reset to preset
        </Button>
      </div>
      <p className="max-w-2xl text-sm text-muted">
        The Layers view groups files into these layers. Reading order follows this list: the
        top layer is read first when reading dependencies first. A file goes to the first
        priority layer with a matching glob, else to the first other layer with one (so tests
        can be read last yet claim test files inside a domain folder). A layer with the glob{" "}
        <code className="font-mono">**</code> takes only what no other layer matches; without
        one, such files go to a final “other” layer. Dependencies that point up the list are
        flagged as pointing the wrong way, except to or from the <code className="font-mono">**</code>{" "}
        layer.
      </p>
      {view === null ? (
        <p className="text-sm text-subtle">Loading…</p>
      ) : (
        <>
          <ol className="space-y-2">
            {draft.map((layer, index) => (
              <li
                key={layer.key}
                draggable={dragging === layer.key}
                onDragOver={(event) => {
                  if (dragging !== null) event.preventDefault();
                }}
                onDrop={(event) => {
                  event.preventDefault();
                  const from = draft.findIndex((l) => l.key === dragging);
                  if (from >= 0) move(from, index);
                  setDragging(null);
                }}
                onDragEnd={() => setDragging(null)}
                className={clsx(
                  "rounded-lg border border-separator",
                  dragging === layer.key && "opacity-60",
                )}
              >
                <div className="flex items-center gap-2 border-b border-separator px-3 py-1.5">
                  <span
                    aria-hidden
                    title="Drag to reorder"
                    onMouseDown={() => setDragging(layer.key)}
                    onMouseUp={() => setDragging(null)}
                    className="cursor-grab select-none text-subtle"
                  >
                    ⠿
                  </span>
                  <span className="w-5 text-right text-xs text-subtle">{index + 1}</span>
                  <input
                    value={layer.name}
                    onChange={(event) => update(layer.key, { name: event.target.value })}
                    aria-label={`Name of layer ${index + 1}`}
                    spellCheck={false}
                    className={clsx(
                      "h-7 min-w-0 flex-1 rounded-md border border-transparent bg-transparent px-2 text-sm font-medium hover:border-separator",
                      focusRing,
                    )}
                  />
                  <label
                    className="flex shrink-0 items-center gap-1.5 text-xs text-muted"
                    title="Claims its files before the layers above it, e.g. tests inside a domain folder"
                  >
                    <input
                      type="checkbox"
                      className="accent-[rgb(var(--accent))]"
                      checked={layer.priority}
                      onChange={(event) => update(layer.key, { priority: event.target.checked })}
                    />
                    Priority
                  </label>
                  <button
                    type="button"
                    aria-label={`Move ${layer.name || "layer"} up`}
                    disabled={index === 0}
                    onClick={() => move(index, index - 1)}
                    className={clsx("rounded px-1.5 text-muted disabled:opacity-40", focusRing)}
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    aria-label={`Move ${layer.name || "layer"} down`}
                    disabled={index === draft.length - 1}
                    onClick={() => move(index, index + 1)}
                    className={clsx("rounded px-1.5 text-muted disabled:opacity-40", focusRing)}
                  >
                    ↓
                  </button>
                  <button
                    type="button"
                    aria-label={`Remove ${layer.name || "layer"}`}
                    onClick={() => setDraft((layers) => layers.filter((l) => l.key !== layer.key))}
                    className={clsx(
                      "rounded px-1.5 text-sm text-muted hover:text-danger",
                      focusRing,
                    )}
                  >
                    Remove
                  </button>
                </div>
                <textarea
                  value={layer.globs}
                  onChange={(event) => update(layer.key, { globs: event.target.value })}
                  aria-label={`Globs of ${layer.name || `layer ${index + 1}`}, one per line`}
                  placeholder="One glob per line, e.g. **/components/**"
                  rows={Math.max(2, layer.globs.split("\n").length)}
                  spellCheck={false}
                  className={clsx(
                    "block w-full resize-y rounded-b-lg bg-raised px-3 py-1.5 font-mono text-sm",
                    focusRing,
                  )}
                />
              </li>
            ))}
          </ol>
          {draft.length === 0 && (
            <p className="text-sm text-subtle">
              No layers: every file goes to one “other” layer, in dependency order.
            </p>
          )}
          <div className="flex items-center gap-2">
            <Button
              disabled={busy}
              onClick={() =>
                setDraft((layers) => [
                  ...layers,
                  { key: nextKey(), name: "", globs: "", priority: false },
                ])
              }
            >
              Add layer
            </Button>
            <Button
              disabled={busy || !dirty}
              onClick={() => void run(() => core.setLayerRules(repository.id, entries))}
            >
              Save layers
            </Button>
            {dirty && (
              <Button
                disabled={busy}
                onClick={() => {
                  setDraft(toDraft(view.layers, nextKey));
                  setSaveError(null);
                }}
              >
                Discard changes
              </Button>
            )}
          </div>
          {saveError && (
            <p role="alert" className="text-sm text-danger">
              {saveError}
            </p>
          )}
          <LayerPreview repository={repository} entries={entries} dirty={dirty} />
        </>
      )}
    </section>
  );
}

/** Pick a followed PR of this repository and see the layer of each changed file. */
function LayerPreview({
  repository,
  entries,
  dirty,
}: {
  repository: Repository;
  entries: LayerEntry[];
  dirty: boolean;
}) {
  const followed = useFollowedPrsOf(repository.id);
  const numbers = [...followed.keys()].sort((a, b) => b - a);
  const [chosen, setChosen] = useState<number | null>(null);
  const number = chosen !== null && followed.has(chosen) ? chosen : (numbers[0] ?? null);
  const [files, setFiles] = useState<LayerFile[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const entriesKey = JSON.stringify(entries);

  useEffect(() => {
    if (number === null) return;
    let cancelled = false;
    // Unsaved edits are previewed as they are typed; the saved rules otherwise.
    const layers = dirty ? (JSON.parse(entriesKey) as LayerEntry[]) : undefined;
    core.layerPreview(repository.id, number, layers).then(
      (result) => {
        if (cancelled) return;
        setFiles(result);
        setFailure(null);
      },
      (error) => {
        if (cancelled) return;
        setFailure(errorMessage(error));
      },
    );
    return () => {
      cancelled = true;
    };
  }, [repository.id, number, entriesKey, dirty]);

  return (
    <div className="rounded-lg border border-separator">
      <div className="flex items-center gap-2 border-b border-separator px-3 py-2">
        <h3 className="text-sm font-medium">Preview{dirty ? " (unsaved layers)" : ""}</h3>
        {numbers.length > 0 && (
          <select
            aria-label="Followed pull request to preview layers for"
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
          Follow a pull request of this repository to preview which layer each of its files lands
          in.
        </p>
      ) : failure ? (
        <p role="alert" className="px-3 py-2 text-sm text-danger">
          {failure}
        </p>
      ) : files === null ? (
        <p className="px-3 py-2 text-sm text-subtle">Loading…</p>
      ) : files.length === 0 ? (
        <p className="px-3 py-2 text-sm text-subtle">This pull request changes no files.</p>
      ) : (
        <ul className="max-h-72 divide-y divide-separator overflow-y-auto">
          {files.map((file) => (
            <li key={file.path} className="flex items-center gap-2 px-3 py-1.5 text-sm">
              <span className="selectable truncate font-mono" title={file.path}>
                {file.path}
              </span>
              <span className="ml-auto shrink-0">
                {file.layer !== null ? (
                  <Badge>{file.layer}</Badge>
                ) : (
                  <span className="text-xs text-subtle">
                    No rule (goes to “other”)
                  </span>
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
