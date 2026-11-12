import type { ReactNode, SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement>;

/** Same drawing conventions as `components/icons.tsx` (16×16, 1.4 stroke). */
function Icon({ children, ...props }: IconProps & { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 16 16"
      width={16}
      height={16}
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

export const RefreshIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M13 8a5 5 0 1 1-1.46-3.54" />
    <path d="M13 2.5v2.75h-2.75" />
  </Icon>
);

export const CheckIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M3.5 8.5l3 3 6-7" />
  </Icon>
);

export const CrossIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" />
  </Icon>
);

export const DotIcon = (props: IconProps) => (
  <Icon {...props}>
    <circle cx="8" cy="8" r="3" fill="currentColor" stroke="none" />
  </Icon>
);

/** Followed: the PR is kept on this machine. */
export const PinIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M6 2.5h4M7 2.5v4l-2.5 3h7L9 6.5v-4M8 9.5V14" />
  </Icon>
);

export const ArrowLeftIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M13 8H3M7 4L3 8l4 4" />
  </Icon>
);

/**
 * Offline ("airplane mode"): no internet, so no syncing. Drawn on a 24-unit grid (the plane
 * outline after Lucide's `plane`, ISC licence).
 */
export const AirplaneIcon = ({ crossed = false, ...props }: IconProps & { crossed?: boolean }) => (
  <svg
    viewBox="0 0 24 24"
    width={16}
    height={16}
    fill="none"
    stroke="currentColor"
    strokeWidth={1.9}
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
    {...props}
  >
    <path d="M17.8 19.2 16 11l3.5-3.5C21 6 21.5 4 21 3c-1-.5-3 0-4.5 1.5L13 8 4.8 6.2c-.5-.1-.9.1-1.1.5l-.3.5c-.2.5-.1 1 .3 1.3L9 12l-2 3H4l-1 1 3 2 2 3 1-1v-3l3-2 3.5 5.3c.3.4.8.5 1.3.3l.5-.2c.4-.3.6-.7.5-1.2z" />
    {crossed && <path d="M3 3l18 18" />}
  </svg>
);

/** A stack folded to one PR (the sidebar's stacks). */
export const LayersIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 2.5 14 5.5 8 8.5 2 5.5z" />
    <path d="M2 8.25 8 11.25 14 8.25" />
    <path d="M2 11 8 14 14 11" />
  </Icon>
);
