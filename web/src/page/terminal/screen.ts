// What draws a terminal and hears the keys: xterm.js, and on a phone a text field of our own at its cursor.
//
// It draws what it is given and nothing else. It never answers a program (the core has done that already), never has a size of its
// own (the core says it), and never opens or copies anything by itself. What the user types and what the terminal says by itself
// go out by two ways: only the first says that somebody is there.

import { createStore, type StoreApi } from "zustand/vanilla";
import { FitAddon } from "@xterm/addon-fit";
import { Terminal as Xterm, type IDisposable, type ILink, type ITheme } from "@xterm/xterm";
import type { Grid } from "../../net/protocol.ts";
import { applyMods } from "../../phoneinput.ts";
import { termColors } from "../../theme.ts";
import { createTermField, type TermField } from "../../termfield.ts";
import { arrowSeq, AT_BOTTOM, nextScrollBackState, type ScrollBackState } from "../../termkeys.ts";
import { bufferText, scrollBackOutputLines } from "../../termtext.ts";
import { installTouchScroll, TERM_FONT_MIN, type TouchScrolling } from "../../termtouch.ts";
import { routeCoasts, touchRoute, WheelWindow } from "../../touchroute.ts";
import { takesStyles } from "./csp.ts";

/** Whom it tells. */
export interface Hears {
  /** The user typed or pasted this. `false`: none of it goes anywhere, and they have heard so. */
  types(...pieces: Uint8Array[]): boolean;
  /** The mouse or the wheel, for a program that wants to know. */
  reports(bytes: Uint8Array): void;
  /** They want to open this. */
  link(url: string): void;
  /** Two fingers make the letters this large. */
  pinch(px: number): void;
}
/** How the user types here. `keys`: with a keyboard. `field`: on a phone. `none`: not now. */
export type Input = "none" | "keys" | "field";
export interface Look {
  readonly back: ScrollBackState;
  /** Held down in the row of keys, for the next letter. */
  readonly ctrl: boolean;
  readonly alt: boolean;
}

