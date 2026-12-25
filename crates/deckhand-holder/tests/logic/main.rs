//! The holder's logic, in a world that is only memory (`world`). What it promises, and the test of it. `search` tries every
//! order of events in small worlds and random ones in a larger world, with a twin that knows every byte (`sim`): marked *.
//!
//! **Who is the core** (`links`)
//! - At most one link is the core's, and it is the newest that said a welcome `HELLO`.*
//!   `the_newest_core_counts_and_what_an_older_one_said_is_done_first`
//! - What the older core said before is done first*, but only so much and so long:
//!   `an_older_link_is_read_only_so_long`; also if it is noticed at a write that it is gone, and if its answers have no room:
//!   `what_a_core_said_before_it_went_still_counts`, `a_full_queue_doesnt_cost_a_core_its_last_words`. Nothing it says later is
//!   heard, and half a frame is nothing: `half_a_frame_is_nothing`.
//! - Only what the process that was let in has surely written counts. macOS can't say that of one that is gone, so there its
//!   unread words are lost, and the next core says them again:* `whose_words_count_when_a_process_is_gone`.
//! - Of who never said `HELLO` nothing is done: `who_never_said_hello_is_closed_unread`. It has five seconds, and one try:
//!   `who_doesnt_say_hello_in_time_or_at_first_is_closed`. Only so many are let in, and the holder rests when no descriptor
//!   is left: `only_so_many_are_let_in`, `without_descriptors_the_door_is_left_alone_for_a_moment`.
//! - A refused `HELLO` touches nobody; one that is too new for the holder may ask for an upgrade and nothing else:
//!   `two_versions`.
//! - A link that broke, one that is silent for 30 seconds of the machine's waking time, one that another process writes to
//!   and one that sends nonsense end, and the children live on:* `a_silent_core_is_dropped_and_one_that_says_ping_isnt`,
//!   `time_asleep_doesnt_count`, `nonsense_costs_its_link_and_a_bad_message_only_itself`. Time in which the holder didn't listen
//!   costs nobody anything: `time_in_which_the_holder_didnt_listen_costs_nobody_anything`.
//! - A mistake in the holder while it serves a link costs that link: `a_mistake_while_a_link_is_served_costs_only_that_link`.
//! - A refused message has its code, names its child and has done nothing:* `nonsense_costs_...`,
//!   `a_child_that_isnt_there`. A question is always answered with its number.
//! - A core that doesn't read costs a bounded queue: `a_core_that_doesnt_read_costs_only_a_bounded_queue`. Frames may come in
//!   any pieces: `frames_come_in_any_pieces`. A turn hears 256 KiB of a link at the most:
//!   `a_turn_hears_no_more_of_a_link_than_its_share`.
//! - Answers and the children's news take turns, so a flood of one keeps the other waiting for what is queued and one share of
//!   each, and no longer: `questions_and_news_both_go_forward`.
//! - A secret isn't shown, also when half of it has come: `a_secret_that_is_still_coming_isnt_shown`.
//!
//! **Children** (`kids`)
//! - A key starts at most one child for as long as the holder has it:* `a_known_key_starts_nothing`. After that nobody knows it
//!   here; that it is never used twice is the core's to see to. A kind or a limit the holder doesn't know starts
//!   nothing: `nonsense_costs_...`. There is room for so many: `there_is_room_for_so_many_of_each_kind`.
//! - A failed start and an end are kept until the child is released:* `a_failed_start_is_kept_until_it_is_released`. A start
//!   has a limit, and holds up nobody: `a_start_that_takes_too_long_is_killed`,
//!   `a_slow_start_holds_up_nobody_and_loses_no_input`,
//!   `a_start_that_is_noticed_at_the_last_moment_gets_its_input_and_the_end_of_it`. One that ran is never said to have failed:*
//!   `one_that_ran_is_never_said_to_have_failed`.
//! - Every byte of a stdio child's output is confirmed, held or not read yet, and comes in order; a full buffer makes the child
//!   wait:* `output_is_kept_until_it_is_confirmed_and_a_full_buffer_makes_the_child_wait`.
//! - A terminal waits only for a core that has asked for its output, with its first `CONFIRM`; else its oldest output goes:*
//!   `a_terminal_waits_for_a_core_that_is_there`,
//!   `a_terminal_never_waits_for_a_core_that_isnt_there_and_its_last_output_is_kept`. Error output may lose its oldest bytes:
//!   `error_output_may_lose_its_oldest_bytes_and_says_so`.
//! - Every byte of input goes in once and in order: a repetition is skipped, a gap refused, a piece that doesn't fit refused
//!   whole:* `input_has_offsets`. What was accepted goes in with no core there, and then the end:*
//!   `what_was_accepted_is_written_with_no_core_there`.
//! - The end of a stream is no end of the child, and the child's own end is where its last byte was: nothing after it is read
//!   or passed on:* `a_closed_stream_is_not_the_end_of_the_child`, `nothing_is_passed_on_past_the_childs_own_end`. A terminal is
//!   read to its end at once, whatever is kept already: `all_that_a_terminal_holds_is_read_at_its_programs_end`.
//! - Nobody ends a child but who released it, asked for a signal or for the end of everything.* A released one is never heard
//!   of again, and a hung-up shell that stays is killed: `released_it_is_ended_and_nobody_hears_of_it_again`,
//!   `one_can_be_released_while_it_starts`. A reaped one gets no signal: `a_terminals_size_front_and_signals`.
//! - Text for an idle shell goes in whole or not at all: `text_for_an_idle_shell_is_written_whole_or_not_at_all`.
//! - One that floods can't keep another waiting for more than a queue and 16 KiB of each other stream:
//!   `one_that_floods_keeps_nobody_waiting_without_a_limit`. Quiet children cost a turn nothing:
//!   `cost::quiet_children_cost_a_turn_nothing`.
//!
//! **From one to the next** (`handover`, `trace`)
//! - A successor that was named is the only one that is welcome, once, with its secret, for a minute:
//!   `only_the_successor_that_was_named_is_welcome`, and the model's trace. Also if it was named in the older core's last words:
//!   `a_successor_named_in_the_last_words_is_the_only_one_that_is_welcome`.
//! - The mark and the holder's name stay: `the_mark_and_the_name_of_the_holder_stay`. So does the lock, and nobody but a core
//!   gets it:* `the_lock_is_kept_through_restarts_and_upgrades`, `the_lock_waits_until_a_byte_is_taken`.
//! - An upgrade keeps everything but the links:* `an_upgrade_keeps_everything_but_the_links`. Refused, it changes nothing, and
//!   the link goes on:* `a_refused_upgrade_changes_nothing`,
//!   `what_is_kept_comes_in_the_same_pieces_wherever_its_memory_is_split`. What is queued is sent first:
//!   `what_is_queued_is_sent_before_an_upgrade`. If the core hasn't read it after three seconds, the upgrade is refused:
//!   `an_upgrade_is_refused_if_the_core_doesnt_read_and_it_loses_nothing`.
//! - Only the attached core asks for one, and gets none while a child starts:
//!   `only_the_attached_core_asks_for_an_upgrade_and_not_while_a_child_starts`. A holder that adopted its children does no
//!   upgrade and starts no core: `a_holder_that_adopted_does_no_upgrade_and_starts_no_core`.
//! - The holder ends by itself when for ten seconds nobody is there, nothing is kept and nobody is awaited:*
//!   `it_ends_when_nobody_needs_it`. Asked for the end of everything, it ends within two seconds and leaves nobody who can be
//!   killed:* `everything_ends_within_a_limit_when_a_core_asks`, `the_end_of_everything_isnt_undone_by_a_newer_core`.
//!   `a_core_that_left_and_doesnt_close_is_closed`. Until then a child that cleans up can still speak:
//!   `who_is_told_to_end_can_still_speak`, as much as it likes.
//! - Told that nothing is to be kept, the holder ends every child when no core is attached and none is awaited, and stays itself:*
//!   `with_nothing_to_keep_the_children_end_with_their_core`,
//!   `with_nothing_to_keep_the_children_wait_for_a_core_that_is_awaited`, `what_was_said_last_of_keeping_counts`. It isn't
//!   replaced meanwhile: `there_is_no_upgrade_while_a_child_cleans_up`.
//!
//! **The watch over the core** (`watch`)
//! - A core that went without a word is started again after 1, 2, 4, 8 and 16 seconds, and no more after the sixth failure in
//!   a row; a minute attached starts the count over. One that said goodbye isn't started. An upgrade doesn't lose the count.
//!   A start that failed is over when that is known: `the_pause_begins_when_the_start_has_failed`.
//! - A successor or a started core that isn't there after 20 seconds has failed, and nobody needs its secret any more.
//! - A window, and nobody else, may ask how it stands, and for the core before this one, which is then the one that is awaited.
//!
//! And after every turn, everywhere: `Holder::check`, nothing that is due is left undone, and nothing stays ready for ever.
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
