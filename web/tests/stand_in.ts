// `deckhand-sim stand-in`: the core's real engine as a program, over lines of JSON. Which lines there are, and what they
// mean, stands in crates/deckhand-sim/src/stand_in/lines.rs. The tests of one file share one program. It ends with them,
// however they end: its input closes then.
//
// Run as a script (`npm test` does that first) it builds the program, and says what is missing if it can't.

import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { readFileSync } from "node:fs";
import type { Socket } from "node:net";
import { join } from "node:path";
import type { AskId, Caller, Command, CommandName, DeviceId, Refusal, RequestId, TabId } from "../src/net/protocol.ts";

export type Peer = { kind: "browser"; device: DeviceId; key: string | null } | { kind: "window" };
/** Views by their name, each whole. `null`: it isn't there any more. */
export type Shows = { [view: string]: unknown };
export type Then = { how: "done"; reply: object; large: { [place: string]: string } } | { how: "refused"; refusal: Refusal } | { how: "later"; did: boolean };
export interface Does {
  readonly views: Shows;
  readonly then: Then;
}
/** `path`: in /home/ada. A browser is told of it from there on. */
export interface File {
  readonly path: string;
  readonly text: string;
  readonly tab: TabId;
}
export type FromTest =
  | { do: "begin"; version: string | null; large_view: number | null }
  | { do: "open"; link: number; peer: Peer }
  | { do: "say"; link: number; text: string }
  | { do: "close"; link: number; by_them: boolean }
  | { do: "read"; link: number; on: boolean }
  | { do: "time"; now: number }
  | { do: "files"; files: readonly File[] }
  | { do: "show"; views: Shows }
  | { do: "ask_first"; command: CommandName; words: string | null }
  | ({ do: "does" } & Does)
  | { do: "finish"; request: RequestId; does: Does }
  | { do: "decide"; ask: AskId; yes: boolean }
  | { do: "send"; link: number; message: object }
  | { do: "end_link"; link: number; why: Refusal }
  | { do: "restart"; keeps_store: boolean; version: string | null };
export type Runs = { is: "runs"; request: RequestId; by: Caller; command: Command };
export type ToTest =
  | { is: "message"; link: number; text: string }
  | { is: "stream"; link: number; channel: number; bytes: string }
  | { is: "ended"; link: number }
  | Runs
  | { is: "wrong"; why: string }
  | { is: "done"; due?: number };
/** What leaves the core over a link. */
export type Said = Extract<ToTest, { is: "message" | "stream" | "ended" }>;

const root = join(import.meta.dirname, "../..");
const MISSING = "The tests of the web client talk to Deckhand's real core, which is written in Rust: install the Rust release that rust-toolchain.toml names (https://rustup.rs), or devbox.";

/** How cargo is called here, in the release that the repository pins. (Not with `devbox run`: two at once in one folder take
 *  each other's files away.) */
function cargo(): readonly string[] {
  const pinned = /^channel = "(.*)"$/m.exec(readFileSync(join(root, "rust-toolchain.toml"), "utf8"))![1];
  const said = (...[program, ...args]: [string, ...string[]]) => spawnSync(program, args, { cwd: root, encoding: "utf8" });
  if (/^rustc (\S+)/.exec(said("rustc", "--version").stdout ?? "")?.[1] === pinned) return ["cargo"];
  if (said("devbox", "version").status === 0) return ["bash", "-c", 'eval "$(devbox shellenv -q)" && exec cargo "$@"', "cargo"];
  throw new Error(MISSING);
}

