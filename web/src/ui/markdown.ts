// A small, safe Markdown reader for the markdown node and surface: blocks (headings, paragraphs,
// lists, fenced code, quotes, rules) and inlines (code, strong, emphasis, links) as plain data the
// renderer turns into elements. No HTML passes through: raw tags are text, and a link keeps only
// an http(s) or mailto target (anything else, javascript: included, is its text alone). A picture is
// only what the text names it: whoever can show some asks for them (`images`).

export type Inline =
  | { t: "text"; s: string }
  | { t: "code"; s: string }
  | { t: "strong"; c: Inline[] }
  | { t: "em"; c: Inline[] }
  | { t: "link"; href: string; c: Inline[] }
  | { t: "image"; src: string; alt: string };

export type Block =
  | { t: "h"; level: number; c: Inline[] }
  | { t: "p"; c: Inline[] }
  | { t: "ul" | "ol"; items: Inline[][] }
  | { t: "pre"; lang: string; s: string }
  | { t: "quote"; c: Block[] }
  | { t: "hr" };

export function safeHref(href: string): string | null {
  const h = href.trim();
  return /^(https?:\/\/|mailto:)[^\s<>"']+$/i.test(h) ? h : null;
}

export function parseInline(s: string, images = false): Inline[] {
  const out: Inline[] = [];
  let text = "";
  const flush = () => {
    if (text) out.push({ t: "text", s: text });
    text = "";
  };
  for (let i = 0; i < s.length; ) {
    const c = s[i];
    if (c === "\\" && i + 1 < s.length && /[\\`*_[\]()#!>-]/.test(s[i + 1])) {
      text += s[i + 1];
      i += 2;
      continue;
    }
    if (c === "`") {
      const j = s.indexOf("`", i + 1);
      if (j > i) {
        flush();
        out.push({ t: "code", s: s.slice(i + 1, j) });
        i = j + 1;
        continue;
      }
    }
    if ((c === "*" || c === "_") && s[i + 1] === c) {
      const j = s.indexOf(c + c, i + 2);
      if (j > i + 2) {
        flush();
        out.push({ t: "strong", c: parseInline(s.slice(i + 2, j), images) });
        i = j + 2;
        continue;
      }
    }
    if (c === "*" || c === "_") {
      const j = s.indexOf(c, i + 1);
      if (j > i + 1) {
        flush();
        out.push({ t: "em", c: parseInline(s.slice(i + 1, j), images) });
        i = j + 1;
        continue;
      }
    }
    if (images && c === "!") {
      const m = /^!\[([^\]]*)\]\(\s*(?:<([^>]+)>|((?:[^()\s]|\([^()\s]*\))+))(?:\s+"[^"]*")?\s*\)/.exec(s.slice(i));
      if (m) {
        flush();
        out.push({ t: "image", src: m[2] ?? m[3], alt: m[1] });
        i += m[0].length;
        continue;
      }
    }
    if (c === "[") {
      const m = /^\[([^\]]*)\]\(((?:[^()\s]|\([^()\s]*\))*)\)/.exec(s.slice(i));
      if (m) {
        flush();
        const href = safeHref(m[2]);
        if (href) out.push({ t: "link", href, c: parseInline(m[1], images) });
        else out.push(...parseInline(m[1], images));
        i += m[0].length;
        continue;
      }
    }
    text += c;
    i++;
  }
  flush();
  return out;
}

export function parseMarkdown(src: string, images = false): Block[] {
  const lines = src.replace(/\r\n?/g, "\n").split("\n");
  const out: Block[] = [];
  let para: string[] = [];
  const endPara = () => {
    if (para.length) out.push({ t: "p", c: parseInline(para.join(" "), images) });
    para = [];
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const fence = /^\s*(```|~~~)\s*([\w+-]*)\s*$/.exec(line);
    if (fence) {
      endPara();
      const body: string[] = [];
      for (i++; i < lines.length && !lines[i].trimStart().startsWith(fence[1]); i++) body.push(lines[i]);
      out.push({ t: "pre", lang: fence[2], s: body.join("\n") });
      continue;
    }
    if (!line.trim()) {
      endPara();
      continue;
    }
    const h = /^(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
    if (h) {
      endPara();
      out.push({ t: "h", level: h[1].length, c: parseInline(h[2], images) });
      continue;
    }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(line)) {
      endPara();
      out.push({ t: "hr" });
      continue;
    }
    if (/^\s*>/.test(line)) {
      endPara();
      const body: string[] = [];
      for (; i < lines.length && /^\s*>/.test(lines[i]); i++) body.push(lines[i].replace(/^\s*>\s?/, ""));
      i--;
      out.push({ t: "quote", c: parseMarkdown(body.join("\n"), images) });
      continue;
    }
    const li = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(line);
    if (li) {
      endPara();
      const ordered = /\d/.test(li[1]);
      const items: Inline[][] = [];
      for (; i < lines.length; i++) {
        const m = /^\s*([-*+]|\d+[.)])\s+(.*)$/.exec(lines[i]);
        if (!m || /\d/.test(m[1]) !== ordered) break;
        items.push(parseInline(m[2], images));
      }
      i--;
      out.push({ t: ordered ? "ol" : "ul", items });
      continue;
    }
    para.push(line.trim());
  }
  endPara();
  return out;
}
