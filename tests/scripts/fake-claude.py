#!/usr/bin/env python3
"""A fake `claude` for Deckhand's Claude-tab scenes (never the real one; no network, no ~/.claude).

Deckhand starts it in a Claude tab's PTY as `fake-claude.py --plugin-dir DIR [--resume ID] [args…]`.
It behaves like Claude Code where Deckhand can see it: it runs the plugin's hooks (DIR/hooks/
hooks.json) with realistic JSON on stdin, and the plugin's `deckhand` command, and shows a prompt.

- Prints `FAKE CLAUDE ARGS: …`, `--resume <id>` when resumed (its own line, for `waitfor`) and `session <id>` (the --resume id, else a new uuid4); exits 3
  without --plugin-dir.
- SessionStart hooks (source "resume" with --resume, else "startup").
- FAKE_CLAUDE_SCRIPT: a file of CLI calls, one per line (shell words), run as DIR/bin/deckhand
  before the prompt; each logged to FAKE_CLAUDE_LOG as {"cli": args, "exit": n, "out": stdout}.
- The prompt loop (line mode; bracketed paste markers are stripped): each submitted line runs the
  UserPromptSubmit hooks (prompt = the line), prints `PROMPT: <line>` and `CONTEXT: <n> chars`
  (and its first line), logs {"prompt", "context"}, prints "working…", sleeps FAKE_CLAUDE_TURN_MS
  (default 300), runs the Stop hooks and prints "done". `!cli ARGS` also runs the CLI; `!perm`
  runs Notification hooks (permission_prompt) and waits for one line before Stop; `!quit` exits.
- In `!cli` arguments `{browser}` and `{app}` become the first browser and app tab of the session
  (`{lastapp}`: the last app tab)
  (from `deckhand tabs` and `deckhand state`).
- Hook groups with a "matcher" (PreToolUse, PostToolUse) run only for a tool name it lists
  (`A|B`, exact names, as Claude Code reads a plain matcher). Hooks marked "async" run in order,
  like the rest (the fake waits for them), and their stdout is logged (it must stay empty).
- A bracketed paste is one message, whatever its lines (as Claude Code's prompt takes it).
- `!todo`: PostToolUse on TodoWrite with a list of three (done, in progress, pending).
  `!tasks`: TaskCreated (two), PostToolUse on TaskUpdate (in progress), TaskCompleted.
  `!agent`: PreToolUse on the Agent tool (Explore, its description) and SubagentStart (agent-1).
  `!agent-done`: SubagentStop for agent-1 (with a last message that must never reach Deckhand).
  `!exit N`: claude exits with code N (Deckhand's dead tab bar).
  `!model NAME`: PostModelSwitch to NAME. `!ask`: the turn's Stop has a last message ending
  with a question. `!fail`: the turn ends with StopFailure (rate_limit) instead of Stop.
  `!ask-wake` / `!fail-wake`: as `!ask` / `!fail`, then FAKE_CLAUDE_WAKE_MS (default 1500) later a
  turn with no UserPromptSubmit (a background wake, /loop) whose Stop ends with a statement.
  `!idle-prompt`: after the turn, Notification idle_prompt (as Claude Code sends a while later).
- SessionStart has `model` (FAKE_CLAUDE_MODEL, default claude-opus-5; "-" = none). Its hooks'
  stdout is logged as {"session_start_out": …} (Deckhand's sessionTitle).
- FAKE_CLAUDE_PROJECTS: a FAKE Claude config dir's projects/ folder (never the real one): the
  transcript path is <it>/-fake/<session>.jsonl and the file is created there (empty).
  FAKE_CLAUDE_KEEP_TRANSCRIPT=1: each prompt goes into it as Claude Code writes one (a `user`
  line, then the answer's `assistant` line), and a resumed session (--resume) draws its prompts
  (`> text`) and answers first, as the classic renderer does.
- The renderer, as Claude Code picks it: the `tui` of the config dir's settings.json, under a
  `--settings` JSON's, under CLAUDE_CODE_NO_FLICKER=1 (fullscreen) and
  CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1 (classic); unset: classic. "fullscreen": the prompt runs on
  the alternate screen and prints `FAKE CLAUDE FULL SCREEN`. Logged as {"tui": value}.
- `--settings JSON`: its hooks run too, after the plugin's (matcher "*" = every tool).
  FAKE_CLAUDE_IGNORE_SETTINGS=1: they do not (an older Claude Code that ignores them). `!bash CMD`: PreToolUse for the Bash tool with that command; `!tool NAME`:
  PreToolUse for that tool; each hook's exit and stdout are logged with the tool's input
  ({"hook", "tool", "input", "exit", "out", "err"}) and printed as `TOOL <name> -> exit N`.
- `!bg`: PostToolUse on a background Bash (`npm run dev`, its backgroundTaskId); from then on every
  Stop carries `background_tasks` (that shell and a monitor) and `session_crons` (a recurring
  check), as Claude Code's Stop does. `!bg-done`: nothing runs any more (the next Stops carry
  empty arrays). `!sub-work`: a subagent (Plan, agent-2) starts, calls tools (PreToolUse with its
  agent_id) and writes its own todos (TodoWrite with its agent_id); it stays running. `!sub-done`:
  it writes its transcript (`<transcript dir>/<session>/subagents/agent-agent-2.jsonl`: two
  replies with their usage, the second one thinking) and stops (SubagentStop with
  agent_transcript_path, as Claude Code names a subagent's transcript only then).
- FAKE_CLAUDE_NO_HOOKS=1, or the argument `--fake-no-hooks`: no hook ever runs (`disableAllHooks`,
  a managed hooks policy).
- `!orphan ARGS`: the CLI from a process that is NOT below the tab's (double fork: re-parented to
  launchd) with the same environment and token; logged as {"orphan": args, "exit", "out"}.
- FAKE_CLAUDE_ANSWER_LINES: this many lines of answer after "working…" (scrollback for a scene).
- FAKE_CLAUDE_OSC_LAG_MS: also report OSC 7501 working at a turn's start, and idle this long
  after its Stop hook (then print `OSC IDLE`): the two signals disagree for a while.
- FAKE_CLAUDE_SESSION: the session id of a new conversation (else a new uuid4).
- FAKE_CLAUDE_TOKEN_FILE: the tab's token is appended to it (the scene checks no log holds it).
- The status line: with a `--settings` JSON that has statusLine (type command), `!status` runs its
  command as Claude Code does (`/bin/sh -c`, the status line JSON on stdin: the session, its
  transcript path, cwd, model, workspace and, when the config dir (CLAUDE_CONFIG_DIR, else
  ~/.claude) has fake-rate-limits.json, its object as `rate_limits`), prints `STATUS: <repr of its
  stdout>` and logs {"statusline": stdout, "exit": n, "padding", "refresh"}; with
  disableAllHooks in that JSON or --fake-no-hooks none runs. FAKE_CLAUDE_STATUS_START=1: it also
  runs once after SessionStart.
- Print mode (`--print --input-format stream-json --output-format stream-json`): the Agent SDK's
  control protocol on stdio, as Deckhand's background usage read speaks it. It answers
  `initialize` (account: the config dir's fake-usage.json "account") and `get_usage` (its
  "usage": the response, or "error": an error answer; "hang": never answers), logs each request
  ({"probe": subtype, "config_dir", "args"}), refuses any other request, logs {"probe_prompt": …}
  for a user message (never allowed), and exits when stdin ends. It checks that nobody holds the
  config dir's .credentials.json or .claude.json open when they are FIFOs (a reader would block
  there): {"probe_credentials_open": [names]}.
"""

