import { FULL_FILES_BY_DEFAULT, usePreference } from "./preferences";

/** The diff viewer's section in Settings. Preferences are stored on this Mac only. */
export function ViewerSettings() {
  const [fullFiles, setFullFiles] = usePreference(FULL_FILES_BY_DEFAULT, false);
  return (
    <section aria-labelledby="diff-viewer">
      <h2 id="diff-viewer" className="text-lg font-semibold">
        Diff viewer
      </h2>
      <label className="mt-3 flex items-start gap-2 text-sm">
        <input
          type="checkbox"
          className="mt-0.5 accent-[rgb(var(--accent))]"
          checked={fullFiles}
          onChange={(event) => setFullFiles(event.target.checked)}
        />
        <span>
          Show full files by default
          <span className="block text-muted">
            Files open with every unchanged line shown and changes inline, instead of hunks with
            collapsed context. Each file's own “Full file” toggle still overrides this.
          </span>
        </span>
      </label>
    </section>
  );
}
