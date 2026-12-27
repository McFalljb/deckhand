//! A domain that calls whoever stands above it: what the engine asks of the domains is for the engine alone.
use deckhand_core::engine::Cx;

fn calls(cx: &mut Cx<'_>) {
    (cx.model.above().terminals.holder_gone)(cx);
    (cx.model.domains().above.terminals.holder_gone)(cx);
}

fn main() {}
