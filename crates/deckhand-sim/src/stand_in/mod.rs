//! The core for the tests of its clients: the real engine, as a program over lines of JSON. What the domains would do is the
//! test's. `lines` says how the two speak.

mod lines;

use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::{BufRead, StdinLock, Stdout, Write, stdin, stdout},
    rc::Rc,
    sync::Arc,
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_core::engine::{
    LinkId,
    stand_in::{self, Does, Done, Out, Shows, StandIn, Then, Who, Wrong},
};
use deckhand_protocol::{
    command::CommandName,
    error::{ErrorCode, Refusal},
};
use serde::de::DeserializeOwned;

use lines::{FromTest, ToTest};

/// The two ends of the program. A command that is done in the middle of a turn asks here, too.
struct Talk {
    from: StdinLock<'static>,
    to: Stdout,
}
impl Talk {
    fn says(&mut self, line: &ToTest) {
        let mut line = serde_json::to_vec(line).expect("a line is JSON");
        line.push(b'\n');
        // (if nobody reads any more, nobody writes either, and the program ends)
        let _ = self.to.write_all(&line).and_then(|()| self.to.flush());
    }
    fn hears<T: DeserializeOwned>(&mut self) -> Option<Result<T, Wrong>> {
        let mut line = String::new();
        match self.from.read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(serde_json::from_str(&line).map_err(|why| Wrong(stand_in::why(&why)))),
        }
    }
}

/// Until the test has no more to say.
pub fn run() {
    let talk = Rc::new(RefCell::new(Talk { from: stdin().lock(), to: stdout() }));
    let mut core = None;
    loop {
        let Some(line) = talk.borrow_mut().hears() else { return };
        let said = line.and_then(|line| does(&mut core, line, &talk));
        let mut to = talk.borrow_mut();
        if let Err(Wrong(why)) = said {
            to.says(&ToTest::Wrong { why });
        }
        for out in core.as_mut().map(StandIn::out).unwrap_or_default() {
            to.says(&match out {
                Out::Message(LinkId(link), message) => ToTest::Message { link, text: String::from_utf8(message).expect("a message is JSON") },
                Out::Stream(LinkId(link), channel, bytes) => ToTest::Stream { link, channel, bytes: BASE64_STANDARD.encode(bytes) },
                Out::Ended(LinkId(link)) => ToTest::Ended { link },
                Out::Did(request, command) => ToTest::Did { request, command },
                Out::Answered(n, refusal) => ToTest::Answered { n, refusal },
            });
        }
        to.says(&ToTest::Done { due: core.as_ref().and_then(StandIn::due) });
    }
}

fn does(core: &mut Option<StandIn>, line: FromTest, talk: &Rc<RefCell<Talk>>) -> Result<(), Wrong> {
    if let FromTest::Begin { version, large_view } = line {
        let talk = talk.clone();
        let asks = move |request, by: &_, command: &deckhand_protocol::command::Command| {
            let mut talk = talk.borrow_mut();
            talk.says(&ToTest::Runs { request, by: Clone::clone(by), command: Box::new(command.clone()) });
            let said = match talk.hears() {
                Some(Ok(FromTest::Does(does))) => made(command.name(), does),
                Some(Ok(_)) => Err(Wrong("what this command does comes first".into())),
                Some(Err(why)) => Err(why),
                None => Err(Wrong("the test ended".into())),
            };
            said.unwrap_or_else(|Wrong(why)| {
                talk.says(&ToTest::Wrong { why });
                Does { shows: Shows::default(), then: Then::Refused(Refusal::new(ErrorCode::Internal, "The test said something wrong.")) }
            })
        };
        *core = Some(StandIn::new(version, large_view, Box::new(asks))?);
        return Ok(());
    }
    let core = core.as_mut().ok_or_else(|| Wrong("`begin` comes first".into()))?;
    match line {
        FromTest::Begin { .. } => unreachable!("done above"),
        FromTest::Open { link, peer } => core.open(
            LinkId(link),
            match peer {
                lines::Peer::Browser { device, key } => Who::Browser(device, key),
                lines::Peer::Window {} => Who::Window,
                lines::Peer::Agent { agent, level, token } => Who::Agent(agent, level, token),
                lines::Peer::Script { token } => Who::Script(token),
                lines::Peer::Plugin { plugin, package, may, token } => Who::Plugin(plugin, package, may, token),
            },
        ),
        FromTest::Say { link, text } => core.say(LinkId(link), text.into_bytes()),
        FromTest::Close { link, by_them } => core.close(LinkId(link), by_them),
        FromTest::Read { link, on } => core.read(LinkId(link), on),
        FromTest::Time { now } => core.time(now),
        FromTest::Files { files } => core.has_files(files.into_iter().map(|it| (it.tab, it.path, it.text)).collect()),
        FromTest::Show { views } => {
            core.show(Shows::read(&views)?);
            Ok(())
        }
        FromTest::AskFirst { command, words } => {
            core.ask_first(command, words.as_deref());
            Ok(())
        }
        FromTest::Does(_) => Err(Wrong("no command asks what it does".into())),
        FromTest::Finish { request, does } => {
            let does = made(core.waits(request)?, does)?;
            core.finish(request, &does)
        }
        FromTest::Decide { ask, yes } => core.decide(ask, yes),
        FromTest::Send { link, message } => core.send(LinkId(link), &message),
        FromTest::Happens { what } => core.happens(&what),
        FromTest::Runs { agent } => {
            core.runs(agent);
            Ok(())
        }
        FromTest::Tell { agent, news, quiet } => core.tell(agent, &news, quiet == Some(true)),
        FromTest::Asks { link, n, what } => core.asks(LinkId(link), n, &what),
        FromTest::EndLink { link, why } => core.end_link(LinkId(link), stand_in::read(&why)?),
        FromTest::Restart { keeps_store, version } => {
            core.restart(keeps_store, version);
            Ok(())
        }
    }
}

fn made(of: CommandName, does: lines::Does) -> Result<Does, Wrong> {
    let then = match does.then {
        lines::Then::Done { reply, large } => {
            let bytes = |(place, bytes): (String, String)| match BASE64_STANDARD.decode(bytes) {
                Ok(bytes) => Ok((place, Arc::from(bytes))),
                Err(why) => Err(Wrong(format!("{place}: {why}"))),
            };
            Then::Done(Done::read(of, reply, large.into_iter().map(bytes).collect::<Result<BTreeMap<_, _>, _>>()?)?)
        }
        lines::Then::Refused { refusal } => Then::Refused(stand_in::read(&refusal)?),
        lines::Then::Later { did } => Then::Later { did },
    };
    Ok(Does { shows: Shows::read(&does.views)?, then })
}
