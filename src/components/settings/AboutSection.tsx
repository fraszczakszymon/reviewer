/**
 * Settings › About (story 230): Reviewer's version (with "Check for Updates" and whether it checks
 * on its own, see `updates/store.ts`), copyright and license, and the open-source
 * software that ships in it, each with its license texts (and NOTICE files). The list comes from
 * `src/generated/third-party-licenses.json`, which `scripts/third-party-licenses.mjs` writes from
 * the real dependency tree (`npm run licenses`). SettingsView loads this module lazily, so the
 * texts stay out of the main bundle.
 */
import { getVersion } from "@tauri-apps/api/app";
import clsx from "clsx";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import generated from "../../generated/third-party-licenses.json";
import { core } from "../../lib/core";
import { usePreference } from "../diff/preferences";
import { FilterBox, useFilterShortcut } from "../FilterBox";
import { ChevronDownIcon } from "../icons";
import { Badge, Button, focusRing } from "../ui";
import { CHECK_FOR_UPDATES, checkForUpdate, openUpdateDialog, useUpdate } from "../updates/store";

/** A package (or other code) that ships in Reviewer, as the generator writes it. */
interface LicensedPackage {
  name: string;
  version: string;
  /** `other`: code that isn't a package of its own (SQLite, the Rust standard library). */
  ecosystem: "crate" | "npm" | "other";
  /** An SPDX license expression ("MIT OR Apache-2.0"), or "Public domain". */
  license: string;
  /** Its repository, or another page about it. */
  url: string;
  /** Its license, copyright and notice files, each pointing into `texts`. */
  files: { name: string; text: string }[];
  /** It has no license file: `files` holds the standard text of its license. */
  standardText?: boolean;
  /** Where the source code of this exact version is, for a license that asks (MPL-2.0). */
  source?: string;
  note?: string;
}

interface ThirdPartyLicenses {
  reviewer: { license: string; copyright: string; text: string };
  packages: LicensedPackage[];
  /** Each distinct text once, by id. */
  texts: Record<string, string>;
}

const DATA = generated as ThirdPartyLicenses;

const ECOSYSTEMS: Record<LicensedPackage["ecosystem"], string> = {
  crate: "Rust crate",
  npm: "npm",
  other: "Other",
};

export default function AboutSection() {
  return (
    <>
      <ReviewerSection />
      <OpenSourceSection />
    </>
  );
}

function ReviewerSection() {
  const { reviewer } = DATA;
  // undefined while asking, null outside the app (a plain browser has no Tauri to ask).
  const [version, setVersion] = useState<string | null | undefined>(undefined);
  const [licenseShown, setLicenseShown] = useState(false);
  useEffect(() => {
    getVersion().then(setVersion, () => setVersion(null));
  }, []);

  return (
    <section aria-labelledby="about-reviewer">
      <h2 id="about-reviewer" className="text-lg font-semibold">
        Reviewer
      </h2>
      <dl className="mt-3 divide-y divide-separator rounded-lg border border-separator">
        <Row label="Version">
          <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="selectable tabular-nums">
              {version === undefined ? "…" : (version ?? "—")}
            </span>
            <UpdateStatus />
          </span>
        </Row>
        <Row label="Updates">
          <AutomaticChecks />
        </Row>
        <Row label="Copyright">
          <span className="selectable">{reviewer.copyright.replace("(c)", "©")}</span>
        </Row>
        <Row label="License">
          <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <span className="selectable">
              {reviewer.license === "MIT" ? "MIT License" : reviewer.license}
              {reviewer.license === "MIT" && (
                <span className="text-muted">
                  : use it, change it and share it however you like; keep the copyright notice.
                </span>
              )}
            </span>
            <Button
              className="ml-auto h-6 px-2 text-xs"
              aria-expanded={licenseShown}
              aria-controls="reviewer-license"
              onClick={() => setLicenseShown((shown) => !shown)}
            >
              {licenseShown ? "Hide the license" : "Show the license"}
            </Button>
          </span>
          {licenseShown && <LicenseText id="reviewer-license" text={reviewer.text} />}
        </Row>
      </dl>
    </section>
  );
}

