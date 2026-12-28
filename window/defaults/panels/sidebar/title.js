// The window draws its controls once. A page only leaves room for the part of the
// title that crosses its left edge, measured by the host after the columns flex.
import { BrandMark, IconButton, Row, Stack, Text, WorkspacePage } from "deckhand-ui";
import { run, setUi, watch } from "deckhand";

export const bellTip = ({ unread, approvals }) => ["Notifications", unread > 0 && `${unread} unread`, approvals > 0 && `${approvals} to approve`].filter(Boolean).join(", ");

export function windowTitle({ open, unread, approvals }) {
  return Row.new().absolute().top_0().left_0().h(44).w(260).pl(76).spacing("xs")
    .child(BrandMark.new().size("md"))
    .child(Text.new("Deckhand").weight("semibold").flex_none())
    .child(IconButton.new("search-open", "search", "Search sessions, projects and chats").size("sm").on_click(() => setUi({ bridge_search: true })))
    .child(Row.new().spacing("none").flex_none()
      .child(IconButton.new("bell", "bell", bellTip({ unread, approvals })).size("sm").selected(unread + approvals > 0).on_click(() => run("notifications")))
      .child(IconButton.new(open ? "hide-bridge" : "show-bridge", "panel-left", open ? "Hide Bridge, ⌘B" : "Show Bridge, ⌘B").size("sm").on_click(() => run("toggle_left"))));
}

export const watchTitle = () => watch((s) => Number(s.ui.title_inset) || 0);
export const titleSpace = (width, padding = 0) => Stack.new().w(Math.max(0, width - padding)).flex_none();

export function pageWithTitle(id, name, inset, status) {
  if (!inset) return WorkspacePage.new(id, [name]).when(!!status, (page) => page.status(status));
  return WorkspacePage.new(id, []).status(Row.new().spacing("sm").child(titleSpace(inset, 24))
    .child(Text.new(name).weight("medium").flex_none()).when(!!status, (row) => row.child(status)));
}
