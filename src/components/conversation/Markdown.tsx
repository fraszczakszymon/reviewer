import { useContext, useMemo, type ComponentProps, type ReactNode } from "react";
import ReactMarkdown from "react-markdown";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import remarkGfm from "remark-gfm";
import { core } from "../../lib/core";
import { Attachment, attachmentKey, attachmentKeys, usePrefetchAttachments } from "./attachments";
import { CurrentPr } from "../pr/currentPr";
import { PrLinks, openPrLink, prTarget, remarkGitHubReferences } from "./links";

/**
 * GitHub's own allowlist (`defaultSchema`) already admits what bots write, `<details>` and
 * `<summary>` among it. We only add the `open` attribute, so sections CodeRabbit opens stay open.
 * Scripts, event handlers, styles and `javascript:` links never survive sanitising. Attachments
 * (`<img>`s and bare links to `github.com/user-attachments/…`) pass as links and images do; the
 * renderers below swap in the files the sync downloaded (`attachments.tsx`), so `<video>` and
 * local file URLs never need to get through the sanitiser.
 */
const schema = {
  ...defaultSchema,
  attributes: {
    ...defaultSchema.attributes,
    details: [...(defaultSchema.attributes?.details ?? []), "open"],
  },
};

type Props = ComponentProps<typeof ReactMarkdown>;

// Raw HTML is parsed first, then sanitised: sanitising must come last.
const REHYPE_PLUGINS: Props["rehypePlugins"] = [rehypeRaw, [rehypeSanitize, schema]];

/**
 * A link. The webview never navigates: a PR of a repository Reviewer has opens in Reviewer (story
 * 227, `links.tsx`), everything else (and ⌘-click) in the default browser. A bare link to an
 * attachment on a line of its own is how GitHub embeds a video: it shows the attachment.
 */
function MarkdownLink({
  href,
  children,
  node,
}: {
  href?: string;
  children?: ReactNode;
  node?: { children: { type: string; value?: string }[] };
}) {
  const host = useContext(PrLinks);
  const key = attachmentKey(href);
  const only = node?.children.length === 1 ? node.children[0] : undefined;
  const bare = only?.type === "text" && only.value?.trim() === href;
  if (href && key && bare) return <Attachment url={href} attachmentKey={key} guess={null} />;
  const external = !!href && /^https?:\/\//i.test(href);
  const target = prTarget(href, host);
  return (
    <a
      href={href}
      title={target ? `${href}\nClick: open in Reviewer · ⌘-click: on GitHub` : href}
      className="cursor-pointer text-accent underline-offset-2 hover:underline"
      onClick={(event) => {
        event.preventDefault();
        if (!external || !href) return;
        if (target && host && !event.metaKey) {
          void openPrLink(href, target, host).catch(() => {});
        } else {
          void core.openUrl(href).catch(() => {});
        }
      }}
    >
      {children}
    </a>
  );
}

const COMPONENTS: Props["components"] = {
  a: MarkdownLink,
  img({ src, alt, width, height }) {
    const key = attachmentKey(src);
    if (src && key) {
      return (
        <Attachment
          url={src}
          attachmentKey={key}
          guess="image"
          alt={alt}
          width={width}
          height={height}
        />
      );
    }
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
  // One lookup for the body's attachments, rather than one per image.
  usePrefetchAttachments(useMemo(() => attachmentKeys(children), [children]));
  // `#123` links to the comment's repository: the PR it's shown in.
  const pr = useContext(CurrentPr);
  const host = useContext(PrLinks);
  const repo =
    host?.repositories?.find((repository) => repository.id === pr?.repositoryId)?.fullName ??
    null;
  const remarkPlugins = useMemo<Props["remarkPlugins"]>(
    () => [remarkGfm, [remarkGitHubReferences, { repo }]],
    [repo],
  );
  return (
    <div className="conversation-markdown selectable">
      <ReactMarkdown
        remarkPlugins={remarkPlugins}
        rehypePlugins={REHYPE_PLUGINS}
        components={COMPONENTS}
      >
        {children}
      </ReactMarkdown>
    </div>
  );
}