import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
import time
import uuid

ESC = chr(27)
PASTE_START = ESC + "[200~"
PASTE_END = ESC + "[201~"


def osc7501(state):
    """Claude's own program status (OSC 7501), as Claude Code reports it."""
    sys.stdout.write(ESC + "]7501;state=" + state + ":app=claude-code" + chr(7))
    sys.stdout.flush()


def out(*lines):
    for line in lines:
        sys.stdout.write(line + "\n")
    sys.stdout.flush()


def parse_args(argv):
    plugin_dir, resume, rest = None, None, []
    global SETTINGS, NO_HOOKS
    SETTINGS = None
    NO_HOOKS = "--fake-no-hooks" in argv
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--plugin-dir" and i + 1 < len(argv):
            plugin_dir = argv[i + 1]
            i += 2
            continue
        if a == "--settings" and i + 1 < len(argv):
            SETTINGS = json.loads(argv[i + 1])
            rest.append(a)
            i += 1
            continue
        if a in ("--resume", "-r") and i + 1 < len(argv):
            resume = argv[i + 1]
            i += 2
            continue
        rest.append(a)
        i += 1
    return plugin_dir, resume, rest


class Fake:
    def __init__(self, plugin_dir, session_id, source):
        self.dir = os.path.abspath(plugin_dir)
        self.session_id = session_id
        self.source = source
        self.codes = []  # the last PreToolUse hooks' exit codes
        self.cwd = os.getcwd()
        # a transcript path as Claude Code would give it: never read; created only in a fake
        # config dir the scene names (FAKE_CLAUDE_PROJECTS)
        self.transcript = os.path.join(tempfile.gettempdir(), "fake-claude-none", session_id + ".jsonl")
        projects = os.environ.get("FAKE_CLAUDE_PROJECTS", "")
        if projects:
            os.makedirs(os.path.join(projects, "-fake"), exist_ok=True)
            self.transcript = os.path.join(projects, "-fake", session_id + ".jsonl")
            open(self.transcript, "a").close()
        self.log_path = os.environ.get("FAKE_CLAUDE_LOG", "")
        with open(os.path.join(self.dir, "hooks", "hooks.json")) as f:
            self.hooks = json.load(f).get("hooks", {})
        # the --settings hooks join the plugin's (Claude Code merges hooks from every source)
        # FAKE_CLAUDE_IGNORE_SETTINGS=1: a Claude Code that ignores them
        settings = {} if os.environ.get("FAKE_CLAUDE_IGNORE_SETTINGS") == "1" else (SETTINGS or {})
        for event, groups in (settings.get("hooks") or {}).items():
            self.hooks.setdefault(event, []).extend(groups)
        if os.environ.get("FAKE_CLAUDE_NO_HOOKS") == "1" or NO_HOOKS:  # disableAllHooks: nothing runs
            self.hooks = {}
        self.bg = None  # background work Stop reports (None: a Claude Code without the arrays)

    def log(self, obj):
        if not self.log_path:
            return
        with open(self.log_path, "a") as f:
            f.write(json.dumps(obj) + "\n")

    def env(self):
        e = dict(os.environ)
        e["CLAUDE_PLUGIN_ROOT"] = self.dir
        e["CLAUDE_PROJECT_DIR"] = self.cwd
        return e

    def run_hooks(self, event, extra, tool=None):
        """Runs the event's hook commands (those whose matcher lists `tool`); returns their stdout, joined."""
        data = {
            "session_id": self.session_id,
            "transcript_path": self.transcript,
            "cwd": self.cwd,
            "permission_mode": "default",
            "hook_event_name": event,
        }
        data.update(extra)
        outs = []
        for group in self.hooks.get(event, []):
            matcher = group.get("matcher", "")
            if matcher and matcher != "*" and (tool is None or tool not in matcher.split("|")):
                continue
            for h in group.get("hooks", []):
                if h.get("type") != "command":
                    continue
                cmd = h["command"].replace("${CLAUDE_PLUGIN_ROOT}", self.dir)
                try:
                    p = subprocess.run(["/bin/sh", "-c", cmd], input=json.dumps(data), capture_output=True, text=True, env=self.env(), timeout=h.get("timeout", 60))
                except subprocess.TimeoutExpired:
                    out(f"[hook {event} timed out]")
                    continue
                entry = {"hook": event, "tool": tool, "async": bool(h.get("async")), "exit": p.returncode, "out": p.stdout, "err": p.stderr}
                if event == "PreToolUse":
                    entry["input"] = extra.get("tool_input")
                    self.codes.append(p.returncode)
                self.log(entry)
                outs.append(p.stdout)
        return "".join(outs)

    def run_cli(self, args):
        e = self.env()
        e["PATH"] = os.path.join(self.dir, "bin") + os.pathsep + e.get("PATH", "")
        p = subprocess.run([os.path.join(self.dir, "bin", "deckhand")] + args, capture_output=True, text=True, env=e, timeout=180)
        self.log({"cli": args, "exit": p.returncode, "out": p.stdout})
        first = p.stdout.strip().splitlines()[0] if p.stdout.strip() else ""
        out(f"CLI {' '.join(args)} -> exit {p.returncode}: {first[:160]}")
        return p

    def resolve(self, args):
        """{browser} and {app}: the session's first browser and app tab ids; {lastapp}: its last app tab."""
        if not any("{browser}" in a or "{app}" in a or "{lastapp}" in a for a in args):
            return args
        e = self.env()
        def cli(words):
            # bin/pi-desk: the old name, an alias of bin/deckhand (pi-kit and older sessions use it)
            p = subprocess.run([os.path.join(self.dir, "bin", "deckhand")] + words, capture_output=True, text=True, env=e, timeout=60)
            try:
                return json.loads(p.stdout)
            except ValueError:
                return {}
        browser, app, last = "0", "0", "0"
        tabs = cli(["tabs"]).get("tabs") or []
        if tabs:
            browser = str(tabs[0].get("tab", 0))
        content = cli(["state"]).get("content", "")
        m = re.search(r"```+deckhand state\n(.*)\n```", content, re.S)
        try:
            snap = json.loads(m.group(1)) if m else {}
        except ValueError:
            snap = {}
        for sess in snap.get("open_sessions", []):
            for tab in sess.get("tabs", []):
                if tab.get("kind") == "app":
                    if app == "0":
                        app = str(tab.get("id", 0))
                    last = str(tab.get("id", 0))
        return [a.replace("{browser}", browser).replace("{app}", app).replace("{lastapp}", last) for a in args]

    def orphan(self, args):
        """The CLI from a process outside the tab's tree: same env, same token."""
        r, w = os.pipe()
        pid = os.fork()
        if pid == 0:
            os.close(r)
            if os.fork() != 0:
                os._exit(0)
            # the grandchild: its parent exits, it is re-parented (launchd)
            for _ in range(100):
                if os.getppid() == 1:
                    break
                time.sleep(0.02)
            p = subprocess.run([os.path.join(self.dir, "bin", "deckhand")] + args, capture_output=True, text=True, env=self.env(), timeout=60)
            os.write(w, json.dumps({"orphan": args, "ppid": os.getppid(), "exit": p.returncode, "out": p.stdout}).encode())
            os._exit(0)
        os.close(w)
        os.waitpid(pid, 0)
        data = b""
        while True:
            chunk = os.read(r, 65536)
            if not chunk:
                break
            data += chunk
        os.close(r)
        try:
            obj = json.loads(data)
        except ValueError:
            obj = {"orphan": args, "exit": -1, "out": data.decode(errors="replace")}
        self.log(obj)
        out(f"ORPHAN {' '.join(args)} -> exit {obj.get('exit')}: {obj.get('out', '').strip()[:160]}")

    def stop_extra(self):
        """Stop's background_tasks and session_crons, once `!bg` ran."""
        if self.bg is None:
            return {}
        return {"background_tasks": list(self.bg["tasks"]), "session_crons": list(self.bg["crons"])}

    def tool(self, name, tool_input, response, agent=None):
        """A tool call as Claude Code hooks it: PreToolUse, then PostToolUse with its response."""
        base = {"tool_name": name, "tool_input": tool_input, "tool_use_id": "toolu_fake_" + name}
        if agent:  # inside a subagent: its id and type
            base.update(agent)
        self.run_hooks("PreToolUse", base, tool=name)
        self.run_hooks("PostToolUse", dict(base, tool_response=response, duration_ms=3), tool=name)

    def keep(self, line):
        """The prompt and its answer in the transcript, as Claude Code writes them."""
        if os.environ.get("FAKE_CLAUDE_KEEP_TRANSCRIPT") != "1" or not os.environ.get("FAKE_CLAUDE_PROJECTS"):
            return
        import datetime
        now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"
        with open(self.transcript, "a") as f:
            f.write(json.dumps({"type": "user", "isSidechain": False, "sessionId": self.session_id, "message": {"role": "user", "content": line}, "timestamp": now}) + "\n")
            f.write(json.dumps({"type": "assistant", "isSidechain": False, "sessionId": self.session_id, "message": {"role": "assistant", "content": [{"type": "text", "text": "Done."}]}, "timestamp": now}) + "\n")

    def replay(self):
        """A resumed session's conversation, drawn first (the classic renderer: `> ` and the prompt)."""
        if os.environ.get("FAKE_CLAUDE_KEEP_TRANSCRIPT") != "1" or not os.path.exists(self.transcript):
            return
        for raw in open(self.transcript):
            try:
                e = json.loads(raw)
            except ValueError:
                continue
            m = e.get("message") or {}
            if e.get("type") == "user" and isinstance(m.get("content"), str):
                lines = m["content"].split("\n")
                out("> " + lines[0], *["  " + x for x in lines[1:]])
            elif e.get("type") == "assistant":
                out("  Done.")

    def turn(self, line):
        self.keep(line)
        ctx = ""
        raw = self.run_hooks("UserPromptSubmit", {"prompt": line}).strip()
        if raw:
            try:
                ctx = json.loads(raw).get("hookSpecificOutput", {}).get("additionalContext", "")
            except ValueError:
                ctx = raw  # plain stdout is context too
        out(f"PROMPT: {line}", f"CONTEXT: {len(ctx)} chars")
        if ctx:
            out("CONTEXT> " + ctx.splitlines()[0][:160])
        self.log({"prompt": line, "context": ctx})
        if line.startswith("!cli "):
            self.run_cli(self.resolve(shlex.split(line[5:])))
        if line.startswith("!orphan "):
            self.orphan(shlex.split(line[8:]))
        if line == "!todo":
            todos = [
                {"content": "Read the config", "status": "completed", "activeForm": "Reading the config"},
                {"content": "Fix the header", "status": "in_progress", "activeForm": "Fixing the header"},
                {"content": "Run the tests", "status": "pending", "activeForm": "Running the tests"},
            ]
            self.tool("TodoWrite", {"todos": todos}, {"oldTodos": [], "newTodos": todos})
        if line == "!tasks":
            self.run_hooks("TaskCreated", {"task_id": "1", "task_subject": "Draft the plan", "task_description": "the details"})
            self.run_hooks("TaskCreated", {"task_id": "2", "task_subject": "Review the plan"})
            self.tool("TaskUpdate", {"taskId": "1", "status": "in_progress", "activeForm": "Drafting the plan"}, {"success": True})
            self.run_hooks("TaskCompleted", {"task_id": "1", "task_subject": "Draft the plan"})
        if line == "!agent":
            self.run_hooks("PreToolUse", {"tool_name": "Agent", "tool_input": {"subagent_type": "Explore", "description": "Find the config files", "prompt": "FAKE SECRET PROMPT"}, "tool_use_id": "toolu_fake_agent"}, tool="Agent")
            self.run_hooks("SubagentStart", {"agent_id": "agent-1", "agent_type": "Explore"})
        if line == "!bg":
            self.tool("Bash", {"command": "npm run dev", "description": "Start the dev server", "run_in_background": True}, {"stdout": "", "stderr": "", "interrupted": False, "backgroundTaskId": "bash_1"})
            self.bg = {
                "tasks": [
                    {"id": "bash_1", "type": "shell", "status": "running", "description": "Start the dev server", "command": "npm run dev"},
                    {"id": "mon_1", "type": "monitor", "status": "running", "description": "watch CI", "server": "ci", "tool": "watch"},
                ],
                "crons": [{"id": "cron_1", "schedule": "*/5 * * * *", "recurring": True, "prompt": "check the build"}],
            }
        if line == "!bg-done":
            self.bg = {"tasks": [], "crons": []}
        if line == "!sub-work":
            agent = {"agent_id": "agent-2", "agent_type": "Plan"}
            self.run_hooks("PreToolUse", {"tool_name": "Agent", "tool_input": {"subagent_type": "Plan", "description": "Plan the migration", "prompt": "FAKE SECRET PROMPT"}, "tool_use_id": "toolu_fake_agent2"}, tool="Agent")
            self.run_hooks("SubagentStart", agent)
            self.tool("Grep", {"pattern": "FAKE SECRET"}, {"numFiles": 2}, agent=agent)
            todos = [
                {"content": "Read the schema", "status": "completed", "activeForm": "Reading the schema"},
                {"content": "Draft the steps", "status": "in_progress", "activeForm": "Drafting the steps"},
                {"content": "List the risks", "status": "pending", "activeForm": "Listing the risks"},
            ]
            self.tool("TodoWrite", {"todos": todos}, {"oldTodos": [], "newTodos": todos}, agent=agent)
            self.tool("Read", {"file_path": "/x/schema.sql"}, {"type": "text"}, agent=agent)
        if line == "!sub-done":
            sub = os.path.join(os.path.dirname(self.transcript), os.path.splitext(os.path.basename(self.transcript))[0], "subagents")
            os.makedirs(sub, exist_ok=True)
            path = os.path.join(sub, "agent-agent-2.jsonl")
            def reply(mid, usage, thinking=False):
                content = ([{"type": "thinking", "thinking": "FAKE SECRET THOUGHT"}] if thinking else []) + [{"type": "text", "text": "FAKE SECRET RESULT"}]
                return json.dumps({"type": "assistant", "isSidechain": True, "agentId": "agent-2", "message": {"id": mid, "role": "assistant", "model": "claude-sonnet-4-5", "content": content, "usage": usage}})
            with open(path, "w") as f:
                f.write(json.dumps({"type": "user", "isSidechain": True, "agentId": "agent-2", "message": {"role": "user", "content": "FAKE SECRET PROMPT"}}) + "\n")
                f.write(reply("msg_1", {"input_tokens": 900, "cache_creation_input_tokens": 12000, "cache_read_input_tokens": 0, "output_tokens": 400}) + "\n")
                f.write(reply("msg_2", {"input_tokens": 300, "cache_creation_input_tokens": 1500, "cache_read_input_tokens": 12000, "output_tokens": 800}, thinking=True) + "\n")
            self.run_hooks("SubagentStop", dict({"agent_id": "agent-2", "agent_type": "Plan", "agent_transcript_path": path, "last_assistant_message": "FAKE SECRET RESULT", "stop_hook_active": False}, **self.stop_extra()))
        if line == "!agent-done":
            self.run_hooks("SubagentStop", dict({"agent_id": "agent-1", "agent_type": "Explore", "agent_transcript_path": self.transcript, "last_assistant_message": "FAKE SECRET RESULT", "stop_hook_active": False}, **self.stop_extra()))
        if line.startswith("!model "):
            self.run_hooks("PostModelSwitch", {"from_model": "claude-opus-5", "to_model": line.split()[1]})
        if line.startswith("!bash ") or line.startswith("!tool "):
            name, ti = ("Bash", {"command": line[6:], "description": "fake"}) if line.startswith("!bash ") else (line[6:].strip(), {})
            self.codes = []
            self.run_hooks("PreToolUse", {"tool_name": name, "tool_input": ti, "tool_use_id": "toolu_fake_pre"}, tool=name)
            blocked = any(c == 2 for c in self.codes)
            out(f"TOOL {name} -> {'blocked' if blocked else 'runs'} (exits {self.codes})")
        if line.startswith("!exit "):
            out("bye")
            sys.stdout.flush()
            os._exit(int(line.split()[1]))
        if line == "!perm":
            self.run_hooks("Notification", {"message": "Claude needs your permission to use Bash", "title": "Permission needed", "notification_type": "permission_prompt"})
            out("PERMISSION? (y/n)")
            answer = sys.stdin.readline()
            out(f"ANSWER: {clean(answer)}")
        lag = int(os.environ.get("FAKE_CLAUDE_OSC_LAG_MS", "0"))
        if lag:
            osc7501("working")
        out("working…")
        for i in range(int(os.environ.get("FAKE_CLAUDE_ANSWER_LINES", "0"))):
            out(f"  answer line {i + 1} to: {line[:40]}")
        time.sleep(int(os.environ.get("FAKE_CLAUDE_TURN_MS", "300")) / 1000)
        if line in ("!fail", "!fail-wake"):
            self.run_hooks("StopFailure", {"error": "rate_limit", "error_details": "429 Too Many Requests", "last_assistant_message": "API Error: Rate limit reached"})
            out("API Error: Rate limit reached")
        else:
            last = "Which file should I change?" if line in ("!ask", "!ask-wake", "!idle-prompt") else "done"
            self.run_hooks("Stop", dict({"stop_hook_active": False, "last_assistant_message": last}, **self.stop_extra()))
            out("done")
        if lag:  # Claude's own status says idle a while after its Stop hook
            time.sleep(lag / 1000)
            osc7501("idle")
            out("OSC IDLE")
        if line == "!idle-prompt":
            time.sleep(int(os.environ.get("FAKE_CLAUDE_WAKE_MS", "1500")) / 1000)
            self.run_hooks("Notification", {"message": "Claude is waiting for your input", "notification_type": "idle_prompt"})
            out("idle prompt")
        if line in ("!ask-wake", "!fail-wake"):
            # a background wake: Claude works again with no UserPromptSubmit, then stops
            time.sleep(int(os.environ.get("FAKE_CLAUDE_WAKE_MS", "1500")) / 1000)
            out("woke: working…")
            self.run_hooks("Stop", {"stop_hook_active": False, "last_assistant_message": "All done, the tests pass."})
            out("done")