export class Program {
  private static running: Program | null = null;
  /** Whose core it runs: that of the last `begin`. */
  private of: object | null = null;
  /** The line that is under way. */
  private last: Promise<unknown> = Promise.resolve();
  private readonly child: ChildProcess;
  /** What it said and nobody has read yet, and who waits for more. */
  private readonly lines: string[] = [];
  private half = "";
  private wakes = () => {};
  private hasEnded = false;
  /** What it said on stderr last. */
  private said = "";
  private constructor() {
    const [program, ...args] = [...cargo(), "run", "-q", "--locked", "-p", "deckhand-sim", "--", "stand-in"];
    this.child = spawn(program, args, { cwd: root, stdio: ["pipe", "pipe", "pipe"] });
    this.child.stderr!.on("data", (bytes) => (this.said = (this.said + bytes).slice(-4000)));
    this.child.stdin!.on("error", () => {}); // (it ended: whoever waits for its next line is told)
    this.child.stdout!.setEncoding("utf8").on("data", (text: string) => {
      const [first, ...rest] = text.split("\n");
      this.half += first;
      for (const line of rest) this.lines.push(this.half), (this.half = line);
      this.wakes();
    });
    this.child.on("error", (why) => (this.said += why.message));
    this.child.on("close", () => ((this.hasEnded = true), this.wakes()));
    // Nothing of it keeps the tests from ending. While one waits for a line, its time limit does.
    this.child.unref();
    for (const pipe of this.child.stdio) (pipe as Socket | null)?.unref?.(); // (bun's have none, and it doesn't wait for them)
  }
  /** The one of this file. */
  static get(): Program {
    return (Program.running ??= new Program());
  }

  /** Says a line, and hears all that comes of it. `runs`: what this command does. It returns when the next thing is due. One
   *  line goes after the other. `of`: whose core this is about. Once another test has begun one, that one is gone, and what is
   *  still said to it is said to nobody. */
  ask(of: object, line: FromTest, hear: (said: Said) => void, runs: (it: Runs) => Does): Promise<number | undefined> {
    const answer = this.last.then(() => {
      if (line.do === "begin") this.of = of;
      return this.of === of ? this.exchange(line, hear, runs) : undefined;
    });
    this.last = answer.catch(() => {});
    return answer;
  }
  private async exchange(line: FromTest, hear: (said: Said) => void, runs: (it: Runs) => Does): Promise<number | undefined> {
    this.say(line);
    let wrong: string | undefined;
    for (;;) {
      const said = await this.next(line);
      if (said.is === "wrong") wrong ??= said.why;
      else if (said.is === "runs") this.say({ do: "does", ...runs(said) });
      else if (said.is !== "done") hear(said);
      else if (wrong !== undefined) throw new Error(`${wrong} (${short(line)})`);
      else return said.due;
    }
  }
  private say(line: FromTest): void {
    this.child.stdin!.write(`${JSON.stringify(line)}\n`);
  }
  private async next(line: FromTest): Promise<ToTest> {
    if (!this.lines.length && !this.hasEnded) {
      await new Promise<void>((done) => {
        const limit = setTimeout(done, ANSWERS_WITHIN_MS);
        this.wakes = () => void ((this.lines.length || this.hasEnded) && (clearTimeout(limit), done()));
      });
    }
    const said = this.lines.shift();
    if (said !== undefined) return JSON.parse(said);
    // (the next test begins with another one)
    Program.running = null;
    this.child.kill();
    throw new Error(`the stand-in core ${this.hasEnded ? "ended" : "says nothing more"} at ${short(line)}\n${this.said}`);
  }
}
/** It may have to be built first, if nobody ran `npm test`. */
const ANSWERS_WITHIN_MS = 300_000;
const short = (line: FromTest) => JSON.stringify(line).slice(0, 2000);

if (import.meta.main) {
  try {
    // (One after the other: together they share what they are built with, and then the core that `Program` runs isn't the one that is there,
    // but is built once more while the first test waits for it.)
    for (const what of [["deckhand-sim"], ["deckhand-client", "--example", "deckhand-bridge"]]) {
      const [program, ...args] = [...cargo(), "build", "-q", "--locked", "-p", ...what];
      process.exitCode ||= spawnSync(program, args, { cwd: root, stdio: "inherit" }).status ?? 1;
    }
  } catch (why) {
    console.error((why as Error).message);
    process.exitCode = 1;
  }
}
