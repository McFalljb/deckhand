# Machines in the Bridge: v0.25.0 → Study 06

Audit **before** restoration, `b85b10a2`. Paths without a directory are under
`ui/deckhand/components/`. Native and desktop web share `render`; the phone used
`sidebar.lua:580` (tabs) and `session_actions.lua:19` instead. The baseline is
`643a9c1d`, `docs/GUIDE.md:606–680,815–858,3558–3568`, `src/ui_sidebar.odin:930,2167–2440`
and `src/ui_jobs.odin:336–371,477`. Study 06 `app.js:321–374` and `01_desk.png`
supply the row spacing, secondary line and amber/blue counts, not the feature set.

| Function | Native | Desktop web | Phone | Evidence at baseline |
|---|---|---|---|---|
| Add at the end even with no machines; off → Machines settings | missing | missing | missing | `sidebar.lua:231–249,357–359` only offered Add in a conditional menu. Palette already linked Settings (`src/core/ui_palette.odin:163`). |
| This Mac: hostname, dot, this Mac, menu | partial | partial | missing | `sidebar.lua:236–238` literal This Mac only with peers; host available at `src/core/ui_view.odin:258`. |
| Link dot, status/reason, hover diagnostic, phase-specific action | partial | partial | missing | `sidebar.lua:137,243–245` words only; `src/core/ui_view.odin:327` already has the action. Settings has some buttons (`settings.lua:103–137`), Fleet a separate summary (`fleet.lua:25–42`). |
| Per-machine needs-you/working counts; fold to waiting rows and count; save local fold | missing | missing | missing | `sidebar.lua:140,236–246,303–310,553` folds groups only, counts globally. |
| Machine menu: connect/login/take back, folder, page, rename, remove, settings | partial | partial | missing | `sidebar.lua:348–389,639–646` already sends commands, but Settings opens the wrong page and folder lacks capability check. |
| Projects without open work, resume, Add folder and New session under remote projects | partial | partial | missing | `sidebar.lua:173–191,254–290` groups open rows, history only in search; `picker.lua:118–156` already chooses remote harnesses. |
| Name machine in Needs you, Pinned, Recent, filter results, compact sessions | missing | missing | missing | `sidebar.lua:55,77–89,200–219,283,590` matches but does not display the machine. |
| Quick switch: on machine for project, tab, open and saved session | missing | missing | missing | `palette.lua:234–271`; machine management already at `palette.lua:204–228`. |
| Fresh session on a matching project; three per machine, eight total, overflow | partial | missing | missing | `src/core/handoff.odin:48–73` caps and counts; `src/core/ui_view.odin:300` omitted browser targets; `picker.lua:302–310,366–377` checks stale targets, `sidebar.lua:415–419` dropped overflow. |
| Continue a local pi conversation there | partial | missing | missing | `sidebar.lua:420–423`, `picker.lua:346` shortened label, `src/core/ui_view.odin:1307–1333` open only. `src/core/commands.odin:1367,1383` disallows browser handoff. |
| Jobs: foldable machine/status/count headers, owner groups, read-only remote jobs | partial | partial | partial | `jobs.lua:56–78,258–282` prefixes local owner with host. `src/core/ui_view.odin:795–797` only counts remote jobs. |
| Mac-only controls visible with a host note, gated by command authority | partial | partial | partial | `sidebar.lua:352–355` has some checks; `settings.lua:118–128,491` uses platform and hides Rename. See PLATFORM-EXCEPTIONS.md P5. |

The sidebar is a client of the existing command door, not a second connection manager.
SSH, retries, installation, confirmation, routing, and transcript validation stay in the core.
The phone keeps its tab strip; **Machines** opens the shared tree. Browser permissions,
not the presence of a browser, decide which commands the tree can send.
