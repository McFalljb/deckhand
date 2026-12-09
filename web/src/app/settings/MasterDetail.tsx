// The browser's master-detail for Settings › Skills, Subagents, Policies and Extensions & Mods (the
// window's src/ui_settings_md.odin): a list pane and a detail pane that scroll on their own, the
// detail's title, badges and actions in a header that stays put. Wider than 1080 px: a 320 px list;
// 761-1080 px: a narrower list; a phone (≤ 760 px, app.phone): the list, then one item's screen,
// with Back in the phone bar (Settings.tsx PhoneDetailCtx). Long text (LongText) goes last in the
// detail and scrolls with it: one scroller per pane, never a box that scrolls inside another.

import { createContext } from "preact";
import { useContext, useEffect } from "preact/hooks";
import { useApp } from "../ctx.ts";

// What an authoring control a browser may not use says (the action is this Mac's user's: .User_Here).
export const AT_YOUR_MAC = "At your Mac";

// Settings' phone bar while an item's screen shows: its title, and what Back (and Esc) do.
export interface PhoneDetail {
  title: string;
  back: () => void;
}
export const PhoneDetailCtx = createContext<(d: PhoneDetail | null) => void>(() => {});

export type Badge = string | { text: string; warn?: boolean };

export interface MdRow {
  id: string;
  title: string;
  badges?: Badge[];
  sub?: string;
  dim?: boolean; // archived
  group?: string; // a heading over the rows that share it
}

export interface MdDetail {
  title: string;
  subtitle?: string; // a line under the title, in the header (a subagent's title)
  badges: Badge[];
  actions: any;
  body: any;
}

// The item the detail shows: the chosen one if it is still listed, else (not on a phone) the first.
export function mdCurrent(rows: MdRow[], chosen: string | null, phone: boolean): string | null {
  if (chosen && rows.some((r) => r.id === chosen)) return chosen;
  return phone || !rows.length ? null : rows[0].id;
}

function Tag({ b }: { b: Badge }) {
  const t = typeof b === "string" ? { text: b } : b;
  return t.text ? <span class={"atlas-tag" + (t.warn ? " warn" : "")}>{t.text}</span> : null;
}

export function MasterDetail(props: {
  name: string;
  head: any;
  rows: MdRow[];
  current: string | null;
  onSelect: (id: string | null) => void;
  detail: MdDetail | null;
  empty: string;
  placeholder: string;
}) {
  const app = useApp();
  const setPhoneDetail = useContext(PhoneDetailCtx);
  const layout = app.phone ? "phone" : app.compact ? "tablet" : "desktop";
  const onPhoneDetail = app.phone && !!props.detail;
  const title = props.detail?.title ?? "";
  useEffect(() => {
    if (!onPhoneDetail) return;
    setPhoneDetail({ title, back: () => props.onSelect(null) });
    return () => setPhoneDetail(null);
  }, [onPhoneDetail, title]);

  let lastGroup: string | undefined;
  const list = (
    <div class="set-md-list" role="listbox" aria-label={props.name}>
      <div class="set-md-list-head">{props.head}</div>
      {props.rows.length === 0 ? <p class="muted small set-md-empty">{props.empty}</p> : null}
      {props.rows.map((r) => {
        const head = r.group && r.group !== lastGroup ? <div class="set-md-group">{r.group}</div> : null;
        lastGroup = r.group;
        const on = r.id === props.current;
        return (
          <>
            {head}
            <button type="button" role="option" aria-selected={on ? "true" : "false"} class={"set-md-row" + (on ? " on" : "") + (r.dim ? " dim" : "")} data-id={r.id} onClick={() => props.onSelect(r.id)}>
              <span class="set-md-row-top">
                <span class="set-md-row-title">{r.title}</span>
                {(r.badges ?? []).map((b) => (
                  <Tag b={b} />
                ))}
              </span>
              {r.sub ? <span class="set-md-row-sub">{r.sub}</span> : null}
            </button>
          </>
        );
      })}
    </div>
  );
  const d = props.detail;
  const detail = (
    <div class="set-md-detail">
      {d ? (
        <>
          <div class="set-md-head">
            <div class="set-md-head-title">
              <strong class="set-md-title">{d.title}</strong>
              {d.badges.map((b) => (
                <Tag b={b} />
              ))}
            </div>
            <div class="set-md-actions">{d.actions}</div>
            {d.subtitle ? <p class="set-md-subtitle muted small">{d.subtitle}</p> : null}
          </div>
          <div class="set-md-body">{d.body}</div>
        </>
      ) : (
        <p class="muted small set-md-empty">{props.placeholder}</p>
      )}
    </div>
  );
  return (
    <div class={"set-md " + layout} data-md={props.name} data-layout={layout}>
      {app.phone ? (onPhoneDetail ? detail : list) : (
        <>
          {list}
          {detail}
        </>
      )}
    </div>
  );
}

// Buttons for what only this Mac's user may do: shown, greyed, with "At your Mac".
export function MacActions({ labels }: { labels: string[] }) {
  return (
    <>
      {labels.map((l) => (
        <button type="button" class="btn small" disabled title={AT_YOUR_MAC}>
          {l}
        </button>
      ))}
      <span class="set-md-at-mac">{AT_YOUR_MAC}</span>
    </>
  );
}

// Label and value pairs; an empty value is left out.
export function Facts({ rows }: { rows: [string, any][] }) {
  return (
    <dl class="set-md-facts">
      {rows
        .filter(([, v]) => v !== "" && v !== null && v !== undefined)
        .map(([k, v]) => (
          <>
            <dt>{k}</dt>
            <dd>{v}</dd>
          </>
        ))}
    </dl>
  );
}

// Long text (a profile's body, a policy's nudge), all of it, in the detail's own scroll: put it last.
export function LongText({ text, label }: { text: string; label: string }) {
  return (
    <pre class="set-md-long" aria-label={label}>
      {text}
    </pre>
  );
}

// A date for "archived" or "last used" (local, short): "Mar 4" this year, "Mar 4, 2025" before,
// as the window says it.
export function dayLabel(ts: number, now: Date = new Date()): string {
  if (!ts) return "";
  const d = new Date(ts * 1000);
  const year = d.getFullYear() === now.getFullYear() ? undefined : "numeric";
  return d.toLocaleDateString(undefined, { year, month: "short", day: "numeric" });
}
