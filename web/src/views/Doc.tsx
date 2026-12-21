// A document read only, live: the core's text and each doc.patch after it (net/doc.ts DocClient),
// a Markdown file rendered (or its source), anything else as text with line numbers.

import { useEffect, useMemo, useReducer, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import { DocClient, docRows, type DocTarget } from "../net/doc.ts";
import { parseMarkdown, type Block, type Inline } from "../ui/markdown.ts";
import { Chip, Empty } from "../ui/kit.tsx";

function inlines(xs: Inline[]): ComponentChildren {
  return xs.map((x, i) => {
    switch (x.t) {
      case "text": return x.s;
      case "code": return <code key={i}>{x.s}</code>;
      case "strong": return <strong key={i}>{inlines(x.c)}</strong>;
      case "em": return <em key={i}>{inlines(x.c)}</em>;
      case "link": return <a key={i} href={x.href} target="_blank" rel="noopener noreferrer">{inlines(x.c)}</a>;
    }
  });
}

function blocks(bs: Block[]): ComponentChildren {
  return bs.map((b, i) => {
    switch (b.t) {
      case "h": {
        const H = `h${Math.min(6, b.level + 1)}` as "h2";
        return <H key={i}>{inlines(b.c)}</H>;
      }
      case "p": return <p key={i}>{inlines(b.c)}</p>;
      case "ul": return <ul key={i}>{b.items.map((it, j) => <li key={j}>{inlines(it)}</li>)}</ul>;
      case "ol": return <ol key={i}>{b.items.map((it, j) => <li key={j}>{inlines(it)}</li>)}</ol>;
      case "pre": return <pre key={i} data-lang={b.lang || undefined}><code>{b.s}</code></pre>;
      case "quote": return <blockquote key={i}>{blocks(b.c)}</blockquote>;
      case "hr": return <hr key={i} />;
    }
  });
}

// No HTML passes through (ui/markdown.ts).
export function Markdown({ src }: { src: string }) {
  const parsed = useMemo(() => parseMarkdown(src), [src]);
  return <div class="prose-dh">{blocks(parsed)}</div>;
}

// A document's client for as long as something shows it, opened again when the link comes back.
export function useDoc(target: DocTarget): DocClient {
  const { link } = useClient();
  const up = useApp((s) => s.connection.phase === "up");
  const doc = useMemo(() => new DocClient(link, target), [link, target.tabId, target.docId, target.path, up ? link.serial : 0]);
  const [, tick] = useReducer((x: number) => x + 1, 0);
  useEffect(() => {
    if (!up) return;
    const off = doc.subscribe(() => tick(0));
    void doc.open();
    return () => {
      off();
      doc.dispose();
      // a file only read here: the core lets its document go, unless a tab shows it too
      const row = docRows(link.store.sections.get("docs")).find((d) => d.id === doc.docId);
      if (target.path && doc.docId && !row?.tabs?.length) void link.run({ type: "doc_close", doc_id: doc.docId });
    };
  }, [doc, up]);
  return doc;
}

const LINES = 2000; // drawn at once; the rest on a tap
export function DocView({ target, name }: { target: DocTarget; name: string }) {
  const doc = useDoc(target);
  const markdown = /\.(md|markdown|mdx)$/i.test(name);
  const [source, setSource] = useState(false);
  const [shown, setShown] = useState(LINES);
  const view = doc.view;
  const lines = useMemo(() => view.split("\n"), [view]);
  if (doc.error) return <Empty>{doc.error}</Empty>;
  if (doc.loading) return <Empty>Opening…</Empty>;
  return (
    <div class="min-h-0 flex-1 overflow-auto">
      {markdown ? (
        <div class="flex gap-2 px-3 py-2" role="group" aria-label="Markdown view">
          <Chip on={!source} onClick={() => setSource(false)}>Preview</Chip>
          <Chip on={source} onClick={() => setSource(true)}>Source</Chip>
        </div>
      ) : null}
      {markdown && !source ? (
        <Markdown src={view} />
      ) : (
        <div class="w-max min-w-full px-2 py-1 font-mono text-code">
          {lines.slice(0, shown).map((l, i) => (
            <div key={i} class="flex">
              <span class="w-[5ch] shrink-0 select-none pr-2 text-right text-muted" aria-hidden="true">{i + 1}</span>
              <span class="whitespace-pre">{l || " "}</span>
            </div>
          ))}
        </div>
      )}
      {(!markdown || source) && lines.length > shown ? <Chip onClick={() => setShown(shown + LINES)}>Show more of {lines.length} lines</Chip> : null}
    </div>
  );
}
