// The bytes pi's own TUI writes for a resumed session and a prompt sent from its editor, for
// prompt_marks_real_pi (src/core/prompt_marks_test.odin). No agent, no model, no session file:
// only pi-tui's renderer (TuiMainScreen, or TuiAltScreen for pi's default full screen) with a
// recording terminal, pi-coding-agent's UserMessageComponent and AssistantMessageComponent, and
// pi-tui's Editor, laid out as interactive mode lays them (a header, the chat, the editor).
// Read-only use of an installed pi. Writes <out>/<mode>-<phase>.bin:
//   resume     the first frame of a resumed session: two prompts and their answers (the second
//              answer quotes the first prompt at a line's start)
//   submitted  a prompt typed in the editor, then sent: the editor cleared, the message above it
//   answered   its answer, streamed in two frames
// Usage: node tests/pi-tui/capture.mjs <pi's node_modules/@earendil-works> <out dir>
//   (pi's managed install: ~/.pi/agent/install/releases/<version>/node_modules/@earendil-works)
import fs from "node:fs";
const [D, out] = process.argv.slice(2);
if (!D || !out) throw new Error("usage: capture.mjs <@earendil-works dir> <out dir>");
const tui = await import(D + "/pi-tui/dist/index.js");
const th = await import(D + "/pi-coding-agent/dist/modes/interactive/theme/theme.js");
const { UserMessageComponent } = await import(D + "/pi-coding-agent/dist/modes/interactive/components/user-message.js");
const { AssistantMessageComponent } = await import(D + "/pi-coding-agent/dist/modes/interactive/components/assistant-message.js");
th.initTheme("dark");
const W = 80, H = 24;
for (const mode of ["regular", "fullscreen"]) {
  let buf = "";
  const term = {
    start() {}, stop() {}, async drainInput() {},
    write(d) { buf += d; },
    get columns() { return W; }, get rows() { return H; }, get kittyProtocolActive() { return false; },
    moveBy(n) { buf += n > 0 ? `\x1b[${n}B` : n < 0 ? `\x1b[${-n}A` : ""; },
    hideCursor() { buf += "\x1b[?25l"; }, showCursor() { buf += "\x1b[?25h"; },
    clearLine() { buf += "\x1b[K"; }, clearFromCursor() { buf += "\x1b[J"; }, clearScreen() { buf += "\x1b[2J\x1b[H"; },
    setTitle() {}, setProgress() {}, setProgramStatus() {},
  };
  const ui = mode === "fullscreen" ? new tui.TuiAltScreen(term, false, undefined, {}) : new tui.TuiMainScreen(term, false, undefined);
  const chat = new tui.Container();
  const editor = new tui.Editor(ui, th.getEditorTheme(), {});
  ui.addChild(new tui.Text("pi (capture)", 1, 0));
  ui.addChild(chat);
  ui.addChild(editor);
  ui.setFocus(editor);
  const md = th.getMarkdownTheme();
  const user = (t) => { chat.addChild(new tui.Spacer(1)); chat.addChild(new UserMessageComponent(t, md, 1)); };
  const asst = (t) => chat.addChild(new AssistantMessageComponent({ role: "assistant", content: [{ type: "text", text: t }], stopReason: "stop" }, false, md, "Thinking...", 1));
  const phase = (name) => { fs.writeFileSync(`${out}/${mode}-${name}.bin`, buf); buf = ""; };
  user("explain the quick sort pivot choice");
  asst(Array.from({ length: 8 }, (_, i) => `answer line ${i + 1} about pivots`).join("\n\n"));
  user("now compare **merge sort** with it");
  asst("Merge sort is stable.\n\nexplain the quick sort pivot choice: as you asked before\n\n" + Array.from({ length: 6 }, (_, i) => `merge line ${i + 1}`).join("\n\n"));
  ui.start();
  ui.renderNow();
  phase("resume");
  editor.setText("write a haiku about rails");
  ui.renderNow();
  const text = editor.getText();
  editor.setText("");
  user(text);
  ui.renderNow();
  phase("submitted");
  const a = new AssistantMessageComponent(undefined, false, md, "Thinking...", 1);
  chat.addChild(a);
  a.updateContent({ role: "assistant", content: [{ type: "text", text: "Steel lines in the dusk" }] });
  ui.renderNow();
  a.updateContent({ role: "assistant", content: [{ type: "text", text: "Steel lines in the dusk\n\n" + Array.from({ length: 10 }, (_, i) => `rail verse ${i + 1}`).join("\n\n") }], stopReason: "stop" });
  ui.renderNow();
  phase("answered");
}
process.exit(0);
