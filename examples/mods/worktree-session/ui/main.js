// The repository's worktrees, as the window's Files know them, and a button for a session in one. The
// picking is the worker's: a pane can only run its own mod's actions.

import { View } from "gpui-kit";
import { Badge, Button, EmptyState, Icon, Panel, Row, ScrollArea, Stack, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

/** Lists are made anew by every selector: the same words are the same list. */
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const worktreesOf = (state) => (state.files?.worktrees ?? []).filter((one) => !one.missing && !one.bare).map(({ path, branch, current, main }) => ({ path, name: branch || path?.split("/").pop() || "Detached", current, main }));

export default class Worktrees extends View {
  init() {
    this.worktrees = watch(worktreesOf, same);
    this.refused = "";
  }

  create(cx) {
    const sent = action("new_worktree_session"); // before the first await: later it is nobody's click
    cx.spawn(async (cx) => {
      const { ok, error } = await sent;
      this.refused = ok ? "" : error || "Deckhand refused it.";
      cx.notify();
    });
  }

  render() {
    const worktrees = this.worktrees.value;
    const create = Button.new("new-session").label("New session in worktree…").icon("plus").variant("primary").on_click((_, cx) => this.create(cx));
    const refused = Text.new(this.refused).ink("danger").wrap();
    if (worktrees.length === 0) {
      return Stack.new()
        .size_full()
        .child(EmptyState.new("No worktrees listed").icon("worktree").description("Those of the project in Files are listed here. The button looks in the selected project.").action(create))
        .when(this.refused !== "", (el) => el.child(refused));
    }
    return Panel.new().child(
      ScrollArea.new("worktrees").child(
        Stack.new()
          .spacing("md")
          .inset("md")
          .child(Row.new().child(create))
          .when(this.refused !== "", (el) => el.child(refused))
          .children(
            worktrees.map(({ name, path, current, main }) =>
              Row.new()
                .spacing("sm")
                .child(Icon.new("worktree").size("sm").ink("muted"))
                .child(Stack.new().spacing("none").flex_1().min_w_0().child(Text.new(name)).child(Text.new(path).size("sm").ink("muted").mono()))
                .when(main === true, (el) => el.child(Badge.new("Main")))
                .when(current === true, (el) => el.child(Badge.new("In Files").tone("accent"))),
            ),
          ),
      ),
    );
  }
}
