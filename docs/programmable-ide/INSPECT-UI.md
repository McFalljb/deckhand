# Inspect UI

A client-local floating toolbar, not a change to the session on screen. Navigate passes
input through. Annotate, Region and temporary Option picks capture input before the desk.
A region records `region=x,y,width,height` in logical window units in `props`, anchored to
the component at its midpoint. Collapse restores Navigate. Dragging the grip snaps near
each edge; the toolbar doesn't change the work area's size. Agent activity and a UI
reload are independent observations, not evidence a requested fix was applied.

Pick against the last rendered native UI tree / Clay boxes or the DOM's `data-uit-*` nodes. Capture the pointer
before popup dismissal or surface input, and snapshot only on pick. A surface contributes its
kind and tab identity, not its contents. No screenshot; no hit pass while off.

`inspect_comment` takes an explicit session id, user text and bounded one-line pick fields:
component, provider, source path, key path, role, label, visible text, selected props, client,
width and height. Core formats the fields as data in `Pending_Comment.what`, source `ui`,
`tab_id = 0`. No crop or arbitrary file read. This is a user command, not a public version
of internal `comment_add`. It uses the same per-session limit, revisions, review commands,
attachment/ack and `comments_send_now` path as browser and app picks.

Pin the destination on entry (remember an explicit choice); reject a stale id, never silently
switch to the session on screen. Atlas is the Home session. A new project session must exist
before a comment can be queued: create it through normal session creation, then pin its id.

File plan: command table, comments and session projections in `src/core`; native actions,
input and `ui_tree` rendering in `src`; component identity in `src/uilua`; browser overlay
and event capture in `web/src`; sidebar count in bundled Lua. Test the command and delivery
with the existing bridge fixtures, and exercise hit/capture on native and both web layouts.
