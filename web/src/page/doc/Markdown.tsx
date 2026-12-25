// Markdown, drawn. No HTML of the text's own passes through (ui/markdown.ts).

import { Fragment, type ComponentChildren, type VNode } from "preact";
import { useMemo } from "preact/hooks";
import { parseMarkdown, type Block, type Inline } from "../../ui/markdown.ts";

/** Draws a picture by the name that the text gives it. */
export type DrawsPicture = (source: string, words: string) => VNode;

/** `picture`: left out, a picture is only its words. */
export function Markdown({ src, picture }: { src: string; picture?: DrawsPicture }) {
  const parsed = useMemo(() => parseMarkdown(src, true), [src]);
  return <div class="prose-dh">{blocks(parsed, picture)}</div>;
}
function blocks(all: Block[], picture?: DrawsPicture): ComponentChildren {
  const inside = (parts: Inline[]) => inlines(parts, picture);
  return all.map((it, n) => {
    switch (it.t) {
      case "h": {
        // (the page has a heading of its own above them)
        const Heading = `h${Math.min(6, it.level + 1)}` as "h2";
        return <Heading key={n}>{inside(it.c)}</Heading>;
      }
      case "p": return <p key={n}>{inside(it.c)}</p>;
      case "ul": return <ul key={n}>{it.items.map((item, m) => <li key={m}>{inside(item)}</li>)}</ul>;
      case "ol": return <ol key={n}>{it.items.map((item, m) => <li key={m}>{inside(item)}</li>)}</ol>;
      case "pre": return <pre key={n} data-lang={it.lang || undefined}><code>{it.s}</code></pre>;
      case "quote": return <blockquote key={n}>{blocks(it.c, picture)}</blockquote>;
      case "hr": return <hr key={n} />;
    }
  });
}
function inlines(all: Inline[], picture?: DrawsPicture): ComponentChildren {
  return all.map((it, n) => {
    switch (it.t) {
      case "text": return it.s;
      case "code": return <code key={n}>{it.s}</code>;
      case "strong": return <strong key={n}>{inlines(it.c, picture)}</strong>;
      case "em": return <em key={n}>{inlines(it.c, picture)}</em>;
      case "link": return <a key={n} href={it.href} target="_blank" rel="noopener noreferrer">{inlines(it.c, picture)}</a>;
      case "image": return picture ? <Fragment key={n}>{picture(it.src, it.alt)}</Fragment> : it.alt;
    }
  });
}
