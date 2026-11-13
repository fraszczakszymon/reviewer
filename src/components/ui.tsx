import clsx from "clsx";
import { forwardRef, type ButtonHTMLAttributes, type ReactNode } from "react";

const focusRing =
  "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:ring-offset-0";

/**
 * `danger`: a red outline button for a destructive action that asks first (Unfollow…);
 * `destructive`: the solid red button that does it (a confirmation's "Unfollow").
 */
type ButtonVariant = "primary" | "secondary" | "danger" | "destructive";

export const Button = forwardRef<
  HTMLButtonElement,
  ButtonHTMLAttributes<HTMLButtonElement> & { variant?: ButtonVariant }
>(function Button({ variant = "secondary", className, type = "button", ...props }, ref) {
  return (
    <button
      ref={ref}
      type={type}
      className={clsx(
        "inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2.5 text-sm font-medium",
        "transition-colors disabled:opacity-50",
        focusRing,
        variant === "primary" && "bg-accent text-on-accent hover:bg-accent/90",
        variant === "secondary" &&
          "border border-separator bg-raised text-fg shadow-sm hover:bg-surface",
        variant === "danger" &&
          "border border-separator bg-raised text-danger shadow-sm hover:bg-danger/10",
        variant === "destructive" && "bg-danger text-on-accent hover:bg-danger/90",
        className,
      )}
      {...props}
    />
  );
});

export function IconButton({
  label,
  className,
  children,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      className={clsx(
        "inline-flex h-6 w-6 items-center justify-center rounded-md text-muted",
        "transition-colors hover:bg-fg/10 hover:text-fg disabled:opacity-50",
        focusRing,
        className,
      )}
      {...props}
    >
      {children}
    </button>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="rounded border border-separator px-1 font-sans text-2xs text-subtle">
      {children}
    </kbd>
  );
}

export function Badge({
  tone = "neutral",
  children,
  className,
}: {
  tone?: "neutral" | "success" | "warning" | "accent" | "done";
  children: ReactNode;
  className?: string;
}) {
  return (
    <span
      className={clsx(
        "inline-flex items-center gap-1 whitespace-nowrap rounded px-1.5 py-px text-xs font-medium",
        tone === "neutral" && "bg-fg/[0.06] text-muted",
        tone === "success" && "bg-success/15 text-success",
        tone === "warning" && "bg-warning/15 text-warning",
        tone === "accent" && "bg-accent/15 text-accent",
        tone === "done" && "bg-done/15 text-done",
        className,
      )}
    >
      {children}
    </span>
  );
}

/** Renders `backticked` spans of core-provided text as inline code. */
export function RichText({ text }: { text: string }) {
  return (
    <>
      {text.split(/(`[^`]+`)/g).map((part, index) =>
        part.startsWith("`") && part.endsWith("`") && part.length > 1 ? (
          <code
            key={index}
            className="selectable rounded bg-fg/[0.07] px-1 py-px font-mono text-[0.92em]"
          >
            {part.slice(1, -1)}
          </code>
        ) : (
          <span key={index}>{part}</span>
        ),
      )}
    </>
  );
}

export { focusRing };
