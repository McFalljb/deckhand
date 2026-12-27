//! How much of a long text goes where, always counted in bytes as they are sent. Secrets are hidden before anything is cut: half a secret
//! looks like none.
//!
//! **One piece of news is never larger than an answer has room for** ([`pieces_of`]). What is too long stands there with its beginning, and
//! says where all of it is. Only what the user has said themselves comes whole, in as many pieces as it takes: nobody else has it.

use deckhand_protocol::{
    activity::{ActivityState, Outcome as Ending},
    agent::{NewsItem, Reply, TaskRow},
    command::agents::ActionItemState,
    news::bytes,
    text::{Line, Text, as_sent},
};

/// Of one piece. So each fits into an answer, beside something of what runs.
pub(super) const PIECE_BYTES_MAX: usize = 7 << 10;
/// Of a line that somebody watches for.
const MATCHED_CHARS_MAX: usize = 300;

/// How many of these fit, one after the other.
fn count(chars: impl Iterator<Item = char>, most: usize) -> usize {
    let ends = chars.scan(0, |all, c| {
        *all += as_sent(c);
        Some(*all)
    });
    ends.take_while(|end| *end <= most).count()
}
/// Its beginning, with so many characters.
fn begins(text: &str, chars: usize) -> &str {
    text.char_indices().nth(chars).map_or(text, |(at, _)| &text[..at])
}
/// Its beginning, and that there is more.
pub(super) fn shortened(all: &str, chars: usize, more: &str) -> Text {
    let first = begins(all, chars);
    let text = if first.len() == all.len() { all.into() } else { format!("{first}…\n(This is only the beginning: {more}.)") };
    Text::new(text).expect("it is hardly longer than what it was made of, and that was one")
}
/// The same in so many bytes.
pub(super) fn begins_in(all: &str, bytes: usize, more: &str) -> Text {
    shortened(all, count(all.chars(), bytes - 200), more)
}
/// How it begins and how it ends, if it is longer than that, and that something is left out.
pub(super) fn both_ends(text: &str, most: usize) -> Text {
    let is_whole = count(text.chars(), most) == text.chars().count();
    let half = most.saturating_sub(200) / 2;
    let (first, last) = (begins(text, count(text.chars(), half)), count(text.chars().rev(), half));
    let last = text.char_indices().rev().take(last).last().map_or("", |(at, _)| &text[at..]);
    let cut = || format!("{first}…\n(Deckhand keeps no more of this than how it begins and how it ends: {} bytes are left out here.)\n…{last}", text.len() - first.len() - last.len());
    Text::new(if is_whole { text.into() } else { cut() }).expect("it is as short as it has to be")
}

/// What somebody is told, each piece as large as it may be.
pub(super) fn pieces_of(mut what: NewsItem) -> Vec<NewsItem> {
    // (so much of each piece of an answer is for all that stands beside its text)
    const BESIDE: usize = 2 << 10;
    if let NewsItem::Matched(it) = &mut what {
        it.lines.iter_mut().for_each(|line| cut(line, MATCHED_CHARS_MAX));
    }
    let is_too_large = bytes(&what) > PIECE_BYTES_MAX;
    if let NewsItem::Answer(it) = &mut what
        && is_too_large
        && let Some(text) = it.text.take()
    {
        fit(&mut what, BESIDE);
        return in_parts(&what, text.as_str(), PIECE_BYTES_MAX - BESIDE - 100);
    }
    fit(&mut what, PIECE_BYTES_MAX);
    vec![what]
}
fn in_parts(answer: &NewsItem, mut text: &str, most: usize) -> Vec<NewsItem> {
    let mut parts = vec![];
    while !text.is_empty() {
        let (part, rest) = text.split_at(begins(text, count(text.chars(), most)).len());
        parts.push(Text::new(part).expect("a part of one"));
        text = rest;
    }
    let number = |n: usize| u32::try_from(n).ok().filter(|_| parts.len() > 1);
    let of_all = number(parts.len());
    let each = parts.iter().enumerate().map(|(i, part)| {
        let mut piece = answer.clone();
        if let NewsItem::Answer(it) = &mut piece {
            (it.text, it.part, it.parts) = (Some(part.clone()), number(i + 1), of_all);
        }
        piece
    });
    each.collect()
}

// ---- one that is too large

