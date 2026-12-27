# Changing Deckhand's window

For a coding agent, or a person, who edits the window: its colours, its keys, where things are and
what is in them. Deckhand writes this file, the three `*.d.ts` beside it, `lib/store.d.ts` and
`lib/protocol.gen.ts` at every launch, and a `tsconfig.json` when there is none, so `tsc -p .` checks
your panels. The rest of the folder is yours. In Deckhand's own repository the same files are in
`window/defaults/`, with the types in `types/`.

| File | What it is |
|---|---|
| `themes/<name>.json` | a theme |
| `keys.json`, `keys-macos.json`, `keys-linux.json`, `keys-windows.json` | shortcuts |
| `layouts/main.json` | where the slots are |
| `panels/<name>/panel.json`, `panels/<name>/main.js` | a panel: its slot, and its script |
| `lib/*.js` | modules your panels share |

Save a file and the window takes it over at once. Your file wins over the shipped one of the same
name; delete it to have the shipped one back.

**When a file is wrong, the window keeps what it had** and says why in `<name>.error` beside it:
`keys.error`, `layouts/main.error`, `themes/mine.error`, `panels/notes.error`. The file goes when the
next save loads. So after every edit look for `*.error`, and then look at the window:

- `deckhand check` reads every file, without a window, and says what is wrong.
- `deckhand shot out.png` draws the window to a picture. Look at it, in light and in dark.

If nothing can be seen or pressed any more, Ctrl-Alt-Shift-Escape goes back to the shipped layout and
keys until the next save.

## Themes

Start from a copy of a shipped theme (`window/defaults/themes/warm.json`): every value has to be
there. `name` is the file's name without `.json`, `label` is what Settings shows. `dark` and `light`
have the same colours each, as `#rrggbb` or `#rrggbbaa`. Text has to stay readable on `bg.base`,
`bg.panel` and `bg.elevated`.

## Keys

An action's id and its shortcut; `null` for none. The ids are `ActionId` in `deckhand.d.ts`.

```json
{ "palette": "cmd-k", "new_shell_tab": "shift-cmd-t", "usage_page": null }
```

Name only what you change. `keys-<os>.json` is read after `keys.json`, on that system only. A
shortcut needs `cmd`, `ctrl` or `alt`, or is a function key. Giving one to an action takes it from the
action that had it. Those of the Edit and Window menus (`cmd-c`, `cmd-z`, `cmd-m`, …) cannot be taken.

## Layouts

A tree of `row`, `column` and `slot`. The slots are `sidebar`, `work`, `inspector`, `ide`, `overlays`,
`status_bar`, `update_bar` and `kit_gallery`; each can be there once. A slot without a panel takes no
space.

```json
{
  "name": "main",
  "root": {
    "column": [
      {
        "grow": true,
        "row": [
          { "slot": "inspector", "when": "navigation.right_open", "size": 320 },
          { "slot": "work", "grow": true },
          { "slot": "sidebar", "when": "navigation.left_open", "size": { "from": "navigation.left_width", "default": 280, "min": 200, "max": 480 }, "collapsed_size": 48 }
        ]
      },
      { "slot": "status_bar" }
    ]
  },
  "layers": [{ "slot": "overlays" }]
}
```

- `grow`: takes the space that is left. `size`: that many pixels, or a field that has the number.
- `when`: there only while the field is true; `!` before it turns that around. A field is
  `navigation.left_open`, `navigation.right_open`, `navigation.left_width`, `navigation.right_width`,
  `navigation.drawer_width`, `desk.atlas_open` or one of the window's own (`ui.ide_open`).
- `collapsed_size`: with a `when`, the slot stays while the field is not true, that many pixels wide.
  Its panel is still drawn and has to fit: the shipped sidebar is 48 wide while `navigation.left_open`
  is false, and draws a slim rail when it reads that field.
- Columns of a row have a thin line between them. One whose `size` is from `navigation.left_width`,
  `navigation.right_width` or a `ui.` field is resized by dragging its edge; a double click there sets
  `default` again. The one with `grow` keeps 360 pixels: in a small window the others get narrower.
- `layers`: slots over the whole window, the last on top. Keep `overlays`: dialogs are in it.

## Panels

A folder with a `panel.json` and a `main.js`:

```json
{ "slot": "inspector", "order": 20, "height": 240 }
```

`order` sorts the panels of a slot, 0 unless given. `height` is in pixels; without one the panels of a
slot share it.

`main.js` has a view as its default export. `init` runs once, `render` whenever something it watches
changed:

```js
import { View } from "gpui-kit";
import { Button, EmptyState, Panel, Row, ScrollArea, Section, StatusPill, Text } from "deckhand-ui";
import { command, run, watch } from "deckhand";

export default class extends View {
  init() {
    this.sessions = watch((s) => s.views.sessions);
    this.current = watch((s) => s.views.desk?.session);
  }

  render() {
    const sessions = Object.values(this.sessions.value ?? {});
    if (sessions.length === 0) {
      return EmptyState.new("No sessions").action(Button.new("new").label("New session").on_click(() => run("new_session")));
    }
    return Panel.new()
      .child(Section.new("Sessions").count(sessions.length))
      .child(ScrollArea.new("list").children(sessions.map((s) =>
        Row.new()
          .spacing("sm")
          .inset("md", "xs")
          .selected(s.session === this.current.value)
          .on_click(() => command({ type: "session.focus", session: s.session }))
          .child(Text.new(s.title))
          .child(StatusPill.new("neutral", s.mark)))));
  }
}
```

