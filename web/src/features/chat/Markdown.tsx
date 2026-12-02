import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";

import { focusRing } from "./ui";

const SAFE_PROTOCOLS = new Set(["http:", "https:"]);

export function safeHref(url: string): string | null {
  try {
    const parsed = new URL(url);
    return SAFE_PROTOCOLS.has(parsed.protocol) ? parsed.href : null;
  } catch {
    return null;
  }
}

const components: Components = {
  a: ({ href, children }) =>
    href ? (
      <a
        href={href}
        target="_blank"
        rel="noopener noreferrer"
        className={`text-accent-strong underline ${focusRing}`}
      >
        {children}
      </a>
    ) : (
      <span>{children}</span>
    ),
};

export function Markdown({ text }: { text: string }) {
  return (
    <div className="prose prose-orq max-w-none break-words">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        disallowedElements={["img"]}
        urlTransform={safeHref}
        components={components}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}