const ROWS_ABOVE = 5000;
const KEYBOARD_PX = 120;
const LINK_ROWS = 25;
/** By then the core has said the size, if it is this place that decides it. */
const FITS_MS = 500;
const NOTHING = new Uint8Array(0);
const encoder = new TextEncoder();
// One xterm callback can contain several complete reports, including focus in/out.
// A key next to them still counts as typing. X10 has three bytes after CSI M.
const MOUSE = /^(?:\x1b\[(?:[IO]|M[\x20-\xff]{3}|<\d+;\d+;\d+[Mm]|\d+;\d+;\d+M))+$/;
const FOCUS = /\x1b\[[IO]/g;
const COLOURS = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite"] as const;

function theme(): ITheme {
  const { fg, bg, cursor, selection, ansi } = termColors();
  return { foreground: fg, background: bg, cursor, cursorAccent: bg, selectionBackground: selection, ...Object.fromEntries(COLOURS.map((name, n) => [name, ansi[n]])) };
}
/** All that a program can ask a terminal, and that it could tell the browser to do. */
function answersNothing({ parser }: Xterm): void {
  const passes = () => true;
  for (const [prefix, intermediates, final] of [["", "", "c"], [">", "", "c"], ["=", "", "c"], ["", "", "n"], ["?", "", "n"], ["", "$", "p"], ["?", "$", "p"], ["", "", "t"], [">", "", "q"], ["?", "", "u"], ["", "", "x"]])
    parser.registerCsiHandler({ ...(prefix && { prefix }), ...(intermediates && { intermediates }), final }, passes);
  for (const intermediates of ["$", "+"]) parser.registerDcsHandler({ intermediates, final: "q" }, passes);
  parser.registerEscHandler({ final: "Z" }, passes);
  parser.registerOscHandler(52, passes); // the clipboard
  for (const colour of [4, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19]) parser.registerOscHandler(colour, (data) => data.includes("?"));
}

export class Screen {
  readonly state: StoreApi<Look> = createStore<Look>(() => ({ back: AT_BOTTOM, ctrl: false, alt: false }));
  /** It stands in this one, wherever that is. */
  readonly el = document.createElement("div");
  private readonly hears: Hears;
  private readonly term: Xterm;
  private readonly fitting = new FitAddon();
  private readonly wheel = new WheelWindow();
  input: Input = "none";
  /** The letters that the user chose. Smaller ones are drawn if another viewer decided the size, and that doesn't fit here. */
  private fontPx: number;
  private fitTimer = 0;
  private isWheel = false;
  private isOver = false;
  private touch: TouchScrolling | null = null;
  private field: TermField | null = null;
  private lastBase = 0;
  private seenHeight = 0;
  private readonly offs: IDisposable[] = [];

  constructor(hears: Hears, fontSize: number) {
    takesStyles();
    [this.hears, this.fontPx] = [hears, fontSize];
    this.el.className = "term-fill";
    const link = { activate: (_: unknown, url: string) => hears.link(url), allowNonHttpProtocols: false };
    const term = (this.term = new Xterm({ allowProposedApi: true, disableStdin: true, fontFamily: 'Menlo, "SF Mono", ui-monospace, "JetBrains Mono", Consolas, monospace', fontSize, scrollback: ROWS_ABOVE, theme: theme(), linkHandler: link }));
    term.loadAddon(this.fitting);
    answersNothing(term);
    term.onData((said) => {
      if (MOUSE.test(said)) {
        const reports = said.replace(FOCUS, "");
        if (reports) hears.reports(encoder.encode(reports));
      } else if (this.isWheel) hears.reports(encoder.encode(said));
      else hears.types(encoder.encode(said));
    });
    term.onBinary((said) => hears.reports(Uint8Array.from(said, (it) => it.charCodeAt(0))));
    // (what a wheel turns into comes before this is over)
    term.attachCustomWheelEventHandler(() => {
      this.isWheel = true;
      queueMicrotask(() => (this.isWheel = false));
      return true;
    });
    term.registerLinkProvider({ provideLinks: (row, found) => found(this.links(row - 1)) });
    // (xterm.js would paste by itself, and lets a text end its own brackets)
    this.el.addEventListener("paste", (event) => {
      if (this.input !== "keys") return;
      event.preventDefault();
      event.stopPropagation();
      this.pastes(event.clipboardData?.getData("text/plain") ?? "");
    }, true);
    this.offs.push(term.onScroll(() => this.scrolled()), term.buffer.onBufferChange(() => this.scrolled()), term.onRender(() => this.field?.focused() && this.field.place()));
  }

  // ---- what is drawn: each thing in its place among the bytes

  /** This in the place of all that was here. (A sequence that was cut off in the middle ends with it.) */
  shows(grid: Grid, picture: Uint8Array, drawn: () => void): void {
    this.term.write("\x1bc", () => {
      this.resize(grid);
      this.lastBase = 0;
      this.state.setState({ back: AT_BOTTOM });
    });
    this.term.write(picture, () => {
      this.toEnd();
      drawn();
    });
  }
  prints(bytes: Uint8Array, drawn: () => void): void {
    this.term.write(bytes, () => {
      if (this.isOver) return;
      const { baseY } = this.term.buffer.active, isBack = this.state.getState().back.scrolledUp;
      const lines = isBack ? scrollBackOutputLines(this.lastBase, baseY, ROWS_ABOVE, bytes.reduce((n, byte) => n + Number(byte === 10), 0)) : 0;
      this.lastBase = baseY;
      this.scrolled();
      this.moves({ kind: "output", lines });
      drawn();
    });
  }
  sizes(grid: Grid): void {
    this.term.write(NOTHING, () => this.resize(grid));
  }
  goesDown(): void {
    this.term.write(NOTHING, () => this.toEnd());
  }
  private resize({ cols, rows }: Grid): void {
    if (!this.isOver) (this.term.resize(Math.max(cols, 2), rows), this.fits());
  }

  // ---- where the user looks

  toEnd(): void {
    if (this.isOver) return;
    this.touch?.stop();
    this.term.scrollToBottom();
    this.scrolled();
  }
  private scrolled(): void {
    const { baseY, viewportY, type } = this.term.buffer.active;
    this.moves({ kind: "scroll", baseY, viewportY, alternate: type === "alternate" });
  }
  private moves(how: Parameters<typeof nextScrollBackState>[1]): void {
    const { back } = this.state.getState(), next = nextScrollBackState(back, how);
    if (next.scrolledUp && !back.scrolledUp) this.lastBase = this.term.buffer.active.baseY;
    if (next !== back) this.state.setState({ back: next });
  }
  /** What a finger scrolls is what the wheel does here: the rows above, or the program is told. `false`: nothing moved. */
  private finger(lines: number, x: number, y: number): boolean {
    const { term } = this, route = this.route(), screen = term.element?.querySelector(".xterm-screen");
    if (route === "scrollback") {
      const before = term.buffer.active.viewportY;
      term.scrollLines(lines);
      this.scrolled();
      return term.buffer.active.viewportY !== before;
    }
    if (route === "none" || !screen) return false;
    const { left, right, top, bottom } = screen.getBoundingClientRect(), within = (at: number, from: number, to: number) => Math.min(Math.max(at, from + 1), to - 1);
    const wheel = { deltaY: Math.sign(lines), deltaMode: 1, clientX: within(x, left, right), clientY: within(y, top, bottom), cancelable: true };
    this.wheel.run({ disabled: () => term.options.disableStdin!, setDisabled: (is) => void (term.options.disableStdin = is) }, () => {
      for (let n = Math.min(Math.abs(lines), term.rows); n > 0; n--) term.element!.dispatchEvent(new WheelEvent("wheel", wheel));
    });
    return true;
  }
  private route = () => touchRoute(this.term.modes.mouseTrackingMode, this.term.buffer.active.type, this.input !== "none");

  // ---- its place and its size

  mount(): void {
    if (this.term.element) return;
    this.term.open(this.el); // (it has to be in the page by now: letters are measured there)
    const pinch = { enabled: () => this.input === "field", fontSize: () => this.fontPx, setFontSize: this.hears.pinch };
    if (this.term.element) this.touch = installTouchScroll(this.term.element, { cellH: () => this.cell()?.height ?? 0, scroll: (...how) => this.finger(...how), coasts: () => routeCoasts(this.route()), pinch });
    this.takes(this.input);
  }
  private cell(): { width: number; height: number } | null {
    const it = (this.term as unknown as { _core?: { _renderService?: { dimensions?: { css?: { cell?: { width: number; height: number } } } } } })._core?._renderService?.dimensions?.css?.cell;
    return it?.width && it.height ? { ...it } : null; // (xterm.js changes its own with the letters)
  }
  /** What there is room for, in letters as the user chose them. `null`: nothing can be measured yet. */
  room(): Grid | null {
    const { options } = this.term, { fontSize } = options;
    options.fontSize = this.fontPx;
    const it = this.fitting.proposeDimensions(), cell = this.cell();
    options.fontSize = fontSize;
    clearTimeout(this.fitTimer);
    this.fitTimer = window.setTimeout(() => this.fits(), FITS_MS);
    if (!it || !cell || !(it.cols >= 2) || !(it.rows >= 2)) return null;
    const cols = Math.min(it.cols, 500), rows = Math.min(it.rows, 500), px = (all: number) => Math.min(Math.round(all * (window.devicePixelRatio || 1)), 65535);
    return { cols, rows, width: px(cols * cell.width), height: px(rows * cell.height) };
  }
  /** The largest letters with which all of it is in its place. (In the smallest ones its end may still be cut off.) */
  private fits(): void {
    const { options, cols, rows } = this.term;
    for (let px = this.fontPx; px >= TERM_FONT_MIN; px--) {
      options.fontSize = px;
      const room = this.fitting.proposeDimensions();
      if (!room || !(room.cols < cols || room.rows < rows)) return;
    }
  }
  fontSize(px: number): void {
    this.term.options.fontSize = this.fontPx = px;
  }
  retheme(): void {
    this.term.options.theme = theme();
  }

  // ---- typing

  takes(input: Input): void {
    const { term } = this;
    if (input !== this.input) this.touch?.stop();
    this.input = input;
    if (input === "field") this.makesField();
    if (input !== "field") this.field?.blur();
    if (input === "none") {
      term.blur();
      this.state.setState({ ctrl: false, alt: false });
    }
    // (a keyboard on the screen must not come up where nothing is typed. A word that is still being composed comes with the blur, just after it)
    if (term.textarea) term.textarea.inputMode = input === "keys" ? "text" : "none";
    if (input === "keys") term.options.disableStdin = false;
    else setTimeout(() => this.input !== "keys" && !this.isOver && (term.options.disableStdin = true));
  }
  /** On a phone only while a finger does something: else its keyboard doesn't come. */
  focus(): void {
    if (this.input === "field") this.field?.focus();
    else if (this.input === "keys") this.term.focus();
  }
  blur(): void {
    this.field?.blur();
    this.term.blur();
  }
  /** Another program is here: what the keyboard still composes, and a key held down, were for the one before. */
  lacksRun(): void {
    const { input } = this;
    this.input = "none"; // (so nothing of it is typed)
    this.field?.resetField();
    this.input = input;
    this.lets();
    // (xterm.js says a word that ends with this while nothing is drawn yet of the new one, and then nothing is typed)
    if (input === "keys" && document.activeElement === this.term.textarea) (this.term.blur(), this.term.focus());
  }
  /** Not by the user's own hand in the terminal, but beside it. `more` goes with it, or neither does. */
  paste(text: string, ...more: Uint8Array[]): boolean {
    this.field?.resetField();
    return this.pastes(text, ...more);
  }
  /** As one piece, whatever is in it: if the program knows of that, it can't take a part of it for keys. */
  private pastes(text: string, ...more: Uint8Array[]): boolean {
    if (!text) return true;
    const lines = text.replace(/\r?\n/g, "\r");
    this.lets();
    return this.hears.types(encoder.encode(this.term.modes.bracketedPasteMode ? `\x1b[200~${lines.replace(/[\x1b\x9b]/g, "")}\x1b[201~` : lines), ...more);
  }
  /** A key of the row under it. What the phone's keyboard still composes goes before it. `isPlain`: also with Ctrl or Alt held. */
  key(keys: string, isPlain = false): void {
    this.field?.resetField();
    if (isPlain) this.lets();
    this.typed(keys);
  }
  arrow(to: "A" | "B" | "C" | "D"): void {
    this.key(arrowSeq(to, this.state.getState(), this.term.modes.applicationCursorKeysMode), true);
  }
  holds(which: "ctrl" | "alt"): void {
    this.state.setState((it) => ({ [which]: !it[which] }));
  }
  lets(): void {
    this.state.setState({ ctrl: false, alt: false });
  }
  /** One letter or key: with what is held down. */
  private typed(keys: string): void {
    const { ctrl, alt } = this.state.getState(), bytes = encoder.encode(keys);
    if (ctrl || alt) this.lets();
    this.hears.types(ctrl || alt ? applyMods(bytes, { ctrl, alt }) : bytes);
  }
  private makesField(): void {
    if (this.field) return;
    const isOn = () => this.input === "field";
    this.field = createTermField(this.el, {
      typed: (letter) => isOn() && this.typed(letter),
      send: (text) => isOn() && this.hears.types(encoder.encode(text)),
      paste: (text) => isOn() && this.pastes(text),
      armed: () => this.state.getState().ctrl || this.state.getState().alt,
      disarm: () => this.lets(),
      focused: () => this.keepsInView(true),
      appCursor: () => this.term.modes.applicationCursorKeysMode,
      cursorAt: () => this.cursor(),
    });
    // (xterm.js takes the keyboard when it is tapped. The field takes it back at once, still in that tap: so the phone's keyboard comes up)
    this.el.addEventListener("focusin", (event) => isOn() && event.target === this.term.textarea && this.field!.focus(), true);
    this.el.addEventListener("click", () => isOn() && this.field!.focus());
    window.visualViewport?.addEventListener("resize", this.resized);
  }
  private readonly resized = () => this.keepsInView(false);
  /** The phone's keyboard came or went: the line where the user types stays on the screen. */
  private keepsInView(isNew: boolean): void {
    const height = window.visualViewport?.height ?? 0;
    if (!isNew && Math.abs(height - this.seenHeight) < KEYBOARD_PX) return;
    this.seenHeight = height;
    if (!this.field?.focused()) return;
    this.toEnd();
    this.field.place();
  }
  private cursor(): { left: number; top: number; height: number } | null {
    const screen = this.term.element?.querySelector(".xterm-screen")?.getBoundingClientRect(), cell = this.cell();
    const { baseY, cursorY, cursorX, viewportY } = this.term.buffer.active, row = baseY + cursorY - viewportY;
    if (!screen || !cell || row < 0 || row >= this.term.rows) return null;
    const { left, top } = this.el.getBoundingClientRect();
    return { left: screen.left - left + cursorX * cell.width, top: screen.top - top + row * cell.height, height: cell.height };
  }

  // ---- what is written there

  /** The last rows, as many as are asked for, as text to select in. */
  text(most: number): string {
    const { active } = this.term.buffer, row = (y: number) => active.getLine(y);
    return bufferText({
      length: active.length,
      text: (y, trim) => row(y)?.translateToString(trim) ?? "",
      wrapped: (y) => !!row(y)?.isWrapped,
      wideStart: (y) => row(y)?.getCell(0)?.getWidth() === 2,
      lastEmpty: (y) => row(y)?.getCell(this.term.cols - 1)?.getChars() === "",
    }, most);
  }
  /** Addresses in the line that this row is of, whole or not at all: none that may go on beyond the rows that are looked at. */
  private links(row: number): ILink[] {
    const { active } = this.term.buffer, at: { x: number; y: number }[] = [];
    let from = row, y = row, text = "";
    while (from > 0 && row - from < LINK_ROWS && active.getLine(from)?.isWrapped) from--;
    for (y = from; y - row < LINK_ROWS && (y === from || active.getLine(y)?.isWrapped); y++) {
      for (let x = 0; x < this.term.cols; x++) {
        const cell = active.getLine(y)?.getCell(x), letter = cell?.getWidth() === 0 ? "" : cell?.getChars() || " ";
        text += letter;
        for (const _ of letter.split("")) at.push({ x: x + 1, y: y + 1 });
      }
    }
    const isCutAbove = !!active.getLine(from)?.isWrapped, isCutBelow = !!active.getLine(y)?.isWrapped;
    const isWhole = (it: RegExpExecArray) => !(isCutAbove && !/\s/.test(text.slice(0, it.index))) && !(isCutBelow && it.index + it[0].length === text.length);
    return [...text.matchAll(/https?:\/\/[^\s"'<>`\u0000-\u001f]+/g)].filter(isWhole).map((it) => {
      const url = it[0].replace(/[.,;:!?)\]]+$/, "");
      return { text: url, range: { start: at[it.index], end: at[it.index + url.length - 1] }, activate: () => this.hears.link(url) };
    });
  }

  dispose(): void {
    this.isOver = true;
    clearTimeout(this.fitTimer);
    this.input = "none";
    window.visualViewport?.removeEventListener("resize", this.resized);
    this.touch?.dispose();
    this.field?.dispose();
    this.offs.forEach((it) => it.dispose());
    this.term.dispose();
    this.el.remove();
  }
}
