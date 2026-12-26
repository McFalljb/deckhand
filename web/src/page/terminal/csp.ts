// xterm.js writes its colours and sizes into <style> elements and style attributes, and the page's rules (its CSP) let no style in
// that is written as text. What scripts set is let in, so this turns the one into the other:
//
// - a style attribute is set as `el.style.cssText`;
// - a <style> never gets into the document. (Each one there, and each change of it, would be a report: thousands in an hour.) From
//   when xterm.js puts it there until it takes it out, its text is in a sheet of the document's own.
//
// Only xterm.js makes such elements here, so all of them are meant.

let isIn = false;

export function takesStyles(): void {
  if (isIn) return;
  isIn = true;
  const { setAttribute } = Element.prototype;
  Element.prototype.setAttribute = function (this: Element, name: string, value: string) {
    if (name.toLowerCase() === "style" && "style" in this) (this as HTMLElement).style.cssText = String(value);
    else setAttribute.call(this, name, value);
  };
  if (!("adoptedStyleSheets" in Document.prototype) || typeof CSSStyleSheet === "undefined") return;

  /** Those that are made here, with their sheet while they are in the document. */
  const sheets = new WeakMap<Node, CSSStyleSheet | null>();
  const writes = (el: HTMLStyleElement) => {
    try {
      sheets.get(el)?.replaceSync(el.textContent ?? "");
    } catch {
      // (a rule that this browser doesn't know)
    }
  };
  const takesOut = (el: HTMLStyleElement) => {
    const sheet = sheets.get(el);
    sheets.set(el, null);
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter((it) => it !== sheet);
  };
  const { createElement } = Document.prototype;
  Document.prototype.createElement = function (this: Document, tag: string, options?: ElementCreationOptions) {
    const el = createElement.call(this, tag, options);
    if (el instanceof HTMLStyleElement) {
      sheets.set(el, null);
      el.remove = () => takesOut(el);
      new MutationObserver(() => writes(el)).observe(el, { childList: true, characterData: true, subtree: true });
    }
    return el;
  } as typeof createElement;
  const { appendChild } = Node.prototype;
  Node.prototype.appendChild = function <T extends Node>(this: Node, child: T): T {
    if (!sheets.has(child)) return appendChild.call(this, child) as T;
    if (!sheets.get(child)) {
      const sheet = new CSSStyleSheet();
      sheets.set(child, sheet);
      document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    }
    writes(child as unknown as HTMLStyleElement);
    return child;
  };
}
