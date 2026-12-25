//! What the people at the links are like, where a run would show it only by chance.

use deckhand_protocol::message::Ping;

use super::*;

fn asks_for_a_row(run: &mut Run, who: usize) {
    let key = format!("k{}", run.next_request());
    run.asks(who, a_script(&format!("set {key} 1")), vec![Does::row("probe", &key, json!("1"))]);
    run.look();
}
/// One answer more than is kept comes while its reader is slow. It goes on from where the welcome says, and hears all the rest.
#[test]
fn whoever_was_told_too_much_goes_on_from_what_the_welcome_says() {
    let mut run = Run::new(false);
    run.leaves(2, false);
    run.desk.there.0.borrow_mut().small = None;
    run.comes_back(2).unwrap();
    run.people[2].reads = Reads::Nothing;
    (0..=ANSWERS_KEPT_MAX).for_each(|_| asks_for_a_row(&mut run, 2));
    assert_eq!(run.people[2].it.serial.get(), 0);
    run.leaves(2, false);
    run.comes_back(2).unwrap();
    let again = run.people[2].it.welcome.again.unwrap();
    assert_eq!((again.after.get(), again.up_to.get()), (1, 1 + ANSWERS_KEPT_MAX as u64));
    run.heals();
    run.at_rest();
}
/// One message of each link in a round, also of one that comes in the middle of it. What a link had said and nobody had read
/// goes with it.
#[test]
fn each_link_is_served_in_its_turn_and_none_that_has_ended() {
    let mut run = Run::new(false);
    let ping = ClientMessage::Ping(Ping { n: 1.into() });
    let puts = |run: &mut Run, who: usize| run.desk.puts(&run.people[who].it, &ping);
    let link = |run: &Run, who: usize| Some(run.people[who].it.link);
    [2, 1, 1, 2].into_iter().for_each(|who| puts(&mut run, who));
    assert_eq!(run.desk.serves(), link(&run, 1));
    puts(&mut run, 0);
    for who in [2, 0, 1, 2] {
        assert_eq!(run.desk.serves(), link(&run, who));
    }
    assert_eq!(run.desk.serves(), None);
    // One is lost, and one is ended by the core.
    [2, 1].into_iter().for_each(|who| puts(&mut run, who));
    assert_eq!(run.desk.serves(), link(&run, 1));
    run.leaves(2, false);
    puts(&mut run, 1);
    run.is_revoked(1).unwrap();
    assert_eq!(run.desk.serves(), None);
}
