import clsx from "clsx";
import type { CSSProperties } from "react";
import { useAvatarImage } from "./avatarCache";

export { prefetchAvatars } from "./avatarCache";

/** Someone to draw: a GitHub login and, when known, their avatar URL. */
export interface Person {
  login: string;
  avatarUrl?: string | null;
}

/**
 * A round avatar. Shows the image cached on this machine (downloaded by the core, at most once a
 * day); without one (never online, or not downloaded yet), the login's first letter on a colour
 * derived from the login, so the same person always looks the same.
 */
export function Avatar({
  login,
  avatarUrl = null,
  size = 20,
  title,
  className,
  style,
}: Person & {
  size?: number;
  /** Tooltip; defaults to the login. Pass "" for none. */
  title?: string;
  className?: string;
  style?: CSSProperties;
}) {
  const image = useAvatarImage(login, avatarUrl);
  const tooltip = title ?? login;
  const box = { width: size, height: size, ...style };
  if (image) {
    return (
      <img
        src={image}
        alt={login}
        title={tooltip || undefined}
        width={size}
        height={size}
        draggable={false}
        className={clsx("inline-block shrink-0 rounded-full bg-fg/10 object-cover", className)}
        style={box}
      />
    );
  }
  return (
    <span
      role="img"
      aria-label={login}
      title={tooltip || undefined}
      className={clsx(
        "inline-flex shrink-0 select-none items-center justify-center rounded-full font-semibold uppercase leading-none text-white",
        className,
      )}
      style={{
        ...box,
        backgroundColor: loginColor(login),
        fontSize: Math.max(8, Math.round(size * 0.5)),
      }}
    >
      {initial(login)}
    </span>
  );
}

/**
 * Several avatars, overlapping slightly (assignees). Beyond `max`, a "+N" counter takes the last
 * place. With nobody, an empty dotted circle.
 */
export function AvatarStack({
  people,
  size = 20,
  max = 3,
  label,
  emptyLabel = "Nobody",
  className,
}: {
  people: Person[];
  size?: number;
  max?: number;
  /** Tooltip for the whole stack, e.g. "Assigned to alice and bob". */
  label?: string;
  /** Tooltip of the empty circle. */
  emptyLabel?: string;
  className?: string;
}) {
  if (people.length === 0) {
    return <EmptyAvatar size={size} title={emptyLabel} className={className} />;
  }
  const shown = people.length > max ? people.slice(0, max - 1) : people;
  const more = people.length - shown.length;
  const overlap = Math.round(size * 0.3);
  return (
    <span
      className={clsx("inline-flex shrink-0 items-center", className)}
      title={label}
      aria-label={label}
      role={label ? "group" : undefined}
    >
      {shown.map((person, index) => (
        <Avatar
          key={person.login}
          login={person.login}
          avatarUrl={person.avatarUrl}
          size={size}
          title={label ? "" : undefined}
          className="ring-2 ring-window"
          style={{ marginLeft: index === 0 ? 0 : -overlap, zIndex: shown.length - index }}
        />
      ))}
      {more > 0 && (
        <span
          className="inline-flex shrink-0 items-center justify-center rounded-full bg-fg/10 font-medium text-muted ring-2 ring-window"
          style={{
            width: size,
            height: size,
            marginLeft: -overlap,
            fontSize: Math.max(8, Math.round(size * 0.42)),
          }}
        >
          +{more}
        </span>
      )}
    </span>
  );
}

/** An empty, dotted circle where an avatar would be (no assignee). */
export function EmptyAvatar({
  size = 20,
  title,
  className,
}: {
  size?: number;
  title?: string;
  className?: string;
}) {
  return (
    <span
      role="img"
      aria-label={title ?? "Nobody"}
      title={title}
      className={clsx(
        "inline-block shrink-0 rounded-full border border-dashed border-subtle",
        className,
      )}
      style={{ width: size, height: size }}
    />
  );
}

function initial(login: string): string {
  const letter = login.match(/[a-z0-9]/i)?.[0];
  return letter ?? "?";
}

/** A stable, readable colour per login (white text on it in light and dark mode). */
function loginColor(login: string): string {
  let hash = 0;
  for (const char of login.toLowerCase()) {
    hash = (hash * 31 + char.charCodeAt(0)) | 0;
  }
  const hue = Math.abs(hash) % 360;
  return `hsl(${hue} 45% 46%)`;
}
