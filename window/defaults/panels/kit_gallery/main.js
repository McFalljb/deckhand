// Every component of `deckhand-ui`, drawn once in each state it has: what the design system looks like
// in the theme that is on. `setUi({ kit_gallery: true })` shows it over the window. All of it is a
// preview: nothing here sends the core a command.

import { View, div } from "gpui-kit";
import {
  Area, Badge, BrandMark, Button, Card, Checkbox, CodeEditor, CodeEditorState, CommandPalette, ConfirmModal, ContextMenu, DataTable, Divider, DropArea, EmptyState, FormModal, FormSheet, HeaderBar, HeaderTabs, HeldList, HighlightedText, Icon, IconButton, InlineEditRow, InlineEditState, Input,
  InputState, InspectorPanel, Kbd, KeyValueRow, ListDetailShell, MenuState, OverlayState, PaletteState, Panel, Row, RowList, RowListState, ScrollArea, SearchInput, Section, SegmentedControl, Select, SelectState, SettingRow,
  SettingsGroup, SettingsShell, Stack, StatusPill, Switch, TableState, Tabs, Text, TextArea, TextAreaState, Tooltip, TreeList, TreeRow, TreeState, WorkspacePage,
} from "deckhand-ui";
import { setUi, toast, watch } from "deckhand";

// ---- what there is, and what a search finds ----

/** The families the header switches between; the first is all of them. */
export const FAMILIES = ["All", "Foundations", "Controls", "Data", "Shells"];

/** The sections in reading order; `grow` is a section's share of its row. A specimen is its id, its label, and words that find it besides. */
export const SECTIONS = [
  {
    id: "foundations",
    title: "Typography, badges and status",
    family: "Foundations",
    grow: 11.6,
    specimens: [
      ["type", "Type", "text typography display heading title body muted mono code font size weight"],
      ["ink", "Ink", "text color link accent success warning danger info"],
      ["badge", "Badge", "badge count tone"],
      ["status", "Status", "statuspill pill state tone dot"],
      ["keys", "Keys", "kbd keycap shortcut chord keyboard"],
      ["divider", "Divider", "hairline vertical horizontal separator"],
      ["icons", "Icons", "icon svg logo pi claude codex copilot antigravity terminal browser worktree dry-dock pencil split"],
      ["brand", "Brand", "brandmark skipper logo mark deckhand app icon"],
      ["areas", "Areas", "area headerbar headertabs atlas dry dock violet green colour color tint band header"],
    ],
  },
  {
    id: "controls",
    title: "Buttons and selection",
    family: "Controls",
    grow: 10.6,
    specimens: [
      ["variants", "Variants", "button primary secondary subtle ghost danger"],
      ["sizes", "Sizes", "button small medium large"],
      ["states", "States", "button disabled loading selected"],
      ["toolbar", "Toolbar", "iconbutton icon button tooltip selected disabled loading"],
      ["segments", "Segments", "segmentedcontrol mode switch"],
      ["tabs", "Tabs", "tabs view"],
      ["switches", "Switch", "switch toggle on off disabled"],
      ["checks", "Checkbox", "checkbox checked disabled"],
      ["dialogs", "Overlays", "formmodal formsheet confirmmodal commandpalette heldlist dialog button"],
      ["choice", "Choice", "row list radio select one harness disabled"],
    ],
  },
  {
    id: "inputs",
    title: "Inputs and inline editing",
    family: "Controls",
    grow: 11.2,
    specimens: [
      ["fields", "Input", "input searchinput text field placeholder disabled search"],
      ["area", "Text area", "textarea multiline prompt disabled"],
      ["code", "Code editor", "codeeditor source markdown toml highlight line numbers wrap find disabled"],
      ["selects", "Select", "select dropdown harness theme disabled"],
      ["match", "Match", "highlightedtext search result tooltip hover"],
      ["rows", "Setting row", "settingrow settingsgroup field hint error validation form"],
      ["inline", "Inline edit", "inlineeditrow rename edit in place"],
    ],
  },
  {
    id: "data",
    title: "Data table, file tree and empty state",
    family: "Data",
    grow: 5,
    specimens: [
      ["table", "Table", "datatable rows columns sort sessions duration tokens"],
      ["tree", "File tree", "treelist treerow contextmenu droparea explorer files folder menu right click git keyboard drag drop"],
      ["paneDrop", "Drag a tab", "droparea pane split move center edge drag preview"],
      ["list", "Row list", "rowlist search results headings fold virtual long replace strike"],
      ["empty", "Empty state", "emptystate nothing call to action"],
    ],
  },
  {
    id: "shells",
    title: "Surfaces and shells",
    family: "Shells",
    grow: 7,
    specimens: [
      ["surfaces", "Surfaces and inspector", "panel card section stack row scrollarea inspectorpanel keyvaluerow elevation"],
      ["jobs", "List and detail", "listdetailshell master search empty"],
      ["preferences", "Settings", "settingsshell settingsgroup settingrow pages workspacepage"],
    ],
  },
];

/**
 * The sections a search leaves, each with the specimens it leaves. Every word has to be found; a
 * section found by its title keeps all of its specimens.
 */
export function visibleSections(query, family = FAMILIES[0]) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const found = (text) => words.every((word) => text.toLowerCase().includes(word));
  return SECTIONS.filter((section) => family === FAMILIES[0] || section.family === family)
    .map((section) => (found(section.title) ? section : { ...section, specimens: section.specimens.filter(([, label, more]) => found(`${label} ${more}`)) }))
    .filter((section) => section.specimens.length > 0);
}

