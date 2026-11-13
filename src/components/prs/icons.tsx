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

/** A stack folded to one PR (the sidebar's stacks). */
export const LayersIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 2.5 14 5.5 8 8.5 2 5.5z" />
    <path d="M2 8.25 8 11.25 14 8.25" />
    <path d="M2 11 8 14 14 11" />
  </Icon>
);
