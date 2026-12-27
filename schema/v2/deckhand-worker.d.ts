// Made by deckhand-gen from crates/deckhand-protocol. Don't edit:
// cargo run -p deckhand-protocol --features export --bin deckhand-gen

type WorkerCommand =
  | "state.get"
  | "help"
  | "project.add"
  | "project.select"
  | "project.rename"
  | "project.rescan"
  | "worktree.list"
  | "worktree.session"
  | "session.open"
  | "session.focus"
  | "session.next_needing_you"
  | "session.close"
  | "session.hide"
  | "session.pin"
  | "session.mark_unread"
  | "conversation.info"
  | "conversation.rename"
  | "shell.open"
  | "tab.close"
  | "tab.focus"
  | "tab.keep"
  | "tab.move"
  | "pane.split"
  | "pane.close"
  | "pane.focus"
  | "pane.resize"
  | "pane.equalize"
  | "pane.zoom"
  | "terminal.send_text"
  | "view.focus"
  | "view.layout"
  | "view.panel"
  | "view.panel_collapse"
  | "view.fold"
  | "view.expand_row"
  | "view.sort"
  | "view.filter"
  | "view.left_tab"
  | "notice.list"
  | "notice.post"
  | "confirm.cancel"
  | "request.cancel"
  | "request.outcome"
  | "setting.set"
  | "agent.start"
  | "agent.resume"
  | "agent.interrupt"
  | "agent.restart"
  | "agent.reload"
  | "agent.send"
  | "wait"
  | "agent.capabilities"
  | "agent.rule.set"
  | "agent.rule.remove"
  | "comment.edit"
  | "comment.delete"
  | "comment.resolve"
  | "comment.clear"
  | "comment.send"
  | "comment.list"
  | "file.list"
  | "file.find"
  | "file.create"
  | "file.create_folder"
  | "file.move"
  | "file.copy"
  | "file.trash"
  | "file.open"
  | "file.show"
  | "file_tree.expand"
  | "file_tree.collapse_all"
  | "file_tree.reveal"
  | "file_tree.set_root"
  | "file_tree.filter"
  | "doc.save"
  | "doc.reload"
  | "doc.keep"
  | "doc.state"
  | "doc.goto"
  | "doc.wrap"
  | "doc.open_markdown"
  | "doc.view_source"
  | "doc.scroll"
  | "doc.follow_link"
  | "changes.open"
  | "changes.list"
  | "changes.diff_file"
  | "browser.open"
  | "browser.navigate"
  | "browser.back"
  | "browser.forward"
  | "browser.reload"
  | "browser.stop"
  | "browser.tabs"
  | "browser.read"
  | "browser.screenshot"
  | "browser.wait"
  | "browser.console"
  | "browser.network"
  | "browser.click"
  | "browser.hover"
  | "browser.type"
  | "browser.press"
  | "browser.scroll"
  | "browser.select"
  | "browser.upload"
  | "app.open"
  | "app.list"
  | "app.restart"
  | "app.input"
  | "app.events"
  | "app.call"
  | "app.screenshot"
  | "app.inspect"
  | "memory.search"
  | "memory.open"
  | "memory.rebuild"
  | "job.list"
  | "job.runs"
  | "job.report"
  | "job.run"
  | "job.stop"
  | "job.pause"
  | "job.create"
  | "job.mark_read"
  | "job.trash"
  | "job.open"
  | "plugin.action"
  | "plugin.register_action"
  | "plugin.prompt"
  | "plugin.exec"
  | "plugin.exec_status"
  | "plugin.exec_cancel"
  | "plugin.bar_set"
  | "plugin.bar_remove"
  | "plugin.style_set"
  | "plugin.style_clear"
  | "plugin.store";

type WorkerSetting =
  | "theme"
  | "appearance"
  | "text_size"
  | "terminal_text_size"
  | "reduce_motion"
  | "dim_panes";

import type { Commands, Event, ExecStatusReply, Happened, PluginExec, PluginPrompt, StoreReply } from "./protocol.gen.js";

type Args<K extends WorkerCommand> = Commands[K]["arguments"] & (
  K extends "setting.set" ? { setting: { name: WorkerSetting } } :
  K extends "agent.restart" ? { which: { kind: "changed" | "all" } } : unknown
);
type Answer<K extends WorkerCommand> = Promise<Commands[K]["reply"]>;
type Prompt = Pick<PluginPrompt, "timeout_ms" | "placeholder"> & { prompt: string };
type Options = Pick<PluginExec, "stdin" | "env"> & { cwd?: PluginExec["folder"]; timeout_s?: number };
type Finished = ExecStatusReply & { state: "done"; code: number | undefined };
type Execution = Promise<Finished> & {
  readonly started: Promise<ExecStatusReply["exec"]>;
};

/** Milliseconds since the Unix epoch. The host flattens the event; a missed batch is just {}. */
declare const milliseconds: unique symbol;
type At = Event["at"] & { readonly [milliseconds]: true };
type Name = Happened["event"] | "missed";
type Prefix<S extends string> = S extends `${infer First}${infer Rest}` ? "*" | `${First}${Prefix<Rest>}` : "*";
type Matches<M> = M extends `${infer Start}*` ? `${Start}${string}` : M;
type Flat<E> = E extends { event: "plugin.exec_done" } ? E & { status: Finished; at: At } : E & { at: At };
type Heard<M> = Flat<Extract<Happened, { event: Matches<M> }>> | ("missed" extends Matches<M> ? { event?: never } : never);
type Handler<M> = (event: Heard<M>) => void;

interface Deck {
  /** Subject to the approved capabilities. Refusals reject with an Error carrying a code. */
  call<K extends WorkerCommand>(command: { type: K } & Args<K>): Answer<K>;
  /** For the next page use deck.call({ type: "state.get", select, after }). */
  state(select?: Args<"state.get">["select"]): Answer<"state.get">;
  log(...values: unknown[]): void;
  toast(message: unknown): Answer<"notice.post">;
  readonly ui: {
    input(options: string | Prompt): Promise<string | null>;
    pick(options: Prompt & { items: readonly string[] }): Promise<string | null>;
    confirm(options: string | Prompt): Promise<true | null>;
  };
  on<M extends Name | Prefix<Name>>(event: M, handler: Handler<M>): void;
  action(name: string, handler: Handler<"plugin.action">): void;
  action(spec: { id: string; title: string; subtitle?: string; handler: Handler<"plugin.action"> }): void;
  exec(command: string, args: readonly string[], options?: Options): Execution;
  exec(shell: string, options?: Options): Execution;
  readonly store: {
    get(...keys: string[]): Promise<StoreReply["values"]>;
    /** null removes a key. */
    set(values: NonNullable<Args<"plugin.store">["set"]>): Promise<StoreReply["values"]>;
  };
  readonly bar: {
    set(bar: Args<"plugin.bar_set">["bar"]): Answer<"plugin.bar_set">;
    remove(bar: string, on: Args<"plugin.bar_remove">["on"]): Answer<"plugin.bar_remove">;
  };
  readonly style: {
    set(style: Args<"plugin.style_set">["style"]): Answer<"plugin.style_set">;
    clear(which: Args<"plugin.style_clear">["which"]): Answer<"plugin.style_clear">;
  };
}

declare global {
  const deck: Readonly<Deck>;
  const console: Record<"log" | "info" | "warn" | "error" | "debug", Deck["log"]>;
}
