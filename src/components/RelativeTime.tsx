/**
 * "2 h ago", kept current by the shared clock (`useNow`): only this label redraws when time moves
 * on, not the comment or list around it. Hover shows the exact time.
 */
import { absoluteTime, relativeTime, useNow } from "./prs/format";

export function RelativeTime({
  at,
  className,
  prefix = "",
}: {
  at: string;
  className?: string;
  /** Text before the time, inside the same label ("Last synced "). */
  prefix?: string;
}) {
  const now = useNow(30_000);
  return (
    <span className={className} title={absoluteTime(at)}>
      {prefix}
      {relativeTime(at, now)}
    </span>
  );
}
