// A sibling of the desk, not a child: the desk's capture handler never sees
// an Inspect click as an outside click on a menu or dialog.
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../app/ctx.ts";
import { ROLES } from "./Renderer.tsx";
import { FLAG, type UiNode, type UiTree } from "./types.ts";

type Box = Pick<DOMRect, "left" | "top" | "bottom" | "width" | "height">;
type Tool = "Navigate" | "Annotate" | "Region";
interface Hit {
  node: UiNode;
  box: Box;
  name: string;
}

function rect(x: number, y: number, endX: number, endY: number): Box {
  return { left: Math.min(x, endX), top: Math.min(y, endY), bottom: Math.max(y, endY), width: Math.abs(endX - x), height: Math.abs(endY - y) };
}

// Use fractions of the available travel so docked edges follow window and keyboard resizes.
function position(x: number, space: number, snap: boolean) {
  if (space <= 0) return .5;
  if (snap && Math.min(x, space - x) < 32) return x < space / 2 ? 0 : 1;
  return Math.max(0, Math.min(1, x / space));
}

export function InspectUI({ tree, remembered, close }: { tree: UiTree; remembered: { current: number }; close: () => void }) {
  const { store, link, run, toast, phone } = useApp();
  const sessions = store.openSessions.filter((s) => s.agent !== "files");
  const [destination, setDestination] = useState(() => {
    if (remembered.current) return sessions.some((s) => s.id === remembered.current) ? remembered.current : 0;
    const recent = [...sessions].sort((a, b) => (b.shown_at ?? 0) - (a.shown_at ?? 0));
    return sessions.find((s) => s.id === store.currentSession)?.id ??
      recent.find((s) => link.uiProject && s.project_id === link.uiProject)?.id ?? recent[0]?.id ?? 0;
  });
  const selected = sessions.find((s) => s.id === destination);
  const remote = selected?.machine ? store.machines.find((m) => m.no === selected.machine)?.name || "other machine" : "";
  const comments = selected?.comments ?? [];
  const count = comments.filter((c) => !c.resolved).length;
  const [review, setReview] = useState(false);
  const [hover, setHover] = useState<Hit>();
  const [draft, setDraft] = useState<{ command: object; title: string; box?: Box }>();
  const [tool, setTool] = useState<Tool>("Navigate");
  const [mini, setMini] = useState(false);
  const [option, setOption] = useState(false);
  const [region, setRegion] = useState<Box>();
  const [pos, setPos] = useState({ x: .5, y: 1 });
  const drag = useRef<{ id: number; x: number; y: number }>();
  const start = useRef<{ id: number; x: number; y: number }>();
  const [busy, setBusy] = useState(false);
  const locked = !!draft || review || busy;
  const temporary = !mini && tool === "Navigate" && option;
  const picking = !mini && (tool !== "Navigate" || temporary || !!region);
  const version = tree.providers.map((p) => `${p.id}:${p.gen}:${p.hash}`).join(";");
  const baseline = useRef(version);
  const tabs = selected ? store.tabs(selected.id) : [];
  const progress = version !== baseline.current ? "UI reloaded" : tabs.some((t) => t.agent === "working") ? "Working" :
    tabs.some((t) => t.waiting || t.question) ? "Needs you" : tabs.some((t) => t.agent === "error") ? "Error" : tabs.some((t) => t.agent === "idle") ? "Idle" : "";
  const [text, setText] = useState("");
  const overlay = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  // Navigate has no shield or global pointer handlers. While picking, consume
  // events even on protected shell layers without inspecting what's behind them.
  useLayoutEffect(() => {
    if (!picking && !locked) return;
    const block = (e: Event) => {
      if (overlay.current?.contains(e.target as Node)) return;
      e.preventDefault();
      e.stopPropagation();
    };
    const events = ["pointerdown", "pointerup", "mousedown", "mouseup", "touchstart", "touchend", "click", "auxclick", "dblclick", "contextmenu", "wheel"];
    for (const type of events) window.addEventListener(type, block, { capture: true, passive: false });
    return () => { for (const type of events) window.removeEventListener(type, block, true); };
  }, [picking, locked]);
  useLayoutEffect(() => {
    const release = () => { setOption(false); if (!draft) setHover(undefined); };
    const cancelDrag = () => { start.current = drag.current = undefined; setRegion(undefined); release(); };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Alt") {
        if (e.type === "keyup") release();
        else if (!locked && !mini) setOption(true);
      }
      if (e.key !== "Escape" || e.type !== "keydown") return;
      if (!locked && !picking && document.querySelector?.('.uit-k-dialog, .uit-k-menu')) return;
      e.preventDefault();
      e.stopPropagation();
      if (busy) return;
      if (drag.current || start.current) cancelDrag();
      else if (draft) { setDraft(undefined); setHover(undefined); }
      else if (review) setReview(false);
      else close();
    };
    window.addEventListener("keydown", key, true);
    window.addEventListener("keyup", key, true);
    window.addEventListener("blur", cancelDrag);
    return () => {
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("keyup", key, true);
      window.removeEventListener("blur", cancelDrag);
    };
  }, [close, locked, mini, picking, draft, review, busy]);
  useLayoutEffect(() => { if (draft) input.current?.focus(); }, [draft]);

  async function choose(value: string) {
    let id = Number(value);
    if (value.startsWith("new:")) {
      const project = store.project(Number(value.slice(4)));
      if (!project?.id || project.group !== "projects") return;
      setDestination(0); // on refusal Save must not address the previous session
      const choices = store.web?.new?.find((c) => c.machine === project.machine);
      const rows = choices?.project_rows?.find((r) => r.project === project.id)?.rows ?? choices?.projects;
      const choice = rows?.find((c) => c.harness !== "copilot" && c.harness !== "agy");
      if (!choice) return toast(choices?.note || "No supported harness installed", true);
      setBusy(true);
      const result = await run(choice.harness === "pi" ? { type: "new_chat", project_id: project.id } :
        { type: "new_claude_session", project_id: project.id, harness: choice.harness, account: choice.account ?? "" });
      setBusy(false);
      if (!result.ok || !result.created_id) return;
      id = result.created_id;
    }
    setReview(false);
    remembered.current = id;
    baseline.current = version;
    setDestination(id);
  }

  function point(x: number, y: number, pick: boolean, area?: Box) {
    if (locked) return;
    const el = document.elementsFromPoint(x, y).find((el) => el.getAttribute("data-uit-id") !== null);
    const n = el && tree.nodes.get(el.getAttribute("data-uit-id")!);
    if (!n || !el) return setHover(undefined);
    if (!pick && hover?.node === n) return;
    let owner = n;
    for (let p = tree.nodes.get(n.parent); p && p.component === n.component; p = tree.nodes.get(p.parent)) owner = p;
    const component = owner.src.component || "unknown"; // old hosts only supplied a placement key
    const surface = n.kind === "surface";
    const view = Number(n.surface.view);
    const doc = surface && n.surface.vk === 2 ? store.docs.find((d) => d.id === view) : undefined;
    const tab = surface ? store.tab(n.surface.vk === 1 ? view : doc?.tabs?.[0] ?? 0)?.tab : undefined;
    const name = surface ? `${n.surface.kind} · #${tab?.id || view} ${tab?.title || doc?.path.split("/").pop() || ""}` : `${component} › ${n.key}`;
    const box = area ?? el.getBoundingClientRect();
    const title = area ? `Region · ${Math.round(area.width)} × ${Math.round(area.height)} · ${component}` : name.slice(0, 160);
    setHover({ node: n, name: title, box });
    if (!pick) return;
    const provider = tree.providers[n.provider];
    const path: string[] = [];
    for (let p: UiNode | undefined = n; p; p = tree.nodes.get(p.parent)) path.push(p.key.slice(0, 104));
    const keys = path.reverse().join("/");
    setText("");
    setDraft({ title, box, command: {
      type: "inspect_comment", component: component.slice(0, 56), provider: `${provider.trust}:${provider.id}`.slice(0, 36),
      file: n.src.file.slice(0, 128), path: keys.length <= 104 ? keys : `${keys.slice(0, 37)}…${keys.slice(-64)}`, role: ROLES[n.sem.role] || n.kind,
      label: area ? "Region" : (surface ? name : n.sem.label).slice(0, 48), visible: area || surface || n.kind === "field" || n.kind === "native" ? "" : n.text.slice(0, 56),
      props: area ? `region=${[area.left, area.top, area.width, area.height].map(Math.round).join(",")}` :
        `tone=${n.style.tone} disabled=${!!(n.flags & FLAG.disabled)} selected=${!!(n.flags & FLAG.selected)}`,
      client: phone ? "phone" : "web", width: window.innerWidth, height: window.innerHeight,
    } });
  }
  async function save() {
    if (!draft || !text.trim() || !selected || busy) return;
    setBusy(true);
    const r = await run({ ...draft.command, ...(draft.box && { session: destination }), text });
    setBusy(false);
    if (r.ok) { setDraft(undefined); setHover(undefined); }
  }
  function move(e: PointerEvent, end: boolean) {
    const g = drag.current;
    if (!g || g.id !== e.pointerId) return;
    const bar = (e.currentTarget as HTMLElement).closest('.uit-inspect-bar')!.getBoundingClientRect();
    setPos({ x: position(e.clientX - g.x - 8, window.innerWidth - bar.width - 16, end),
      y: position(e.clientY - g.y - 8, window.innerHeight - bar.height - 16, end) });
    if (end) drag.current = undefined;
  }
  function draw(e: PointerEvent, end: boolean) {
    const a = start.current;
    if (!a) { if (tool !== "Region" && !end) point(e.clientX, e.clientY, false); return; }
    if (a.id !== e.pointerId) return;
    const r = rect(a.x, a.y, Math.max(0, Math.min(window.innerWidth, e.clientX)), Math.max(0, Math.min(window.innerHeight, e.clientY)));
    if (!end) return setRegion(r);
    start.current = undefined;
    setRegion(undefined);
    if (Math.min(r.width, r.height) >= 4) point(r.left + r.width/2, r.top + r.height/2, true, r);
    else if (tool === "Navigate" && Math.max(r.width, r.height) < 4) point(a.x, a.y, true);
  }
  const box = region ?? hover?.box;
  const anchor = draft?.box;
  return <div ref={overlay} class="uit-inspect-ui" data-protected="">
    {(picking || locked) && <div class="uit-inspect-shield" onPointerMove={(e) => draw(e, false)} onPointerUp={(e) => draw(e, true)}
      onClick={(e) => { e.preventDefault(); e.stopPropagation(); if (tool === "Annotate") point(e.clientX, e.clientY, true); }}
      onPointerCancel={() => { start.current = undefined; setRegion(undefined); }}
      onContextMenu={(e) => e.preventDefault()} onPointerDown={(e) => {
        e.preventDefault();
        if (locked || start.current || e.button !== 0 || tool === "Annotate") return;
        start.current = { id: e.pointerId, x: e.clientX, y: e.clientY };
        setRegion(rect(e.clientX, e.clientY, e.clientX, e.clientY));
        setHover(undefined);
        e.currentTarget.setPointerCapture(e.pointerId);
      }} />}
    {box && !review && <div class="uit-inspect-highlight" style={{ left: box.left, top: box.top, width: box.width, height: box.height }}>
      {!draft && !region && hover && <span>{hover.name}</span>}
    </div>}
    <div class={`uit-inspect-bar${mini ? " mini" : ""}`} role="toolbar" aria-label="Inspect UI"
      style={{ left: `${pos.x * 100}%`, top: `${pos.y * 100}%`, transform: `translate(${-pos.x * 100}%, ${-pos.y * 100}%)` }}>
      <div class="uit-inspect-tools">
        <button type="button" class="btn uit-inspect-grip" aria-label="Move Inspect toolbar" title="Drag to move or dock"
          onPointerDown={(e) => {
            if (e.button !== 0) return;
            const b = e.currentTarget.closest('.uit-inspect-bar')!.getBoundingClientRect();
            drag.current = { id: e.pointerId, x: e.clientX - b.left, y: e.clientY - b.top };
            e.currentTarget.setPointerCapture(e.pointerId);
          }} onPointerMove={(e) => move(e, false)} onPointerUp={(e) => move(e, true)} onPointerCancel={() => { drag.current = undefined; }}>⠿</button>
        {mini ? <button class="btn" onClick={() => setMini(false)}>Inspect · {count} ▴</button> : <>
          {(["Navigate", "Annotate", "Region"] as const).map((mode) => <button class="btn" key={mode} disabled={locked}
            aria-pressed={(temporary ? "Annotate" : tool) === mode} onClick={() => { setTool(mode); setHover(undefined); }}>{mode}</button>)}
          <button class="btn" disabled={locked} aria-label="Collapse Inspect" onClick={() => { setMini(true); setTool("Navigate"); setHover(undefined); }}>−</button>
          <button class="btn" disabled={busy || !!draft} onClick={close}>Done</button>
        </>}
      </div>
      {!mini && <div class="uit-inspect-target">
      <label><select aria-label="Comments go to" autoFocus={!selected} value={selected?.id ?? 0} disabled={busy || !!draft && !draft.box} onChange={(e) => void choose(e.currentTarget.value)}>
        {!selected && <option disabled value={0}>Choose session</option>}
        {sessions.map((s) => <option key={s.id} value={s.id}>{s.home ? "Atlas" : `${s.title || "Session"} · #${s.id}`}{s.id === destination && progress ? ` · ${progress}` : ""}</option>)}
        {store.projects.filter((p) => p.group === "projects" && p.id && !p.missing).map((p) => <option key={p.id} value={`new:${p.id}`}>New session in {p.name || p.label}</option>)}
      </select></label>
      {remote ? <span>Review on {remote}</span> : <button class="btn" disabled={!!draft} onClick={() => setReview(!review)}>Review ({count})</button>}
      <button class="btn primary" disabled={!selected || (!remote && !count) || busy || !!draft} onClick={async () => {
        baseline.current = version;
        setBusy(true);
        try { await run({ type: "comments_send_now", session: destination }); } finally { setBusy(false); }
      }}>Send now</button>
      </div>}
    </div>
    {review && !draft && <div class="uit-inspect-review" style={pos.y > .5 ? { top: 0 } : { bottom: 0 }}>
      <button class="btn" onClick={() => setReview(false)}>Back</button>
      {!comments.length && "No comments"}
      {comments.map((c) => <div key={c.id}><small>{c.what}</small><p>{c.text}</p>
        <button class="btn" onClick={() => { setText(c.text); setDraft({ command: { type: "comment_edit", comment_id: c.id }, title: "Edit comment" }); }}>Edit</button>
        <button class="btn" onClick={() => void run({ type: "comment_delete", comment_id: c.id })}>Delete</button>
      </div>)}
    </div>}
    {draft && <div class="uit-inspect-compose" style={{ left: `clamp(0px, ${anchor?.left ?? 8}px, 100% - min(400px, 100%))`, ...(pos.y > .5 ? { top: 0 } : { bottom: 0 }) }}>
      <strong>{draft.title}</strong>
      <input ref={input} aria-label="Comment for the agent" class="uit-inspect-input" maxLength={2000} placeholder="Comment for the agent…" value={text}
        onInput={(e) => setText(e.currentTarget.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.isComposing) void save(); }} />
      <button class="btn" disabled={busy} onClick={() => { setDraft(undefined); setHover(undefined); }}>Cancel</button>
      <button class="btn primary" disabled={!selected || !text.trim() || busy} onClick={() => void save()}>Save</button>
    </div>}
  </div>;
}