/** `warm` as `Warm`; what a setting is before the core has said, or `fallback`. */
export const titled = (name, fallback) => (name ? name[0].toUpperCase() + name.slice(1) : fallback);

/** Deckhand's own icons (`assets/icons`). */
export const ICONS = ["deckhand", "pi", "claude", "codex", "copilot", "antigravity", "terminal", "browser", "app-tab", "worktree", "dry-dock", "pencil", "split-h", "split-v"];

/**
 * Sample sessions: title, harness, state, seconds, tokens.
 * @type {[string, string, string, number, number][]}
 */
export const SESSIONS = [
  ["Port the terminal renderer", "Claude Code", "Running", 2538, 184200],
  ["Fix flaky holder handshake", "Codex", "Needs you", 754, 61800],
  ["Review release notes", "pi", "Done", 96, 8400],
  ["Nightly dependency audit", "pi", "Done", 1287, 42100],
  ["Theme contrast sweep", "Copilot", "Failed", 41, 3900],
];

/** Seconds as a table shows them. */
export const duration = (seconds) => (seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, "0")}s`);

/** Tokens as a table shows them. */
export const tokens = (count) => `${(count / 1000).toFixed(1)}k`;

const PROMPT = "Check every lockfile for advisories.\nOpen one pull request per fix, and say what changed.";
/** @type {{ id: string; title: string; schedule: string; prompt: string; tone: "success" | "warning" | "neutral"; state: string; runs: string; cost: string }[]} */
const JOBS = [
  { id: "nightly", title: "Nightly audit", schedule: "daily", prompt: PROMPT, tone: "success", state: "Healthy", runs: "42", cost: "$1.18" },
  { id: "triage", title: "Issue triage", schedule: "weekdays", prompt: "Label new issues and flag duplicates.", tone: "warning", state: "Needs you", runs: "17", cost: "$0.64" },
  { id: "digest", title: "Weekly digest", schedule: "weekly", prompt: "Summarize last week’s merged changes.", tone: "neutral", state: "Paused", runs: "6", cost: "$0.22" },
];

const COMMANDS = [
  { id: "new_session", label: "New session", section: "Sessions", detail: "In the selected project", shortcut: "shift-cmd-n" },
  { id: "new_claude_tab", label: "New Claude Code tab", section: "Sessions", shortcut: "alt-cmd-t" },
  { id: "reopen_closed_tab", label: "Reopen closed tab", section: "Sessions", detail: "Nothing was closed yet", shortcut: "shift-cmd-t", disabled: true },
  { id: "toggle_left", label: "Toggle sidebar", section: "View", shortcut: "cmd-b" },
  { id: "toggle_right", label: "Toggle inspector", section: "View", shortcut: "alt-cmd-b" },
  { id: "settings", label: "Open settings", section: "Deckhand", shortcut: "cmd-," },
];

/** What a `SelectState` is made with: values, labels. @type {[string[], string[]]} */
const HARNESSES = [["pi", "claude", "codex", "copilot"], ["pi", "Claude Code", "Codex", "Copilot"]];
/** @type {[string[], string[]]} */
const THEMES = [["deckhand", "standard", "ghostty", "warm"], ["Deckhand", "Standard", "Ghostty", "Warm"]];
/** @type {[string[], string[]]} */
const SCHEDULES = [["hourly", "daily", "weekdays", "weekly"], ["Every hour", "Every day at 02:00", "Weekdays at 09:00", "Mondays at 08:30"]];
/** @type {["neutral" | "accent" | "info" | "success" | "warning" | "danger", string][]} */
const TONES = [["neutral", "Idle"], ["accent", "Active"], ["info", "Queued"], ["success", "Running"], ["warning", "Blocked"], ["danger", "Failed"]];
/** @type {["xl" | "lg" | "md" | "sm", "semibold" | "medium" | "normal", "primary" | "secondary" | "muted", string][]} */
const ROLES = [
  ["xl", "semibold", "primary", "Display"],
  ["lg", "semibold", "primary", "Heading"],
  ["md", "medium", "primary", "Title"],
  ["md", "normal", "secondary", "Body, what a panel is written in"],
  ["sm", "normal", "muted", "Muted, for what supports it"],
];

/** @type {("primary" | "secondary" | "muted" | "link" | "accent" | "success" | "warning" | "danger" | "info")[]} */
const INKS = ["primary", "secondary", "muted", "link", "accent", "success", "warning", "danger", "info"];

/** @type {("sm" | "md" | "lg" | "xl")[]} */
const BRAND_SIZES = ["sm", "md", "lg", "xl"];

/** @type {("primary" | "secondary" | "subtle" | "ghost" | "danger")[]} */
const VARIANTS = ["primary", "secondary", "subtle", "ghost", "danger"];

/** @type {["none" | "atlas" | "dock", string, string][]} */
const AREAS = [["none", "folder", "No area"], ["atlas", "bot", "Atlas"], ["dock", "dry-dock", "Dry Dock"]];

const SETTINGS_PAGES = [["appearance", "Appearance", "palette", "theme dark light"], ["sessions", "Sessions", "terminal", "restore shell"], ["keyboard", "Keyboard", "case-sensitive", "shortcuts"]];

const DEFAULTS = { title: "Untitled session", harness: "claude", restore: true };

// ---- small compositions ----

/** One specimen: its label in the margin, then its states. */
const specimen = (label, ...states) =>
  Row.new()
    .align("start")
    .spacing("md")
    .child(Text.new(label).size("xs").ink("muted").w(60).flex_none())
    .child(Row.new().align("center").spacing("sm").flex_wrap().flex_1().min_w_0().children(states));

/** A field of a form, with what helps or what is wrong under it. */
const field = (label, control, hint, error = "") =>
  Stack.new()
    .spacing("xs")
    .child(Text.new(label).weight("medium"))
    .child(control)
    .child(Text.new(error || hint).size("sm").ink(error ? "danger" : "muted").wrap());

/** A shell at the size of a specimen, in a card's edge. */
const framed = (shell) => Card.new().inset("none").spacing("none").overflow_hidden().h_full().min_w_0().child(shell);

const chosenIndex = (list, value) => Math.max(0, list.indexOf(value));

export default class KitGallery extends View {
  init() {
    this.theme = watch((s) => s.settings.theme);
    this.appearance = watch((s) => s.settings.appearance);

    this.compact = false;
    this.shortCrumbs = false;
    this.family = FAMILIES[0];
    this.search = InputState.new("Search components");
    this.search.on("change", (_, cx) => cx.notify());

    // selection
    this.segment = 1;
    this.tab = 0;
    this.areaTab = 0;
    this.harness = "claude";
    this.notify = true;
    this.telemetry = false;
    this.include = { tests: true, docs: false };

    // inputs
    this.filled = InputState.new("Session title", "Port the terminal renderer");
    this.blank = InputState.new("Add a title");
    this.locked = InputState.new("", "deckhand-core 1.4.0");
    this.find = InputState.new("Filter sessions");
    this.notes = TextAreaState.new("What should the agent do?", PROMPT);
    this.lockedNotes = TextAreaState.new("", "Written by the job. Edit the job to change it.");
    this.steps = CodeEditorState.new("markdown", "What should the agent do?", `## Steps\n\n${PROMPT}\n\n- Run the *whole* suite\n- Say what broke, with \`file:line\`\n`);
    this.lockedCode = CodeEditorState.new("toml", "", 'name = "web"\nports = [5173]', false);
    this.pickHarness = SelectState.new(...HARNESSES, "claude");
    this.pickTheme = SelectState.new(...THEMES, "deckhand");
    this.lockedSchedule = SelectState.new(...SCHEDULES, "daily");
    this.budget = InputState.new("Turns", "40");
    this.port = InputState.new("Port", "99999");
    this.inlineTitle = InlineEditState.new("Session", "Port the terminal renderer");
    this.inlineBranch = InlineEditState.new("Branch", "feat/metal");

    // data
    this.sessions = TableState.new(["Session", "Harness", "State", "Duration", "Tokens"], [200, 104, 86, 84, 74], ["Duration", "Tokens"]);
    this.sessions.set_rows(
      SESSIONS.map(([title, harness, state, seconds, count]) => ({
        id: title,
        cells: [title, harness, state, { text: duration(seconds), sort: seconds }, { text: tokens(count), sort: count }],
      })),
    );

    // shells
    this.shell = "surfaces";
    this.files = TreeState.new();
    this.fileMenu = MenuState.new();
    this.fileName = InputState.new("Name", "notes.md");
    this.job = JOBS[0].id;
    this.findJob = InputState.new("Search jobs");
    this.findJob.on("change", (_, cx) => cx.notify());
    this.page = SETTINGS_PAGES[0][0];
    this.settingsTheme = SelectState.new(...THEMES, "deckhand"); // its own: a state is one control's
    this.findSetting = InputState.new("Search settings");
    this.findSetting.on("change", (_, cx) => cx.notify());

    // overlays
    this.modal = OverlayState.new("modal");
    this.working = OverlayState.new("modal");
    this.works = false; // what holds that one
    this.editing = null;
    this.jobName = InputState.new("Name the job", JOBS[0].title);
    this.jobSchedule = SelectState.new(...SCHEDULES, JOBS[0].schedule);
    this.jobPrompt = TextAreaState.new("What should it do?", JOBS[0].prompt);
    for (const state of [this.jobName, this.jobPrompt]) state.on("change", (_, cx) => this.jobChanged(cx));

    this.sheet = OverlayState.new("sheet");
    this.sheetTitle = InputState.new("Title", DEFAULTS.title);
    this.sheetHarness = SelectState.new(...HARNESSES, DEFAULTS.harness);
    this.sheetRestore = DEFAULTS.restore;
    this.sheetTitle.on("change", (_, cx) => this.defaultsChanged(cx));

    this.confirm = OverlayState.new("modal");
    this.found = RowListState.new("Search results");
    this.found.set_buttons([
      { id: "leave", icon: "x", label: "Leave out, Space", key: "space" },
      { id: "take", icon: "undo-2", label: "Take back in, Space", key: "space", off: true },
    ]);
    this.found.set_rows([
      { id: "a", label: "main.rs", detail: "src", icon: "file", heading: true, count: 2 },
      { id: "a1", label: "let deck = Deck::new();", at: [4, 8], lead: "12" },
      { id: "a2", label: "deck.open(session)", at: [0, 4], lead: "340" },
      { id: "b", label: "README.md", icon: "file-text", heading: true, count: 1 },
      { id: "b1", label: "A deck for coding agents", at: [2, 6], lead: "3" },
      { id: "d", label: "tour.md", detail: "docs", icon: "file-text", heading: true, count: 2, acts: true },
      { id: "d1", label: "Open the deck", at: [9, 13], lead: "7", with: "bridge", acts: true },
      { id: "d2", label: "The deck is left out", at: [4, 8], lead: "9", with: "bridge", acts: true, off: true },
      { id: "c", label: "Outline", heading: true },
      { id: "c1", label: "Deck" },
      { id: "c2", label: "open", depth: 1 },
      { id: "e", label: "Commits", heading: true },
      { id: "e1", label: "Keep the deck open while it loads", trail: "3d" },
    ]);
    this.held = false;
    this.palette = PaletteState.new();
    this.palette.set_items(COMMANDS);
  }

  /** Changes fields of this view and draws it again. */
  set(cx, fields) {
    Object.assign(this, fields);
    cx.notify();
  }

  resetJob(job) {
    this.editing = job;
    const draft = job ?? JOBS[0];
    this.jobName.set_value(draft.title);
    this.jobSchedule.set_value(draft.schedule);
    this.jobPrompt.set_value(draft.prompt);
    this.modal.set_dirty(false);
  }

  jobChanged(cx) {
    const draft = this.editing ?? JOBS[0];
    this.modal.set_dirty(this.jobName.value() !== draft.title || this.jobPrompt.value() !== draft.prompt || this.jobSchedule.value() !== draft.schedule);
    cx.notify();
  }

  defaultsChanged(cx) {
    this.sheet.set_dirty(this.sheetTitle.value() !== DEFAULTS.title || this.sheetHarness.value() !== DEFAULTS.harness || this.sheetRestore !== DEFAULTS.restore);
    cx.notify();
  }

  // ---- specimens, by id ----

  type() {
    const line = (sample, spec) => Row.new().align("baseline").justify("between").spacing("md").child(sample).child(Text.new(spec).size("xs").ink("muted").mono().flex_none());
    return Stack.new()
      .spacing("xs")
      .children(ROLES.map(([size, weight, ink, sample]) => line(Text.new(sample).size(size).weight(weight).ink(ink), `${size} ${weight}`)))
      .child(line(Text.new("~/work/deckhand 07a68f17").size("sm").mono(), "sm mono"));
  }

  ink() {
    return specimen("Ink", ...INKS.map((ink) => Text.new(titled(ink, "")).size("xs").weight("medium").ink(ink)));
  }

  badge() {
    return specimen("Badge", ...TONES.map(([tone]) => Badge.new(titled(tone, "")).tone(tone)));
  }

  status() {
    return specimen("Status", ...TONES.map(([tone, word]) => StatusPill.new(tone, word)));
  }

  keys() {
    return specimen("Keys", ...["cmd-k", "shift-cmd-t", "alt-cmd-b", "ctrl-alt-shift-escape"].map((keys) => Kbd.new(keys)));
  }

  match() {
    return specimen(
      "Match",
      HighlightedText.new("Reopen closed tab", "closed"),
      Divider.new().vertical(),
      Tooltip.new("A tooltip says what an icon alone cannot").child(Text.new("Point here for a tooltip").ink("link")),
    );
  }

  divider() {
    const word = (text) => Text.new(text).size("sm").ink("secondary");
    return specimen(
      "Divider",
      Stack.new()
        .spacing("sm")
        .flex_1()
        .child(Row.new().spacing("sm").child(word("main")).child(Divider.new().vertical()).child(word("3 ahead")).child(Divider.new().vertical()).child(word("clean")))
        .child(Divider.new())
        .child(Divider.new().accent()),
    );
  }

  /** The same place in no area, and in each there is. */
  areas() {
    const place = ([area, icon, name]) =>
      Area.new(area)
        .w_full()
        .child(
          HeaderBar.new()
            .h(36)
            .inset("sm", "none")
            .spacing("sm")
            .child(Icon.new(icon).size("sm").ink("accent"))
            .child(HeaderTabs.new(`area-tabs-${area}`, ["Chat", "Inbox", "Memory"], [0, 2, 0]).index(this.areaTab).on_select((areaTab, cx) => this.set(cx, { areaTab }))),
        )
        .child(
          Row.new()
            .inset("sm")
            .spacing("sm")
            .child(Row.new().id(`area-row-${area}`).flex_1().min_w_0().inset("sm", "xs").selected(true).on_click(() => {}).child(Text.new(name).truncate()))
            .child(Badge.new("Accent").tone("accent"))
            .child(Button.new(`area-new-${area}`).label("New").size("sm").variant("primary")),
        );
    return specimen("Areas", Stack.new().spacing("sm").flex_1().min_w_0().children(AREAS.map((one) => Card.new().inset("none").spacing("none").overflow_hidden().child(place(one)))));
  }

  icons() {
    return Row.new()
      .flex_wrap()
      .children(ICONS.map((name) => Row.new().spacing("sm").inset("none", "xs").w("19%").child(Icon.new(name).ink("primary")).child(Text.new(name).size("xs").ink("muted"))));
  }

  brand() {
    return specimen("Brand", ...BRAND_SIZES.map((size) => BrandMark.new().size(size)));
  }

  variants() {
    return specimen("Variants", ...VARIANTS.map((variant) => Button.new(`variant-${variant}`).label(titled(variant, "")).variant(variant)));
  }

  sizes() {
    return specimen("Sizes", Button.new("size-sm").label("Small").size("sm"), Button.new("size-md").label("Medium"), Button.new("size-lg").label("Large").size("lg"));
  }

  states() {
    return specimen(
      "States",
      Button.new("state-icon").label("With icon").icon("terminal"),
      Button.new("state-selected").label("Selected").selected(true),
      Button.new("state-disabled").label("Disabled").disabled(true),
      Button.new("state-loading").label("Loading").loading(),
    );
  }

  toolbar() {
    const tools = [["plus", "New tab"], ["split-h", "Split right"], ["split-v", "Split down"], ["pencil", "Rename"], ["refresh-cw", "Reload"], ["settings", "Settings"]];
    return specimen(
      "Toolbar",
      ...tools.map(([icon, label]) => IconButton.new(`tool-${icon}`, icon, label)),
      Divider.new().vertical(),
      IconButton.new("tool-starred", "star", "Starred").selected(true),
      IconButton.new("tool-disabled", "undo-2", "Nothing to undo").disabled(true),
      IconButton.new("tool-loading", "download", "Fetching").loading(true),
      IconButton.new("tool-stop", "circle-x", "Stop the run").variant("danger"),
    );
  }

  segments() {
    return specimen("Segments", SegmentedControl.new("segments", ["List", "Board", "Timeline"]).index(this.segment).on_select((segment, cx) => this.set(cx, { segment })));
  }

  tabs() {
    return specimen("Tabs", Tabs.new("tabs", ["Changes", "Checks", "Comments"]).index(this.tab).on_select((tab, cx) => this.set(cx, { tab })));
  }

  switches() {
    return specimen(
      "Switch",
      Switch.new("switch-notify").label("Notify").checked(this.notify).on_change((notify, cx) => this.set(cx, { notify })),
      Switch.new("switch-telemetry").label("Verbose").checked(this.telemetry).on_change((telemetry, cx) => this.set(cx, { telemetry })),
      Switch.new("switch-disabled").label("Managed").checked().disabled(true),
    );
  }

  checks() {
    const check = (key, label) =>
      Checkbox.new(`check-${key}`)
        .label(label)
        .checked(this.include[key])
        .on_change((on, cx) => this.set(cx, { include: { ...this.include, [key]: on } }));
    return specimen("Checkbox", check("tests", "Tests"), check("docs", "Docs"), Checkbox.new("check-disabled").label("Generated").checked().disabled(true));
  }

  dialogs() {
    return specimen(
      "Overlays",
      Button.new("dialog-modal").label("Modal").on_click((_, cx) => this.open(cx, this.modal)),
      Button.new("dialog-held-modal").label("Held modal").on_click((_, cx) => ((this.works = true), this.open(cx, this.working))),
      Button.new("dialog-sheet").label("Sheet").on_click((_, cx) => this.open(cx, this.sheet)),
      Button.new("dialog-confirm").label("Confirm").on_click((_, cx) => this.open(cx, this.confirm)),
      Button.new("dialog-palette").label("Palette").on_click(() => this.palette.open()),
      // (what a held key shows: here the button does, and takes it away)
      Button.new("dialog-held").label("Held list").selected(this.held).on_click((_, cx) => this.set(cx, { held: !this.held })),
    );
  }

  choice() {
    const [ids, names] = HARNESSES;
    return specimen(
      "Choice",
      Stack.new()
        .spacing("xxs")
        .flex_1()
        .children(
          ids.map((id, i) =>
            Row.new()
              .spacing("sm")
              .inset("sm", "xs")
              .label(names[i])
              .selected(id === this.harness)
              .on_click((_, cx) => this.set(cx, { harness: id }))
              .child(Icon.new(id).ink(id === this.harness ? "accent" : "secondary"))
              .child(Text.new(names[i]).flex_1())
              .child(Icon.new("check").size("sm").ink("accent").opacity(id === this.harness ? 1 : 0)),
          ),
        )
        .child(
          // only a row that can be pressed has a disabled look
          Row.new()
            .spacing("sm")
            .inset("sm", "xs")
            .label("Antigravity")
            .disabled(true)
            .on_click(() => toast("Would choose Antigravity", "info"))
            .child(Icon.new("antigravity").ink("secondary"))
            .child(Text.new("Antigravity").flex_1())
            .child(Text.new("Not installed").size("xs").ink("muted")),
        ),
    );
  }

  fields() {
    const pair = (...inputs) => Row.new().spacing("sm").children(inputs.map((input) => input.flex_1().min_w_0()));
    return Stack.new()
      .spacing("sm")
      .child(pair(Input.new(this.filled).label("Session title"), Input.new(this.blank).label("Empty title")))
      .child(pair(SearchInput.new(this.find), Input.new(this.locked).label("Core version").prefix(Icon.new("cpu").size("sm").ink("muted")).disabled(true)));
  }

  area() {
    return Stack.new()
      .spacing("sm")
      .child(TextArea.new(this.notes).label("Prompt").height(76))
      .child(TextArea.new(this.lockedNotes).label("Managed prompt").height(40).disabled(true));
  }

  code() {
    return Stack.new()
      .spacing("sm")
      .child(CodeEditor.new(this.steps).label("Steps").height(180))
      .child(CodeEditor.new(this.lockedCode).label("Managed service").height(60).toolbar(false).disabled(true));
  }

  selects() {
    return Row.new()
      .spacing("sm")
      .child(Select.new(this.pickHarness).label("Harness").flex_1().min_w_0())
      .child(Select.new(this.pickTheme).label("Theme").flex_1().min_w_0())
      .child(Select.new(this.lockedSchedule).label("Managed schedule").disabled(true).flex_1().min_w_0());
  }

  rows() {
    return SettingsGroup.new("Job limits")
      .child(SettingRow.new("row-budget", "Turn budget", Input.new(this.budget).label("Turn budget").w(120)).description("Ends a run that goes on."))
      .child(SettingRow.new("row-port", "Preview port", Input.new(this.port).label("Preview port").invalid().w(120)).error("Use 1024 to 65535."));
  }

  inline() {
    const saved = (value) => toast(`Saved “${value}” (preview only)`, "success");
    return Stack.new()
      .child(InlineEditRow.new(this.inlineTitle).on_save(saved))
      .child(
        Row.new()
          .spacing("sm")
          .child(InlineEditRow.new(this.inlineBranch).on_save(saved).flex_1().min_w_0())
          .child(IconButton.new("inline-start", "pencil", "Edit the branch in place").on_click(() => this.inlineBranch.edit())),
      );
  }

  table() {
    return framed(DataTable.new(this.sessions, "Recent sessions").on_open((id) => toast(`Would open “${id}”`, "info"))).h(182).flex_none();
  }

  /** Its rows in each state; the keyboard, a click and the menu do what they would, and nothing is done to a file. */
  tree() {
    const menu = (x, y) =>
      this.fileMenu.open(
        [
          { id: "open", label: "Open", icon: "file", shortcut: "enter" },
          { id: "paste", label: "Paste", shortcut: "cmd-v", disabled: true },
          { id: "ignored", label: "Show ignored files", checked: true, separated: true },
          { id: "trash", label: "Move to Trash", icon: "delete", shortcut: "cmd-backspace", danger: true, separated: true },
        ],
        x,
        y,
      );
    const row = (id, name, icon) => TreeRow.new(`tree-${id}`, name, icon).drag(`/preview/${name}`).on_click(() => this.files.focus()).on_menu(menu);
    const rows = [
      row("open", "src", "folder-open").folder(true).ink("warning").dot(),
      row("changed", "renderer.rs", "file").depth(1).ink("warning").letter("M").cursor(),
      row("chosen", "glyphs.rs", "file").depth(1).ink("success").letter("A").selected(true),
      row("busy", "shaders.metal", "file").depth(1).busy(),
      row("closed", "docs", "folder").folder(false).on_drop(() => toast("Would move them into docs", "info")),
      row("found", "README.md", "file-text").note("web/client"),
      row("faded", "target", "folder").folder(false).faded(),
      row("named", "New file", "file").field(Input.new(this.fileName).label("Name of the new file").size("sm")),
    ];
    const list = TreeList.new(this.files, "Files, a preview")
      .rows(rows.length, 0)
      .keys(["cmd-n"])
      .on_key((key) => toast(`The tree has the key ${key}`, "info"))
      .on_menu(menu)
      .children(rows);
    return framed(DropArea.new("tree-drop").on_drop((paths) => toast(`Would take ${paths.length} files`, "info")).child(Stack.new().inset("xs").size_full().child(list)))
      .h(216)
      .flex_none();
  }

  paneDrop() {
    return framed(Stack.new().size_full().spacing("sm").inset("sm")
      .child(div().id("sample-tab").drag_paths(["/deckhand-tab/1/Notes"]).child(Text.new("Drag Notes ↓").ink("accent")))
      .child(DropArea.new("sample-pane").flex_1().on_tab_drop((_, zone) => toast(zone === "center" ? "Would move Notes here" : `Would split ${zone}`, "info"), [1], [1], [1])
        .child(Text.new("Drop on an edge to split, or in the center to move.").wrap()))).h(180).flex_none();
  }

  list() {
    return framed(RowList.new(this.found).on_open((id, aside) => toast(`Would open “${id}”${aside ? " to the side" : ""}`, "info"))).h(140).flex_none();
  }

  empty() {
    return framed(
      EmptyState.new("No scheduled jobs")
        .icon("dry-dock")
        .description("A job starts an agent on a schedule.")
        .action(Button.new("empty-create").label("Create job").icon("plus").variant("primary").on_click((_, cx) => this.open(cx, this.modal))),
    ).h(180).flex_none();
  }

  /** The shells a search leaves, one at a time. */
  shells(specimens) {
    const ids = specimens.map(([id]) => id);
    const shown = chosenIndex(ids, this.shell);
    return Stack.new()
      .spacing("md")
      .child(Tabs.new("shells", specimens.map(([, label]) => label)).index(shown).on_select((index, cx) => this.set(cx, { shell: ids[index] })))
      .child(Stack.new().h(330).child(this[ids[shown]]()));
  }

  surfaces() {
    const ladder = Panel.new().frame("sidebar")
      .inset("lg")
      .spacing("md")
      .child(Section.new("Panel").count(3).action(IconButton.new("surface-add", "plus", "Add a card").size("sm")).child(Text.new("A whole panel's ground.").size("sm").ink("muted")))
      .child(
        Card.new()
          .child(Section.new("Card").count(2).child(Text.new("Raised, for one thing.").size("sm").ink("muted")))
          .child(
            Row.new()
              .spacing("sm")
              .child(Card.new().flex_1().min_w_0().child(Text.new("Nested").weight("medium")).child(Text.new("Radius md, inset md").size("sm").ink("muted")))
              .child(Card.new().flex_1().min_w_0().child(Text.new("Nested").weight("medium")).child(Text.new("Border default").size("sm").ink("muted"))),
          ),
      )
      .child(Section.new("Section").count(12).child(Text.new("A titled group, with a count and its actions.").size("sm").ink("muted")));
    const facts = Stack.new().child(KeyValueRow.new("Harness", "Claude Code")).child(KeyValueRow.new("Branch", "feat/metal").mono()).child(KeyValueRow.new("Started", "42 minutes ago"));
    const usage = Stack.new().child(KeyValueRow.new("Tokens", "184.2k")).child(KeyValueRow.new("Cost", "$2.31"));
    const inspector = InspectorPanel.new("inspector", "Inspector")
      .section("session", "Session", facts)
      .section("usage", "Usage", usage, "2")
      .section("files", "Changed files", Text.new("src/renderer.rs").size("sm").mono(), "7", "closed")
      .on_close(() => toast("Would close the inspector", "info"));
    return Row.new().align("stretch").spacing("md").h_full().child(framed(ladder).flex_1()).child(framed(inspector).w(300).flex_none());
  }

  jobs() {
    const query = this.findJob.value().trim().toLowerCase();
    const jobs = JOBS.filter((job) => job.title.toLowerCase().includes(query));
    const job = jobs.find((one) => one.id === this.job);
    const shell = ListDetailShell.new("jobs", "Jobs", this.findJob)
      .count(jobs.length)
      .action(IconButton.new("jobs-new", "plus", "New job").size("sm").on_click((_, cx) => this.open(cx, this.modal)))
      .list_width(260, 220, 360)
      .empty_list("No matching jobs", "Try another word.")
      .empty_detail("Choose a job");
    for (const one of jobs) {
      shell.row(
        Row.new()
          .spacing("sm")
          .inset("sm")
          .label(one.title)
          .selected(one.id === this.job)
          .on_click((_, cx) => this.set(cx, { job: one.id }))
          .child(Text.new(one.title).flex_1())
          .child(StatusPill.new(one.tone, one.state)),
      );
    }
    if (job) {
      shell.detail(
        Stack.new()
          .spacing("md")
          .inset("xl", "lg")
          .child(
            Row.new()
              .spacing("sm")
              .flex_wrap()
              .child(Text.new(job.title).size("xl").weight("semibold").wrap())
              .child(Button.new("job-edit").label("Edit").on_click((_, cx) => {
                this.resetJob(job);
                this.open(cx, this.modal);
              }))
              .child(Button.new("job-run").label("Run now").icon("play").variant("primary").on_click(() => toast("Would run the job", "info"))),
          )
          .child(Card.new().spacing("none").child(KeyValueRow.new("Schedule", SCHEDULES[1][SCHEDULES[0].indexOf(job.schedule)])).child(KeyValueRow.new("Runs", job.runs)).child(KeyValueRow.new("Cost this month", job.cost)).child(KeyValueRow.new("File", `jobs/${job.id}.md`).mono())),
      );
    }
    return framed(shell);
  }

  preferences() {
    const [, title] = SETTINGS_PAGES.find(([id]) => id === this.page);
    return framed(
      SettingsShell.new("settings", SETTINGS_PAGES, this.page, this.findSetting)
        .scope("On this Mac, for every project.")
        .on_select((page, cx) => this.set(cx, { page }))
        .child(
          SettingsGroup.new(title)
            .description("Settings that belong together share a card.")
            .child(SettingRow.new("settings-theme", "Theme", Select.new(this.settingsTheme).label("Theme").w(160)).description("Colours, corners and the terminal's palette."))
            .child(SettingRow.new("settings-notify", "Notify when an agent needs you", Switch.new("settings-switch").checked(this.notify).on_change((notify, cx) => this.set(cx, { notify })))),
        ),
    );
  }

  // ---- overlays ----

  open(cx, overlay) {
    overlay.open();
    cx.notify();
  }

  overlays() {
    const nameless = this.jobName.value().trim() === "";
    return [
      FormModal.new(this.modal, this.editing ? "Edit job" : "Create job")
        .description("Change a field, then press Escape: it asks before it drops a draft.")
        .submit_label(this.editing ? "Save changes" : "Create job")
        .submit_disabled(nameless)
        .on_submit((cx) => {
          const message = this.editing ? "Changes saved (preview only)" : "Job created (preview only)";
          this.modal.commit();
          toast(message, "success");
          cx.notify();
        })
        .on_close((_, cx) => {
          this.resetJob(null);
          cx.notify();
        })
        .child(field("Name", Input.new(this.jobName).label("Name").size("lg").invalid(nameless), "What the job is called in the sidebar.", nameless ? "A job needs a name." : ""))
        .child(field("Schedule", Select.new(this.jobSchedule).label("Schedule").size("lg").on_change((_, cx) => this.jobChanged(cx)), "In this Mac's time zone."))
        .child(field("Prompt", TextArea.new(this.jobPrompt).label("Prompt").height(96), "What the agent is told at the start of every run.")),
      FormModal.new(this.working, "Update the agent")
        .description("While it is held, Escape, ×, Cancel and a click outside do nothing.")
        .held(this.works)
        .submit_label("Done")
        .submit_disabled(this.works)
        .on_submit(() => this.working.commit())
        .child(Text.new(this.works ? "The update is running. This stays open until it ends." : "The update ended. Every way out is there again.").wrap())
        .child(Button.new("held-end").label("End the update").disabled(!this.works).on_click((_, cx) => this.set(cx, { works: false }))),
      FormSheet.new(this.sheet, "Session defaults")
        .description("What a new session starts with.")
        .submit_label("Save defaults")
        .on_submit((cx) => {
          this.sheet.commit();
          toast("Defaults saved (preview only)", "success");
          cx.notify();
        })
        .on_close((_, cx) => {
          this.sheetTitle.set_value(DEFAULTS.title);
          this.sheetHarness.set_value(DEFAULTS.harness);
          this.set(cx, { sheetRestore: DEFAULTS.restore });
        })
        .child(field("Title", Input.new(this.sheetTitle).label("Title").size("lg"), "Until the agent names it."))
        .child(field("Harness", Select.new(this.sheetHarness).label("Harness").size("lg").on_change((_, cx) => this.defaultsChanged(cx)), "Which agent runs in the first tab."))
        .child(
          SettingsGroup.new("When Deckhand opens").child(
            SettingRow.new(
              "sheet-restore",
              "Restore sessions",
              Switch.new("sheet-restore-switch")
                .checked(this.sheetRestore)
                .on_change((on, cx) => {
                  this.sheetRestore = on;
                  this.defaultsChanged(cx);
                }),
            ).description("Opens the tabs you had."),
          ),
        ),
      ConfirmModal.new(this.confirm, "Delete “Nightly audit”?", "The job’s note moves to the Trash. Its past runs stay in the data folder.")
        .confirm_label("Delete job")
        .cancel_label("Keep job")
        .danger()
        .on_confirm(() => toast("Job deleted (preview only)", "danger")),
      HeldList.new("Harnesses")
        .open(this.held)
        .option(HARNESSES[1][0], Text.new(HARNESSES[1][0]), false)
        .option(HARNESSES[1][1], Text.new(HARNESSES[1][1]), true),
      ContextMenu.new(this.fileMenu).on_run((id) => toast(`Would run “${id}”`, "info")),
      CommandPalette.new(this.palette).on_run((id) => toast(`Would run “${COMMANDS.find((one) => one.id === id).label}”`, "info")),
    ];
  }

  // ---- the page ----

  header() {
    return Row.new()
      .flex_none()
      .spacing("md")
      .inset("lg", "md")
      .child(Icon.new("deckhand").size("lg").ink("accent"))
      .child(
        Stack.new()
          .flex_1()
          .min_w_0()
          .child(Text.new(this.compact ? "Kit Gallery" : "Deckhand Kit Gallery").size("xl").weight("semibold"))
          .when(!this.compact, (el) => el.child(Text.new("Every component a panel can use, in the theme that is on.").size("sm").ink("muted"))),
      )
      .child(StatusPill.new("accent", titled(this.theme.value, "Deckhand")))
      .child(StatusPill.new("neutral", titled(this.appearance.value, "System")))
      .child(SearchInput.new(this.search).size("lg").w(this.compact ? 248 : 280))
      .child(IconButton.new("gallery-close", "close", "Close the gallery").size("lg").on_click(() => setUi({ kit_gallery: false })));
  }

  section({ id, title, family, grow, specimens }) {
    const drawn = id === "shells" ? [this.shells(specimens)] : specimens.map(([name]) => this[name]());
    return Card.new().inset("lg", "md").min_w_0().flex_basis(0).flex_grow(grow).when(family !== "Data" && family !== "Shells", (card) => card.max_w(696)).child(Section.new(title).count(specimens.length).spacing("md").children(drawn));
  }

  sections(shown) {
    if (this.compact) return shown.map((section) => Row.new().child(this.section(section)));
    const row = (...ids) => shown.filter((section) => ids.includes(section.id));
    return [row("foundations", "controls", "inputs"), row("data", "shells")]
      .filter((sections) => sections.length > 0)
      .map((sections) => Row.new().align("stretch").spacing("lg").children(sections.map((section) => this.section(section))));
  }

  render() {
    const query = this.search.value();
    const shown = visibleSections(query, this.family);
    const everything = this.family === FAMILIES[0];
    const count = shown.reduce((sum, section) => sum + section.specimens.length, 0);
    const page = WorkspacePage.new("kit-gallery", everything ? ["All components"] : this.shortCrumbs ? [this.family] : ["All components", this.family])
      .on_crumb((_, cx) => this.set(cx, { family: FAMILIES[0] }))
      .status(Badge.new(count === 1 ? "1 specimen" : `${count} specimens`));
    const families = SegmentedControl.new("families", FAMILIES).index(chosenIndex(FAMILIES, this.family)).on_select((index, cx) => this.set(cx, { family: FAMILIES[index] }));
    const actions = [
      Button.new("open-modal").label("Form modal").icon("file-text").variant("ghost").on_click((_, cx) => this.open(cx, this.modal)),
      Button.new("open-sheet").label("Form sheet").icon("panel-right").variant("ghost").on_click((_, cx) => this.open(cx, this.sheet)),
      Button.new("open-confirm").label("Confirm").icon("triangle-alert").variant("ghost").on_click((_, cx) => this.open(cx, this.confirm)),
      Button.new("open-palette").label("Command palette").icon("square-terminal").variant("primary").on_click(() => this.palette.open()),
    ];
    if (this.compact) {
      page.action(families).child(Row.new().flex_none().spacing("xs").inset("lg", "xs").flex_wrap().children(actions));
    } else {
      page.modes(families);
      for (const action of actions) page.action(action);
    }
    const body =
      shown.length > 0
        ? ScrollArea.new("gallery").child(Stack.new().spacing("lg").inset("lg").children(this.sections(shown)))
        : EmptyState.new(`Nothing matches “${query.trim()}”`)
            .icon("search")
            .description("Search by a component's name, or by what it is for.")
            .action(Button.new("clear-search").label("Clear search").on_click((_, cx) => {
              this.search.set_value("");
              this.set(cx, { family: FAMILIES[0] });
            }));
    return div().size_full()
      .id("kit-gallery-area")
      .on_size_change(({ width }, cx) => {
        const compact = width < 1100;
        const shortCrumbs = width < 1200;
        if (this.compact !== compact || this.shortCrumbs !== shortCrumbs) this.set(cx, { compact, shortCrumbs });
      })
      .child(Panel.new()
        .child(this.header())
        .child(Divider.new())
        .child(page.flex_1().min_h_0().child(body))
        .children(this.overlays()));
  }
}
