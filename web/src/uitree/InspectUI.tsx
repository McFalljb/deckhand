// A sibling of the desk, not a child: the desk's capture handler never sees
// an Inspect click as an outside click on a menu or dialog.
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../app/ctx.ts";
import { ROLES } from "./Renderer.tsx";
import { FLAG, type UiNode, type UiTree } from "./types.ts";

interface Hit {
  node: UiNode;
  box: DOMRect;
  name: string;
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
  const [draft, setDraft] = useState<{ command: object; title: string; box?: DOMRect }>();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const overlay = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  // The protected confirmation bar must stay visible above the desk. Block
  // input to it and other shell layers before any of their handlers run.
  useLayoutEffect(() => {
    const block = (e: Event) => {
      if (overlay.current?.contains(e.target as Node)) return;
      e.preventDefault();
      e.stopPropagation();
    };
    const events = ["pointerdown", "pointerup", "mousedown", "mouseup", "touchstart", "touchend", "click", "auxclick", "dblclick", "contextmenu", "wheel"];
    for (const type of events) window.addEventListener(type, block, { capture: true, passive: false });
    return () => { for (const type of events) window.removeEventListener(type, block, true); };
  }, []);
  useLayoutEffect(() => {
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      close();
    };
    window.addEventListener("keydown", escape, true);
    return () => window.removeEventListener("keydown", escape, true);
  }, [close]);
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
    setDestination(id);
  }

  function point(e: MouseEvent, pick: boolean) {
    e.preventDefault();
    e.stopPropagation();
    if (draft || review) return;
    const el = document.elementsFromPoint(e.clientX, e.clientY).find((el) => el.getAttribute("data-uit-id") !== null);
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
    const box = el.getBoundingClientRect();
    setHover({ node: n, name: name.slice(0, 160), box });
    if (!pick) return;
    const provider = tree.providers[n.provider];
    const path: string[] = [];
    for (let p: UiNode | undefined = n; p; p = tree.nodes.get(p.parent)) path.push(p.key.slice(0, 104));
    const keys = path.reverse().join("/");
    setText("");
    setDraft({ title: name.slice(0, 160), box, command: {
      type: "inspect_comment", component: component.slice(0, 56), provider: `${provider.trust}:${provider.id}`.slice(0, 36),
      file: n.src.file.slice(0, 128), path: keys.length <= 104 ? keys : `${keys.slice(0, 37)}…${keys.slice(-64)}`, role: ROLES[n.sem.role] || n.kind,
      label: (surface ? name : n.sem.label).slice(0, 48), visible: surface || n.kind === "field" || n.kind === "native" ? "" : n.text.slice(0, 56),
      props: `tone=${n.style.tone} disabled=${!!(n.flags & FLAG.disabled)} selected=${!!(n.flags & FLAG.selected)}`,
      client: phone ? "phone" : "web", width: window.innerWidth, height: window.innerHeight,
    } });
  }
  async function save() {
    if (!draft || !text.trim() || !selected || busy) return;
    setBusy(true);
    const r = await run({ ...draft.command, ...(draft.box && { session: destination }), text });
    setBusy(false);
    if (r.ok) setDraft(undefined);
  }
  const box = hover?.box;
  const anchor = draft?.box;
  return <div ref={overlay} class="uit-inspect-ui" data-protected="">
    <div class="uit-inspect-shield" onPointerMove={(e) => point(e, false)} onClick={(e) => point(e, true)}
      onContextMenu={(e) => e.preventDefault()} onPointerDown={(e) => e.preventDefault()} />
    {box && !review && <div class="uit-inspect-highlight" style={{ left: box.left, top: box.top, width: box.width, height: box.height }}>
      {!draft && <span>{hover.name}</span>}
    </div>}
    <div class="uit-inspect-bar" role="toolbar" aria-label="Inspect UI">
      <label>Comments go to: <select autoFocus={!selected} value={selected?.id ?? 0} disabled={busy || !!draft && !draft.box} onChange={(e) => void choose(e.currentTarget.value)}>
        {!selected && <option disabled value={0}>Choose session</option>}
        {sessions.map((s) => <option key={s.id} value={s.id}>{s.home ? "Atlas" : `${s.title || "Session"} · #${s.id}`}</option>)}
        {store.projects.filter((p) => p.group === "projects" && p.id).map((p) => <option key={p.id} value={`new:${p.id}`}>New session in {p.name || p.label}</option>)}
      </select></label>
      {remote ? <span>Review on {remote}</span> : <button class="btn" disabled={!!draft} onClick={() => setReview(!review)}>Review ({count})</button>}
      <button class="btn primary" disabled={(!remote && !count) || busy} onClick={() => void run({ type: "comments_send_now", session: destination })}>Send now</button>
      <button class="btn" onClick={close}>Done</button>
    </div>
    {review && !draft && <div class="uit-inspect-review">
      {!comments.length && "No comments"}
      {comments.map((c) => <div key={c.id}><small>{c.what}</small><p>{c.text}</p>
        <button class="btn" onClick={() => { setText(c.text); setDraft({ command: { type: "comment_edit", comment_id: c.id }, title: "Edit comment" }); }}>Edit</button>
        <button class="btn" onClick={() => void run({ type: "comment_delete", comment_id: c.id })}>Delete</button>
      </div>)}
    </div>}
    {draft && <div class="uit-inspect-compose" style={{ left: `min(${anchor?.left ?? 8}px, 100% - min(400px, 100%))`, top: `clamp(90px, ${(anchor?.bottom ?? 90) + 6}px, 100% - 148px)` }}>
      <strong>{draft.title}</strong>
      <input ref={input} aria-label="Comment for the agent" class="uit-inspect-input" maxLength={2000} placeholder="Comment for the agent…" value={text}
        onInput={(e) => setText(e.currentTarget.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.isComposing) void save(); }} />
      <button class="btn" disabled={busy} onClick={() => setDraft(undefined)}>Cancel</button>
      <button class="btn primary" disabled={!selected || !text.trim() || busy} onClick={() => void save()}>Save</button>
    </div>}
  </div>;
}