def read_message():
    """One message from the prompt: a line, or a whole bracketed paste (its lines kept)."""
    line = sys.stdin.readline()
    if not line:
        return None
    if PASTE_START in line and PASTE_END not in line:
        parts = [line]
        while True:
            more = sys.stdin.readline()
            if not more:
                break
            parts.append(more)
            if PASTE_END in more:
                break
        line = "".join(parts)
    return clean(line)


def clean(line):
    return line.replace(PASTE_START, "").replace(PASTE_END, "").rstrip("\r\n")


def config_dir():
    return os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")


def read_json(path, default=None):
    try:
        with open(path) as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def log_to(obj):
    path = os.environ.get("FAKE_CLAUDE_LOG", "")
    if path:
        with open(path, "a") as f:
            f.write(json.dumps(obj) + "\n")


def held_open(path):
    """Whether a FIFO at path has a reader now (an open for writing succeeds only then)."""
    try:
        import stat
        if not stat.S_ISFIFO(os.stat(path).st_mode):
            return False
        fd = os.open(path, os.O_WRONLY | os.O_NONBLOCK)
        os.close(fd)
        return True
    except OSError:
        return False


def probe(argv):
    """Print mode: the SDK's control protocol (initialize, get_usage), never a model call."""
    cfg = config_dir()
    fake = read_json(os.path.join(cfg, "fake-usage.json"), {}) or {}
    held = [n for n in (".credentials.json", ".claude.json") if held_open(os.path.join(cfg, n))]
    log_to({"probe_start": argv, "config_dir": cfg, "probe_credentials_open": held, "env": {k: os.environ.get(k, "") for k in ("ENABLE_CLAUDEAI_MCP_SERVERS", "CLAUDE_CODE_AUTO_CONNECT_IDE", "DISABLE_AUTOUPDATER")}})
    if fake.get("startup_ms"):
        time.sleep(fake["startup_ms"] / 1000)
    print("not json: a login profile's output", flush=True)
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        if msg.get("type") == "user":
            log_to({"probe_prompt": msg})
            continue
        if msg.get("type") != "control_request":
            continue
        req = msg.get("request") or {}
        sub = req.get("subtype")
        rid = msg.get("request_id")
        log_to({"probe": sub, "config_dir": cfg, "request": req})
        if sub == "initialize":
            resp = {"commands": [], "models": [], "account": fake.get("account", {"subscriptionType": "max", "email": "someone@example.com"})}
            reply = {"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": resp}}
        elif sub == "get_usage":
            if fake.get("hang"):
                continue
            if fake.get("error"):
                reply = {"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": fake["error"]}}
            else:
                reply = {"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": fake.get("usage", {"rate_limits_available": False, "rate_limits": None})}}
        else:
            reply = {"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": "fake claude: " + str(sub) + " is not answered"}}
        print(json.dumps({"type": "system", "subtype": "noise"}), flush=True)
        print(json.dumps(reply), flush=True)
    log_to({"probe_end": True, "config_dir": cfg})


