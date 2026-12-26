// xterm.js for tests: the real one, with its parser, its rows, its modes and its paste, in a place without a layout. Only what needs
// one is made up: the element, the size of a letter, and how many of them there is room for. Not a test file itself.

import type { Plugin } from "esbuild";
import type { Terminal } from "@xterm/xterm";
import type { FakeElement } from "./fakedom.ts";

/** What a test can get hold of. */
export interface Drawn extends Terminal {
  readonly element: HTMLElement & FakeElement;
  readonly textarea: HTMLTextAreaElement & FakeElement;
}
/** All that there are, the last one last. */
export const xterms = (): Drawn[] => ((globalThis as { xterms?: Drawn[] }).xterms ??= []);

const SOURCE = `
import { Terminal as Real } from "@xterm/xterm/lib/xterm.mjs";
export class Terminal extends Real {
  constructor(options) {
    super(options);
    options = this.options; // (as the real one, a cell is one thing that changes with the letters)
    this._core._renderService = new Proxy({ dimensions: { css: { cell: { get width() { return (8 * options.fontSize) / 13; }, height: 16 } }, device: { cell: { width: 8, height: 16 } } } }, { get: (it, name) => it[name] ?? (() => {}) });
    (globalThis.xterms ??= []).push(this);
  }
  open(parent) {
    this.its = document.createElement("div");
    this.its.className = "xterm";
    this.field = document.createElement("textarea");
    this.field.className = "xterm-helper-textarea";
    const screen = document.createElement("div");
    screen.className = "xterm-screen";
    this.its.append(screen, this.field);
    parent.appendChild(this.its);
  }
  get element() { return this.its; }
  get textarea() { return this.field; }
  focus() { this.field?.focus(); }
  blur() { this.field?.blur(); }
  dispose() { globalThis.xterms = globalThis.xterms.filter((it) => it !== this); super.dispose(); }
}`;
const MADE: { readonly [name: string]: string } = {
  "@xterm/xterm": SOURCE,
  "@xterm/addon-fit": `export class FitAddon { activate(term) { this.term = term; } dispose() {} proposeDimensions() { const by = 13 / this.term.options.fontSize; return { cols: Math.floor(100 * by), rows: Math.floor(30 * by) }; } }`,
  "./csp.ts": `export const takesStyles = () => {};`,
};
export const XTERM: Plugin = {
  name: "xterm",
  setup(build) {
    build.onResolve({ filter: /^(@xterm\/(xterm|addon-fit)|\.\/csp\.ts)$/ }, ({ path }) => ({ path, namespace: "xterm" }));
    build.onLoad({ filter: /.*/, namespace: "xterm" }, ({ path }) => ({ contents: MADE[path], loader: "js", resolveDir: import.meta.dirname }));
  },
};
