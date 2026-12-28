import { View } from "gpui-kit";
import { Button, Row, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

export default class NextUp extends View {
  init() {
    this.last = watch(s => s.views.plugins?.["next-up"]?.data.last);
  }

  render() {
    const last = this.last?.value;
    return Row.new().spacing("sm")
      .child(Button.new("next").size("sm").label("Next needing you").on_click(() => action("next")))
      .child(Text.new(typeof last === "string" ? `Last: ${last}` : "").size("sm"));
  }
}
