//! The holder's logic, in a world that is only memory.
mod cost;
mod handover;
mod kids;
mod links;
mod search;
mod sim;
mod trace;
mod watch;
mod world;

use deckhand_holder_wire::ChildKey;
use deckhand_holder_wire::message::Code;
use deckhand_holder_wire::record::After;

use world::News;

fn after(news: &[News]) -> After {
    news.iter().find_map(|n| if let News::Holder(record) = n { Some(record.after) } else { None }).expect("the holder says what it is")
}
fn count(news: &[News], of: impl Fn(&News) -> bool) -> usize {
    news.iter().filter(|n| of(n)).count()
}
fn refusals(news: &[News]) -> Vec<(Option<ChildKey>, Code)> {
    news.iter().filter_map(|n| if let News::Refused(key, code) = n { Some((*key, *code)) } else { None }).collect()
}
