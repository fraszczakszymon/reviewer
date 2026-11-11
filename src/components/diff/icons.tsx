import { EyeClosedIcon, EyeIcon } from "@primer/octicons-react";
import type { ReactNode, SVGProps } from "react";
import type { AppliedState } from "../../lib/core";

type IconProps = SVGProps<SVGSVGElement>;

function Icon({ children, ...props }: IconProps & { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 16 16"
      width={14}
      height={14}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.4}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...props}
    >
      {children}
    </svg>
  );
}

export const ChevronIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M6 4l4 4-4 4" />
  </Icon>
);

export const ExpandUpIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 12.5V4M4.5 7.5 8 4l3.5 3.5M3 2.5h10" />
  </Icon>
);

export const ExpandDownIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 3.5V12M4.5 8.5 8 12l3.5-3.5M3 13.5h10" />
  </Icon>
);

export const UnfoldIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 1.5v5M5.5 4 8 1.5 10.5 4M8 14.5v-5M5.5 12 8 14.5 10.5 12M3 8h10" />
  </Icon>
);

export const FileIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M4 1.75h5l3 3v9.5H4z" />
    <path d="M9 1.75v3h3" />
  </Icon>
);

/** The sidebar toggle: a window with a pane on its left. */
export const SidebarIcon = (props: IconProps) => (
  <Icon {...props}>
    <rect x="2" y="2.5" width="12" height="11" rx="1.5" />
    <path d="M6 2.5v11" />
  </Icon>
);

/** The Tree view: an indented file tree. */
export const FileTreeIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M5.5 3.5h8M8 8h5.5M8 12.5h5.5" />
    <path d="M2.5 3.5v7.5c0 .8.7 1.5 1.5 1.5h1.5M2.5 6.5c0 .8.7 1.5 1.5 1.5h1.5" />
  </Icon>
);

export const BackIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M10 3.5 5.5 8l4.5 4.5" />
  </Icon>
);

/**
 * The apply toggle's icon, as GitHub's Octicons: an open eye while a hunk (or file) still shows
 * as a diff, a crossed eye once applied, and half of each when only some of its blocks are.
 */
export function AppliedIcon({ state, size = 16 }: { state: AppliedState; size?: number }) {
  if (state === "unapplied") return <EyeIcon size={size} />;
  if (state === "applied") return <EyeClosedIcon size={size} />;
  return (
    <span className="relative inline-block shrink-0" style={{ width: size, height: size }}>
      <span className="absolute inset-0 flex" style={{ clipPath: "inset(0 50% 0 0)" }}>
        <EyeIcon size={size} />
      </span>
      <span className="absolute inset-0 flex" style={{ clipPath: "inset(0 0 0 50%)" }}>
        <EyeClosedIcon size={size} />
      </span>
    </span>
  );
}