/** What the last check said, and the button for the next step: check, or install. */
function UpdateStatus() {
  const { available, checking, checked, error } = useUpdate();
  return (
    <>
      {checking ? (
        <span className="text-muted">Checking for updates…</span>
      ) : available ? (
        <span className="text-accent">Reviewer {available.version} is available.</span>
      ) : error ? (
        <span className="selectable text-danger">{error}</span>
      ) : checked ? (
        <span className="text-muted">Reviewer is up to date.</span>
      ) : null}
      {available ? (
        <Button variant="primary" className="ml-auto h-6 px-2 text-xs" onClick={openUpdateDialog}>
          Install {available.version}…
        </Button>
      ) : (
        <Button
          className="ml-auto h-6 px-2 text-xs"
          disabled={checking}
          onClick={() => void checkForUpdate()}
        >
          Check for Updates
        </Button>
      )}
    </>
  );
}

function AutomaticChecks() {
  const [automatic, setAutomatic] = usePreference(CHECK_FOR_UPDATES, true);
  return (
    <label className="flex items-start gap-2">
      <input
        type="checkbox"
        className="mt-0.5 accent-[rgb(var(--accent))]"
        checked={automatic}
        onChange={(event) => setAutomatic(event.target.checked)}
      />
      <span>
        Check for updates automatically
        <span className="block text-muted">
          When Reviewer opens and every few hours, it looks at the latest release on GitHub. That
          request goes without your token or login. A new version shows in the sidebar, and
          installs only when you say so.
        </span>
      </span>
    </label>
  );
}

function OpenSourceSection() {
  const { packages } = DATA;
  const [filter, setFilter] = useState("");
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => new Set());
  const input = useRef<HTMLInputElement>(null);
  useFilterShortcut(input, true);

  const shown = useMemo(() => {
    const query = filter.trim().toLowerCase();
    if (!query) return packages;
    return packages.filter(
      (pkg) => pkg.name.toLowerCase().includes(query) || pkg.license.toLowerCase().includes(query),
    );
  }, [packages, filter]);
  const count = (ecosystem: LicensedPackage["ecosystem"]) =>
    packages.filter((pkg) => pkg.ecosystem === ecosystem).length;
  const others = packages.filter((pkg) => pkg.ecosystem === "other").map((pkg) => pkg.name);
  const withSource = packages.filter((pkg) => pkg.source);

  const toggle = (key: string) =>
    setExpanded((current) => {
      const next = new Set(current);
      if (!next.delete(key)) next.add(key);
      return next;
    });

  return (
    <section aria-labelledby="open-source">
      <div className="flex items-baseline gap-3">
        <h2 id="open-source" className="text-lg font-semibold">
          Open-source software in Reviewer
        </h2>
        <span className="text-sm text-muted">{packages.length} packages</span>
      </div>
      <p className="mt-1 max-w-3xl text-muted">
        Reviewer is built with the open-source software below: {count("crate")} Rust crates
        compiled into the app, {count("npm")} npm packages in its interface
        {others.length > 0 && <> and code that isn't a package of its own ({others.join(", ")})</>}.
        Their licenses ask for their copyright notices and license texts to come with it. Click a
        row for its full text.
      </p>
      {withSource.length > 0 && (
        <p className="selectable mt-2 max-w-3xl text-muted">
          The Mozilla Public License 2.0 covers {withSource.length} of them:{" "}
          {withSource.map((pkg, index) => (
            <span key={`${pkg.name}@${pkg.version}`}>
              {index > 0 && (index === withSource.length - 1 ? " and " : ", ")}
              <ExternalLink href={pkg.source!}>
                {pkg.name} {pkg.version}
              </ExternalLink>
            </span>
          ))}
          . Reviewer uses them unmodified; the source code of each, at the version Reviewer ships,
          is at its link.
        </p>
      )}

      <div className="mt-3 flex items-center gap-3">
        <FilterBox
          ref={input}
          value={filter}
          onChange={setFilter}
          placeholder="Filter by name or license"
          label="Filter the open-source software by name or license"
        />
        {filter.trim() && (
          <span className="text-sm text-muted">
            {shown.length} of {packages.length}
          </span>
        )}
      </div>

      <div className="mt-2 overflow-hidden rounded-lg border border-separator text-sm">
        <div className={clsx(COLUMNS, "bg-surface py-2 text-xs font-medium text-muted")}>
          <span className="pl-5">Name</span>
          <span>Version</span>
          <span>License</span>
          <span>Kind</span>
        </div>
        {shown.length === 0 ? (
          <p className="border-t border-separator px-3 py-2 text-muted">
            Nothing matches “{filter.trim()}”.
          </p>
        ) : (
          <ul aria-labelledby="open-source" className="divide-y divide-separator border-t border-separator">
            {shown.map((pkg) => {
              const key = `${pkg.ecosystem}:${pkg.name}@${pkg.version}`;
              return (
                <PackageRow
                  key={key}
                  pkg={pkg}
                  open={expanded.has(key)}
                  onToggle={() => toggle(key)}
                />
              );
            })}
          </ul>
        )}
      </div>
    </section>
  );
}