/// A text in it that somebody has written, so that nobody knows how long it is. Of the larger ones: who has all of it.
enum Long<'a> {
    Line(&'a mut Line),
    Text(&'a mut Text, &'static str),
}
/// Each long text of it is cut a little shorter, until all of it has at most so many bytes.
fn fit(what: &mut NewsItem, most: usize) {
    for each in [6 << 10, 3 << 10, 1_500, 700, 300, 150, 60] {
        if bytes(what) <= most {
            return;
        }
        for long in long_texts(what) {
            match long {
                Long::Line(it) => cut(it, count(it.as_str().chars(), each)),
                // (what is said behind it takes some room, too)
                Long::Text(it, more) => *it = shortened(it.as_str(), count(it.as_str().chars(), each.max(300)), more),
            }
        }
    }
}
fn cut(line: &mut Line, chars: usize) {
    let first = begins(line.as_str(), chars);
    if first.len() < line.as_str().len() {
        *line = Line::cleaned(&format!("{first}…"));
    }
}
fn long_texts(what: &mut NewsItem) -> Vec<Long<'_>> {
    const THERE: &str = "agent.status has more of it, as long as that agent is there";
    const YOURS: &str = "agent.status of yourself has all that Deckhand keeps";
    const INBOX: &str = "agent.inbox has all of it";
    const ITEMS: &str = "action_item.list has all of it";
    let mut all = vec![];
    match what {
        NewsItem::Task(it) => all.extend(of_a_task(&mut it.task, YOURS)),
        NewsItem::Stalled(it) => all.extend(of_a_task(&mut it.task, YOURS)),
        NewsItem::Matched(it) => {
            all.extend(of_a_task(&mut it.task, YOURS));
            all.extend(it.lines.iter_mut().map(Long::Line));
        }
        NewsItem::Agent(it) => {
            all.push(Long::Line(&mut it.title));
            if let ActivityState::Exited(it) = &mut it.activity {
                all.extend(of_an_end(&mut it.outcome));
            }
            all.extend(it.unheard.as_mut().map(Long::Line));
            all.extend(it.result.as_mut().map(|it| Long::Text(it, THERE)));
        }
        NewsItem::Watch(it) => {
            all.extend(it.title.as_mut().map(Long::Line));
            all.extend(it.result.as_mut().map(|it| Long::Text(it, THERE)));
        }
        NewsItem::Reply(it) => {
            if let Reply::Text(it) = &mut it.reply {
                all.push(Long::Text(it, INBOX));
            }
        }
        NewsItem::Mail(it) => all.extend([Long::Line(&mut it.from.title), Long::Text(&mut it.text, INBOX)]),
        NewsItem::Answer(it) => {
            all.push(Long::Text(&mut it.question, "it is what you have asked"));
            all.extend(it.chosen.iter_mut().map(Long::Line));
        }
        NewsItem::Item(it) => {
            let asked = &mut it.item.asked;
            all.extend([&mut asked.item, &mut asked.question].map(Long::Line));
            all.extend([&mut asked.context, &mut asked.otherwise].into_iter().filter_map(|it| Some(Long::Text(it.as_mut()?, ITEMS))));
            all.extend(asked.options.iter_mut().flatten().flat_map(|it| [Some(&mut it.label), it.about.as_mut()]).flatten().map(Long::Line));
            if let ActionItemState::Answered(it) = &mut it.item.state {
                all.extend(it.chosen.iter_mut().map(Long::Line));
                all.extend(it.text.as_mut().map(|it| Long::Text(it, ITEMS)));
            }
        }
        NewsItem::Time(_) | NewsItem::LeftOut(_) => {}
    }
    all
}
fn of_a_task<'a>(it: &'a mut TaskRow, more: &'static str) -> impl Iterator<Item = Long<'a>> {
    let output = it.last_output.as_mut().map(|it| Long::Text(it, more));
    [Long::Line(&mut it.title)].into_iter().chain(output).chain(it.outcome.iter_mut().flat_map(of_an_end))
}
fn of_an_end(it: &mut Ending) -> impl Iterator<Item = Long<'_>> {
    let lines: Vec<_> = match it {
        Ending::Done(it) => it.warnings.iter_mut().collect(),
        Ending::Failed(it) => it.message.iter_mut().collect(),
        Ending::Stopped(_) | Ending::Lost(_) => vec![],
    };
    lines.into_iter().map(Long::Line)
}
