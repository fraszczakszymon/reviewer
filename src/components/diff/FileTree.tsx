/**
 * The changed files as a tree beside the stream: directories in the stream's order (git's path
 * order), single-child directory chains merged (`src/components`), ± counts per file. Clicking a
 * file jumps to it; the file at the top of the stream is highlighted and kept in view.
 *
 * Right-click (story 223): a folder marks every file under it viewed (or not viewed), a file
 * itself, in one go (a folder of generated files); both copy their path.
 */
import { EyeClosedIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { memo, useEffect, useMemo, useRef, useState } from "react";
import type { AppliedState, DiffFile } from "../../lib/core";
import { popUpMenu, type MenuEntries } from "../menu";
import { copyText } from "../pr/CopyChip";
import { ChevronIcon } from "./icons";
import { Counts, StatusLetter } from "./rows";

interface DirNode {
  kind: "dir";
  name: string;
  path: string;
  children: TreeNode[];
}

interface FileNode {
  kind: "file";
  name: string;
  file: number;
}

type TreeNode = DirNode | FileNode;

function buildTree(files: DiffFile[]): TreeNode[] {
  const root: DirNode = { kind: "dir", name: "", path: "", children: [] };
  const dirs = new Map<string, DirNode>([["", root]]);
  files.forEach((file, index) => {
    const parts = file.path.split("/");
    let parent = root;
    for (let depth = 0; depth < parts.length - 1; depth++) {
      const path = parts.slice(0, depth + 1).join("/");
      let dir = dirs.get(path);
      if (!dir) {
        dir = { kind: "dir", name: parts[depth], path, children: [] };
        dirs.set(path, dir);
        parent.children.push(dir);
      }
      parent = dir;
    }
    parent.children.push({ kind: "file", name: parts[parts.length - 1], file: index });
  });
  return root.children.map(compress);
}

/** Every file under `node`, in order. */
function filesUnder(node: TreeNode): number[] {
  return node.kind === "file" ? [node.file] : node.children.flatMap(filesUnder);
}

/** `a/` containing only `b/` becomes `a/b/`. */
function compress(node: TreeNode): TreeNode {
  if (node.kind === "file") return node;
  let dir = node;
  while (dir.children.length === 1 && dir.children[0].kind === "dir") {
    const only: DirNode = dir.children[0];
    dir = { ...only, name: `${dir.name}/${only.name}` };
  }
  return { ...dir, children: dir.children.map(compress) };
}

export const FileTree = memo(function FileTree({
  files,
  active,
  applied,
  only,
  onSelect,
  onSetViewed,
}: {
  files: DiffFile[];
  /** The file at the top of the stream. */
  active: number;
  /** Per file, when reviewing: fully applied files fade back. */
  applied?: AppliedState[] | null;
  /** ⌘F across the PR: the files the stream shows (with a match); the others fade out. */
  only?: ReadonlySet<number> | null;
  onSelect: (file: number) => void;
  /** Marks files viewed or not, all at once (right-click); absent when the diff isn't a review. */
  onSetViewed?: (files: number[], viewed: boolean) => void;
}) {
  const tree = useMemo(() => buildTree(files), [files]);
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set());
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    listRef.current?.querySelector(`[data-file="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);

  // Right-click: mark the folder's files (or the file) viewed or not, copy the path.
  const menu = (event: React.MouseEvent, node: TreeNode) => {
    event.preventDefault();
    const under = filesUnder(node);
    const viewed = under.filter((file) => applied?.[file] === "applied").length;
    const path = node.kind === "dir" ? node.path : files[node.file].path;
    const entries: MenuEntries = [];
    if (onSetViewed && applied) {
      if (node.kind === "file") {
        entries.push(
          viewed === 1
            ? { text: "Mark as Not Viewed", action: () => onSetViewed(under, false) }
            : { text: "Mark as Viewed", action: () => onSetViewed(under, true) },
        );
      } else {
        const count = (n: number) => `${n} ${n === 1 ? "File" : "Files"}`;
        if (viewed < under.length) {
          entries.push({
            text: `Mark ${count(under.length - viewed)} as Viewed`,
            action: () => onSetViewed(under, true),
          });
        }
        if (viewed > 0) {
          entries.push({
            text: `Mark ${count(viewed)} as Not Viewed`,
            action: () => onSetViewed(under, false),
          });
        }
      }
      entries.push(null);
    }
    entries.push({ text: "Copy Path", action: () => void copyText(path) });
    void popUpMenu({ x: event.clientX, y: event.clientY }, entries);
  };

  const toggle = (path: string) =>
    setClosed((current) => {
      const next = new Set(current);
      if (!next.delete(path)) next.add(path);
      return next;
    });

  const render = (nodes: TreeNode[], depth: number) =>
    nodes.map((node) =>
      node.kind === "dir" ? (
        <li key={`d:${node.path}`}>
          <button
            type="button"
            className="flex h-6 w-full items-center gap-1 rounded pr-2 text-left text-muted hover:bg-fg/[0.06]"
            style={{ paddingLeft: depth * 12 + 4 }}
            onClick={() => toggle(node.path)}
            onContextMenu={(event) => menu(event, node)}
            title={node.path}
          >
            <ChevronIcon
              width={12}
              height={12}
              className={clsx(
                "shrink-0 transition-transform",
                !closed.has(node.path) && "rotate-90",
              )}
            />
            <span className="truncate">{node.name}</span>
          </button>
          {!closed.has(node.path) && <ul>{render(node.children, depth + 1)}</ul>}
        </li>
      ) : (
        <li key={`f:${node.file}`}>
          <button
            type="button"
            data-file={node.file}
            aria-current={node.file === active ? "true" : undefined}
            disabled={!!only && !only.has(node.file)}
            className={clsx(
              "flex h-6 w-full items-center gap-1.5 rounded pr-2 text-left",
              node.file === active ? "bg-accent/15 text-fg" : "hover:bg-fg/[0.06]",
              only && !only.has(node.file) && "opacity-40 hover:bg-transparent",
            )}
            style={{ paddingLeft: depth * 12 + 6 }}
            onClick={() => onSelect(node.file)}
            onContextMenu={(event) => menu(event, node)}
            title={
              only && !only.has(node.file)
                ? `${files[node.file].path} (no match)`
                : files[node.file].path
            }
          >
            <StatusLetter
              status={files[node.file].status}
              className={clsx(applied?.[node.file] === "applied" && "opacity-50")}
            />
            <span
              className={clsx(
                "min-w-0 flex-1 truncate",
                applied?.[node.file] === "applied" && "text-subtle",
              )}
            >
              {node.name}
            </span>
            {applied?.[node.file] === "applied" ? (
              <span className="shrink-0 text-subtle" title="Applied">
                <EyeClosedIcon size={12} />
              </span>
            ) : (
              <Counts
                additions={files[node.file].additions}
                deletions={files[node.file].deletions}
              />
            )}
          </button>
        </li>
      ),
    );

  return (
    <div ref={listRef} className="h-full overflow-y-auto px-2 py-2 text-sm">
      <ul aria-label="Changed files">{render(tree, 0)}</ul>
    </div>
  );
});
