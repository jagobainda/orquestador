import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { Markdown, safeHref } from "./Markdown";

const render = (text: string) => renderToStaticMarkup(<Markdown text={text} />);

describe("safeHref", () => {
  it("allows only absolute HTTP(S) URLs", () => {
    expect(safeHref("https://example.com/a")).toBe("https://example.com/a");
    expect(safeHref("http://example.com")).toBe("http://example.com/");
    for (const url of [
      "javascript:alert(1)",
      " JavaScript:alert(1)",
      "data:text/html,<script>alert(1)</script>",
      "vbscript:msgbox(1)",
      "file:///C:/Windows",
      "mailto:a@example.com",
      "/api/v1/projects",
      "#fragment",
    ]) {
      expect(safeHref(url)).toBeNull();
    }
  });
});

describe("Markdown", () => {
  it("ignores raw HTML", () => {
    const html = render(
      'Hola <script>alert(1)</script><img src="x" onerror="alert(1)"><b>negrita</b>',
    );
    expect(html).not.toMatch(/<script|<img|<b>|onerror/i);
    expect(html).toContain("Hola");
  });

  it("drops unsafe links and remote images", () => {
    const html = render(
      "[a](javascript:alert(1)) [b](data:text/html,x) [c](/api/v1/projects) ![remota](https://example.com/x.png)",
    );
    expect(html).not.toMatch(/javascript:|data:|<img|href=/i);
    expect(html).toContain("<span>a</span>");
    expect(html).toContain("<span>c</span>");
  });

  it("opens safe links in a new context without referrer", () => {
    const html = render("[docs](https://example.com/docs)");
    expect(html).toContain('href="https://example.com/docs"');
    expect(html).toContain('target="_blank"');
    expect(html).toContain('rel="noopener noreferrer"');
  });

  it("renders GFM tables and code as escaped text", () => {
    const html = render(
      "| a | b |\n| - | - |\n| 1 | 2 |\n\n```\n<script>x</script>\n```",
    );
    expect(html).toContain("<table>");
    expect(html).toContain("&lt;script&gt;x&lt;/script&gt;");
  });
});