- **What there is to import:** `deckhand` (the state and what can be done), `deckhand-ui` (the
  controls and page shells), `gpui-kit` (`View`, `div()` and the rest), `../../lib/store.js`
  (`shallow`), and your own files by a relative path. Each is described in its `.d.ts`. There is no
  npm, no network and no file access.
- **What a panel gets of the core, can send and never gets** stands at the head of `lib/store.d.ts`.
- **State:** what the core shows is in the store's `views`, each as the protocol has it. One that is
  missing was not read yet; an empty one has nothing. `watch` the smallest part you draw: a view is drawn again when that value changes, and only then. When the selector makes a new list or
  object, give `watch` the function `shallow` too, or it is drawn on every change.
- **Actions:** `command(...)` sends one of the core's commands as the user and resolves once it
  ended: look at `end`, which is `"ok"` when it was done. It never fails, and that the user is asked
  first is no end. `run(id)` does what a shortcut does. `setUi({...})` changes the `ui` slice, which all
  panels see and which is gone with the window. None of them works in `render`: use an event handler.
- **Your own fields:** after a handler changes one, `cx.notify()` draws the view again. Use the `cx` the
  handler is given, its last argument: that of `init` or `render` is no longer valid by then.
- **Looks:** use `deckhand-ui` with its tokens (`spacing("sm")`, `ink("muted")`, `tone("danger")`),
  not colours and pixels of your own. A dialog is a `FormModal`, a `FormSheet` or a `ConfirmModal`, and
  a page a `WorkspacePage`, a `ListDetailShell` or a `SettingsShell`; they have the focus, the Escape
  key and the unsaved changes right already. In Deckhand's repository the native (Rust) screens keep
  the same rule: only `deckhand-kit` pieces and theme tokens. A piece that is missing is added to
  `deckhand-kit` first, with an entry in `panels/kit_gallery/`, not built by hand in a screen or a panel.
  `node scripts/check-ui-kit.mjs` (panels) and `node scripts/check-native-kit.mjs` (Rust) check it; a
  line that has to break it ends with `// kit-lint-allow: <rule> (<why>)`.
- **States** such as `InputState.new()` and `OverlayState.new("modal")` are made in `init` and kept.
- **Surfaces:** `Surface.new(id, { kind: "terminal", … })` is a place the window fills: a terminal, an
  editor, a diff, a page. It is as large as what it is in.
- **Time:** a `render` that takes over half a second is stopped. Do slow work once, in `init` or a
  handler, and keep the result.

Your panels share one context and one store; the shipped ones have their own. A panel of yours with a
shipped one's name takes its place.

## Mods

A mod's pane (`[[panes]]` with `kind = "gpui"` in its `mod.toml`, docs/GUIDE.md, "Mods") is written the
same way, but it is not trusted as you are:

- It runs only as it was approved: a changed file has to be approved again.
- It has a context of its own, 64 MB, and 100 ms for a `render`. One that is stopped three times is
  not run again until it is reloaded.
- `action(id)` runs one of its own actions, and that is all it can do; and only when the user asks for
  it, in the handler of a click, a key or a submit and before its first `await`; not in a `watch()` that
  hears of what the handler changed. `command`, `run`, `toast`, `Surface` and `ModSlot` are not for it,
  nor are dialogs, page shells, the clipboard and links.
  `setUi` changes the `ui` slice of its own panes only.
- It cannot take the keyboard: its `InputState` and `TextAreaState` have no `focus()`. Nor does it draw
  or hear of the mouse outside its pane: no `on_mouse_down_out`, no `on_drop`,
  and nothing that opens over the window: no `Select` or `SelectState` (use `SegmentedControl` or `Tabs`), no `CodeEditor` (use `TextArea`),
  no `Tooltip` and no `tooltip()`. The label of its `IconButton` is for screen readers only.
- Some of the state is left out: the library, queued answers, the text of diffs, search results.

A panel shows it with `ModSlot.new(id, { mod: "tidy", pane: "main" })`. The window marks it as the
mod's.

## In Deckhand's repository

```sh
bun run --cwd window/defaults typecheck   # the panels against the types
bun test window/defaults/tests/ide.test.ts   # one file for each part of the window
cargo test --manifest-path window/Cargo.toml -p deckhand-shell
```

A new panel's test takes its core from `tests/core.ts`: Deckhand's own engine, which refuses a view, a
reply or a command that the protocol doesn't have. It never stubs one (`check-ui-kit.mjs`).

`types/*.d.ts` are generated from what the runtime has:
`DECKHAND_WRITE_TYPES=1 cargo test --manifest-path window/Cargo.toml -p deckhand-shell dts`.
