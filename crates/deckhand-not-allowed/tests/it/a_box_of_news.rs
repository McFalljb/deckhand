//! News that isn't a domain's own type: nobody would hear it.
use deckhand_core::{engine::Cx, settings};

fn tells(cx: &mut Cx<'_>) {
    cx.tell(Box::new(settings::News::Colours));
}

fn main() {}