const COLUMNS =
  "grid grid-cols-[minmax(0,1fr)_8rem_minmax(0,16rem)_6rem] items-baseline gap-3 px-3";

function PackageRow({
  pkg,
  open,
  onToggle,
}: {
  pkg: LicensedPackage;
  open: boolean;
  onToggle: () => void;
}) {
  const detailsId = `license-${pkg.ecosystem}-${pkg.name}-${pkg.version}`.replace(/[^\w-]/g, "-");
  return (
    <li>
      <div
        className={clsx(COLUMNS, "py-1.5 hover:bg-fg/[0.03]")}
        // A click anywhere on the row opens it; a drag selects text instead.
        onClick={(event) => {
          if ((event.target as HTMLElement).closest("button, a")) return;
          if (window.getSelection()?.toString()) return;
          onToggle();
        }}
      >
        <span className="flex min-w-0 items-center gap-1">
          <button
            type="button"
            aria-expanded={open}
            aria-controls={detailsId}
            aria-label={`${open ? "Hide" : "Show"} the license of ${pkg.name}`}
            onClick={onToggle}
            className={clsx(
              "inline-flex h-4 w-4 shrink-0 items-center justify-center rounded text-muted hover:text-fg",
              focusRing,
            )}
          >
            <ChevronDownIcon
              width={12}
              height={12}
              className={clsx("transition-transform", !open && "-rotate-90")}
            />
          </button>
          <span className="selectable truncate font-medium">{pkg.name}</span>
        </span>
        <span className="selectable truncate font-mono text-xs text-muted">{pkg.version}</span>
        <span className="selectable truncate" title={pkg.license}>
          {pkg.license}
        </span>
        <span>
          <Badge>{ECOSYSTEMS[pkg.ecosystem]}</Badge>
        </span>
      </div>
      {open && <PackageDetails id={detailsId} pkg={pkg} />}
    </li>
  );
}

function PackageDetails({ id, pkg }: { id: string; pkg: LicensedPackage }) {
  return (
    <div id={id} className="space-y-3 border-t border-separator bg-surface/60 px-3 py-3 pl-8">
      <p className="flex flex-wrap gap-x-4 gap-y-1 text-xs">
        <ExternalLink href={pkg.url}>{pkg.url}</ExternalLink>
        {pkg.source && (
          <span className="text-muted">
            Source code of {pkg.version}: <ExternalLink href={pkg.source}>{pkg.source}</ExternalLink>
          </span>
        )}
      </p>
      {pkg.note && <p className="selectable max-w-3xl text-xs text-muted">{pkg.note}</p>}
      {pkg.files.map((file) => (
        <div key={file.name}>
          <h3 className="text-xs font-medium text-muted">{file.name}</h3>
          <LicenseText text={DATA.texts[file.text] ?? ""} />
        </div>
      ))}
    </div>
  );
}

function LicenseText({ id, text }: { id?: string; text: string }) {
  return (
    <pre
      id={id}
      className="selectable mt-1 max-h-80 overflow-auto whitespace-pre-wrap break-words rounded-md border border-separator bg-raised p-3 font-mono text-xs"
    >
      {text}
    </pre>
  );
}

/** Opens in the default browser: the webview never navigates. */
function ExternalLink({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a
      href={href}
      title={href}
      className="cursor-pointer break-all text-accent underline-offset-2 hover:underline"
      onClick={(event) => {
        event.preventDefault();
        void core.openUrl(href).catch(() => {});
      }}
    >
      {children}
    </a>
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
