import type { ComponentProps } from "react";
import ReactMarkdown from "react-markdown";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import remarkGfm from "remark-gfm";
import { core } from "../../lib/core";

/**
 * GitHub's own allowlist (`defaultSchema`) already admits what bots write, `<details>` and
 * `<summary>` among it. We only add the `open` attribute, so sections CodeRabbit opens stay open.
 * Scripts, event handlers, styles and `javascript:` links never survive sanitising.
 */
const schema = {
  ...defaultSchema,
  attributes: {
    ...defaultSchema.attributes,
    details: [...(defaultSchema.attributes?.details ?? []), "open"],
  },
};

type Props = ComponentProps<typeof ReactMarkdown>;

const REMARK_PLUGINS: Props["remarkPlugins"] = [remarkGfm];
// Raw HTML is parsed first, then sanitised: sanitising must come last.
const REHYPE_PLUGINS: Props["rehypePlugins"] = [rehypeRaw, [rehypeSanitize, schema]];

const COMPONENTS: Props["components"] = {
  // Links open in the default browser; the webview never navigates.
  a({ href, children }) {
    const external = !!href && /^https?:\/\//i.test(href);
    return (
      <a
        href={href}
        title={href}
        className="cursor-pointer text-accent underline-offset-2 hover:underline"
        onClick={(event) => {
          event.preventDefault();
          if (external) void core.openUrl(href).catch(() => {});
        }}
      >
        {children}
      </a>
    );
  },
  img({ src, alt }) {
    return <img src={src} alt={alt ?? ""} loading="lazy" className="max-w-full" />;
  },
  input({ type, checked }) {
    // Task list checkboxes are read-only.
    return type === "checkbox" ? (
      <input type="checkbox" checked={!!checked} disabled readOnly />
    ) : null;
  },
};

/** GitHub-flavoured markdown with a safe HTML subset, styled by `conversation.css`. */
export function Markdown({ children }: { children: string }) {
  return (
    <div className="conversation-markdown selectable">
      <ReactMarkdown
        remarkPlugins={REMARK_PLUGINS}
        rehypePlugins={REHYPE_PLUGINS}
        components={COMPONENTS}
      >
        {children}
      </ReactMarkdown>
    </div>
  );
}