def status_line(fake):
    """Runs the --settings status line as Claude Code does; prints and logs what it wrote."""
    sl = (SETTINGS or {}).get("statusLine") or {}
    if NO_HOOKS or (SETTINGS or {}).get("disableAllHooks") or sl.get("type") != "command" or not sl.get("command"):
        out("STATUS: (no status line)")
        return
    data = {
        "hook_event_name": "Status",
        "session_id": fake.session_id,
        "transcript_path": fake.transcript,
        "cwd": fake.cwd,
        "session_name": "FAKE SECRET SESSION NAME",
        "model": {"id": "claude-opus-5", "display_name": "Opus"},
        "workspace": {"current_dir": fake.cwd, "project_dir": fake.cwd, "added_dirs": []},
        "version": "2.1.332",
        "cost": {"total_cost_usd": 0.01},
    }
    rl = read_json(os.path.join(config_dir(), "fake-rate-limits.json"))
    if rl:
        data["rate_limits"] = rl
    e = fake.env()
    e["COLUMNS"] = "120"
    p = subprocess.run(["/bin/sh", "-c", sl["command"]], input=json.dumps(data).encode(), capture_output=True, env=e, timeout=30, cwd=fake.cwd)
    text = p.stdout.decode("utf-8", "replace")
    fake.log({"statusline": text, "exit": p.returncode, "padding": sl.get("padding"), "refresh": sl.get("refreshInterval"), "err": p.stderr.decode("utf-8", "replace")})
    out("STATUS: " + repr(text))


def main():
    if "--print" in sys.argv[1:] or "-p" in sys.argv[1:]:
        probe(sys.argv[1:])
        return
    plugin_dir, resume, rest = parse_args(sys.argv[1:])
    out("FAKE CLAUDE ARGS: " + " ".join(sys.argv[1:]))
    if resume:  # on a line of its own: at a long worktree path the one above wraps through the id
        out(f"--resume {resume}")
    if not plugin_dir or not os.path.isfile(os.path.join(plugin_dir, "hooks", "hooks.json")):
        out("fake claude: --plugin-dir DIR (with hooks/hooks.json) is required")
        sys.exit(3)
    session_id = resume or os.environ.get("FAKE_CLAUDE_SESSION") or str(uuid.uuid4())
    out(f"session {session_id}")
    fake = Fake(plugin_dir, session_id, "resume" if resume else "startup")
    fake.log({"start": sys.argv[1:], "session": session_id})
    tok_file = os.environ.get("FAKE_CLAUDE_TOKEN_FILE", "")
    if tok_file:  # the scene checks Deckhand's own logs never hold it
        with open(tok_file, "a") as f:
            f.write(os.environ.get("DECKHAND_CLAUDE_TOKEN", "") + "\n")
    start = {"source": fake.source}
    model = os.environ.get("FAKE_CLAUDE_MODEL", "claude-opus-5")
    if model != "-":
        start["model"] = model
    if resume:
        fake.replay()
    fake.log({"session_start_out": fake.run_hooks("SessionStart", start)})
    if os.environ.get("FAKE_CLAUDE_STATUS_START") == "1":
        status_line(fake)
    script = os.environ.get("FAKE_CLAUDE_SCRIPT", "")
    if script:
        with open(script) as f:
            for line in f:
                line = line.strip()
                if line and not line.startswith("#"):
                    fake.run_cli(shlex.split(line))
    tui = (read_json(os.path.join(config_dir(), "settings.json"), {}) or {}).get("tui")
    tui = (SETTINGS or {}).get("tui", tui)
    if os.environ.get("CLAUDE_CODE_NO_FLICKER") == "1":
        tui = "fullscreen"
    if os.environ.get("CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN") == "1":
        tui = "default"
    fake.log({"tui": tui})
    full = tui == "fullscreen"
    if full:
        sys.stdout.write(ESC + "[?1049h")
        out("FAKE CLAUDE FULL SCREEN")
    sys.stdout.write(ESC + "[?2004h")  # bracketed paste, as Claude Code turns on
    while True:
        sys.stdout.write("> ")
        sys.stdout.flush()
        line = read_message()
        if line is None:
            break
        if not line:
            continue
        if line == "!quit":
            break
        if line == "!status":
            status_line(fake)
            continue
        fake.turn(line)
    sys.stdout.write(ESC + "[?2004l")
    if full:
        sys.stdout.write(ESC + "[?1049l")
    out("bye")


if __name__ == "__main__":
    main()
