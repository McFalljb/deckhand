//! Remote terminals: the hub consumes the actual frames of a second core with a simulated holder.

use std::{collections::VecDeque, time::Duration};

use deckhand_holder_wire::{
    ChildKey,
    launch::{Role, Size},
};
use deckhand_protocol::{
    caller::Placement,
    command::pages::BrowserOpen,
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame, Grid, SnapshotFormat},
    hello::write_hello,
    id::{SessionId, TabId},
    message::{ClientMessage, CoreMessage, FromCore, PictureFormat, TerminalAttach, TerminalAttached, TerminalDetach, TerminalGone, TerminalTo, read_core, write},
    text::WebAddress,
    view::MachineState,
};

use super::TwoCores;
use crate::{
    engine::{
        LinkId,
        io::{Event, OnChannel, Peer},
        outbox::Sending,
        testing::{Heard, Someone, for_script},
        tokens::Token,
    },
    launch::{self, LaunchPlan},
    machines::{
        LinkEffect, TERMINAL_CREDIT_MAX, TerminalChange, TerminalOutput, TerminalReceipt, TerminalStream, adopt_connection, close_terminal, link_state, on_core_message, on_terminal_frame,
        open_terminal, take_pending_effects,
    },
    sessions, terminal,
};

const GRID: Grid = Grid { cols: 80, rows: 24, width: 640, height: 384 };

fn pair() -> TwoCores {
    let mut world = TwoCores::new();
    world.pair_both_and_reach();
    world.b.attaches();
    world.b.does(|cx| launch::users_environment(cx, [].into()));
    world.connect_a_to_b();
    world
}

fn shell(w: &mut TwoCores, n: u64) -> ChildKey {
    let tab = TabId::here(n);
    let size = Size { columns: 80, rows: 24, width: 640, height: 384 };
    let child =
        w.b.tries(|cx| {
            let plan = LaunchPlan { spec: launch::testing::spec(), role: Role::Terminal(size), placement: Placement::Host, speaks: None };
            let key = launch::testing::launch(cx, &format!("child.{n}"), plan)?;
            sessions::put(cx, tab, SessionId::here(1), "Shell", Some(key.get()));
            terminal::starts_with(cx, key, None);
            Ok(key)
        })
        .unwrap();
    w.b.holder(|h| h.reads_all());
    w.b.holder(|h| vec![h.starts(child)]);
    w.b.holder(|h| h.reads_confirms());
    w.b.does(|cx| terminal::shows(cx, tab, Some(child), false));
    w.b.later(Duration::ZERO);
    child
}

fn print(w: &mut TwoCores, child: ChildKey, bytes: &[u8]) {
    w.b.holder(|h| {
        h.prints(child, bytes);
        h.sends(child)
    });
    w.b.later(Duration::ZERO);
}

fn send(w: &mut TwoCores, frame: Frame<'_>) {
    let (channel, said) = OnChannel::of(&frame).unwrap();
    w.b.turn(Event::OnChannel { link: w.b_link_for_a.unwrap(), channel, said });
    w.b.holder(|h| h.reads_all());
}

fn next(w: &mut TwoCores) -> Result<TerminalChange, Vec<u8>> {
    let link = w.b_link_for_a.unwrap();
    loop {
        w.b.later(Duration::ZERO);
        let message = match w.b.takes(link).expect("peer has output") {
            Sending::Message(bytes) => bytes,
            Sending::Frame(bytes) => return Err(bytes),
            Sending::Stream(..) => panic!("unexpected file"),
        };
        let FromCore::Message(msg) = read_core(&message).unwrap() else { panic!() };
        assert!(!matches!(msg, CoreMessage::Call(_)), "the hub is not a window on the other machine");
        let effects = w.a.tries(|cx| on_core_message(cx, w.id_b, w.a_to_b_gen.unwrap(), msg, message.len()).map_err(|why| why.0)).unwrap();
        for out in effects.send {
            w.b.turn(Event::Said { link, bytes: write(&out) });
        }
        if let Some(change) = effects.terminal {
            return Ok(change);
        }
    }
}

fn attach(w: &mut TwoCores, n: u64) -> TerminalStream {
    let ask = w.a.tries(|cx| open_terminal(cx, TabId::on(w.id_b, n))).unwrap();
    assert_eq!(ask.formats, [PictureFormat::Vt]);
    w.b.turn(Event::Said { link: w.b_link_for_a.unwrap(), bytes: write(&ClientMessage::TerminalAttach(ask)) });
    let TerminalChange::Attached { stream, .. } = next(w).unwrap() else { panic!() };
    let bytes = next(w).unwrap_err();
    let TerminalOutput::Show { frame: Frame::Snapshot { format: SnapshotFormat::Vt, .. }, through, credit: None } = receive(w, stream, &bytes) else { panic!() };
    assert_eq!(draw(w, through), 0);
    stream
}

fn receive<'a>(w: &mut TwoCores, stream: TerminalStream, bytes: &'a [u8]) -> TerminalOutput<'a> {
    w.a.tries(|cx| Ok(stream.receive(cx, bytes))).unwrap()
}

fn draw(w: &mut TwoCores, through: TerminalReceipt) -> u32 {
    let credit = w.a.tries(|cx| Ok(through.drawn(cx))).unwrap();
    let Some(credit) = credit else { return 0 };
    let frame = credit.frame(w.a.model()).unwrap();
    let Frame::Credit { bytes, .. } = frame else { panic!() };
    send(w, frame);
    bytes
}

fn reconnect(w: &mut TwoCores) -> TerminalChange {
    let (generation, hello) = w.a.tries(|cx| adopt_connection(cx, w.id_b)).unwrap();
    w.a_to_b_gen = Some(generation);
    let link = w.b.connects(&Peer::Machine { machine: w.id_a });
    w.b_link_for_a = Some(link);
    w.b.turn(Event::Said { link, bytes: write_hello(&hello) });
    next(w).unwrap()
}

#[test]
fn remote_terms_types_resizes_resumes_and_drops_input_for_a_replacement() {
    let mut w = pair();
    let child = shell(&mut w, 1);
    w.b.leaves(&w.win_b);
    let mut script = w.b.program(Token { session: Some(SessionId::here(1)), ..for_script() });
    w.b.asks(&mut script, BrowserOpen { url: WebAddress::new("https://site.example/").unwrap(), session: None });
    assert_eq!(w.b.answer(&mut script), Heard::Refused(ErrorCode::BrowserNotHere));
    let first = attach(&mut w, 1);
    let grid = Grid { cols: 100, rows: 30, ..GRID };
    let resize = first.resize(w.a.model(), grid).unwrap();
    let focus = first.focus(w.a.model(), true).unwrap();
    send(&mut w, resize);
    send(&mut w, focus);
    let key = w.a.tries(|cx| first.typed(cx, true, b"key")).unwrap().unwrap();
    let frame = key.frame(w.a.model()).unwrap();
    send(&mut w, frame);
    send(&mut w, frame);
    {
        let world = w.b.there.0.borrow();
        let (typed, sizes) = world.holder.got(child);
        assert_eq!(typed, b"key");
        assert_eq!(sizes.last().unwrap().columns, 100);
    }
    // OSC 52 stays terminal output. It never becomes a clipboard request on the hub.
    const OUTPUT: &[u8] = b"\x1b]52;c;aGk=\x07echo";
    print(&mut w, child, OUTPUT);
    let mut resized = false;
    let pending = loop {
        let bytes = next(&mut w).unwrap_err();
        match receive(&mut w, first, &bytes) {
            TerminalOutput::Show { frame: Frame::Resize { grid: g, .. }, .. } => resized = g == grid,
            TerminalOutput::Show { frame: Frame::Data { bytes: OUTPUT, .. }, through, .. } => break through,
            TerminalOutput::Ignored => (),
            other => panic!("{other:?}"),
        }
    };
    assert!(resized);
    assert!(!w.a.hears(&mut w.win_a).iter().any(|it| matches!(it, CoreMessage::Call(_))));
    w.cut_a_to_b();
    assert_eq!(link_state(w.a.model(), w.id_b), Some(MachineState::Offline));
    assert!(key.frame(w.a.model()).is_none());
    assert!(w.a.tries(|cx| first.typed(cx, true, b"back")).unwrap().is_none());
    let TerminalChange::Attached { stream, replay, dropped: None, .. } = reconnect(&mut w) else { panic!() };
    assert_eq!(link_state(w.a.model(), w.id_b), Some(MachineState::Online));
    let through = loop {
        let bytes = next(&mut w).unwrap_err();
        assert!(matches!(receive(&mut w, first, &bytes), TerminalOutput::Ignored));
        match receive(&mut w, stream, &bytes) {
            TerminalOutput::Show { frame: Frame::Data { offset: 0, bytes: OUTPUT, .. }, through, .. } => break through,
            TerminalOutput::Show { frame: Frame::Resize { grid: g, .. }, .. } if g == grid => (),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(draw(&mut w, pending), 0);
    assert_eq!(draw(&mut w, through) as usize, OUTPUT.len());
    assert_eq!(replay.len(), 1);
    let frame = replay[0].frame(w.a.model()).unwrap();
    send(&mut w, frame);
    assert_eq!(w.b.there.0.borrow().holder.got(child).0, b"keyback");
    w.cut_a_to_b();
    w.a.tries(|cx| stream.typed(cx, true, b"old")).unwrap();
    let replacement = shell(&mut w, 1);
    let TerminalChange::Attached { stream: new, replay, dropped: Some(why), .. } = reconnect(&mut w) else { panic!() };
    assert!(replay.is_empty());
    assert_eq!(why.code(), ErrorCode::Stale);
    assert_eq!(w.a.tries(|cx| stream.typed(cx, true, b"late")).unwrap_err().code(), ErrorCode::Stale);
    assert!(w.b.there.0.borrow().holder.got(replacement).0.is_empty());
    let detach = w.a.tries(|cx| Ok(close_terminal(cx, TabId::on(w.id_b, 1)))).unwrap().unwrap();
    w.b.turn(Event::Said { link: w.b_link_for_a.unwrap(), bytes: write(&ClientMessage::TerminalDetach(detach)) });
    assert!(!new.is_current(w.a.model()));
}

#[test]
fn slow_link_full_flood_window_does_not_delay_echo() {
    let mut w = pair();
    let flood = shell(&mut w, 1);
    let quiet = shell(&mut w, 2);
    let stalled = attach(&mut w, 1);
    let interactive = attach(&mut w, 2);
    print(&mut w, flood, &vec![0; 2 * TERMINAL_CREDIT_MAX as usize]);
    let mut held = 0;
    let mut backlog = VecDeque::new();
    while held < TERMINAL_CREDIT_MAX as usize {
        let frame = next(&mut w).unwrap_err();
        let TerminalOutput::Show { frame: Frame::Data { bytes, .. }, through, credit: None } = receive(&mut w, stalled, &frame) else { panic!() };
        held += bytes.len();
        backlog.push_back(through);
    }
    assert_eq!(held, TERMINAL_CREDIT_MAX as usize);
    // One return frame per tick. First the flood is stalled; then it competes for the link at one frame per key.
    for (i, key) in b"abcdefghijklmnop".iter().enumerate() {
        let granted = if i < 8 { 0 } else { draw(&mut w, backlog.pop_front().unwrap()) };
        print(&mut w, flood, &[0; 4096]);
        let input = w.a.tries(|cx| interactive.typed(cx, true, &[*key])).unwrap().unwrap();
        let frame = input.frame(w.a.model()).unwrap();
        send(&mut w, frame);
        let echo = *w.b.there.0.borrow().holder.got(quiet).0.last().unwrap();
        print(&mut w, quiet, &[echo]);
        if i >= 8 {
            let flood = next(&mut w).unwrap_err();
            let TerminalOutput::Show { frame: Frame::Data { bytes, .. }, through, .. } = receive(&mut w, stalled, &flood) else { panic!() };
            assert_eq!(bytes.len(), granted as usize);
            backlog.push_back(through);
        }
        let ack = next(&mut w).unwrap_err();
        assert!(matches!(receive(&mut w, interactive, &ack), TerminalOutput::Ignored));
        let frame = next(&mut w).unwrap_err();
        let TerminalOutput::Show { frame: Frame::Data { bytes, .. }, through, .. } = receive(&mut w, interactive, &frame) else { panic!() };
        assert_eq!(bytes, &[*key]);
        assert_eq!(draw(&mut w, through), 1);
    }
    let bytes = draw(&mut w, backlog.pop_back().unwrap());
    assert_eq!(bytes, TERMINAL_CREDIT_MAX);
    let frame = next(&mut w).unwrap_err();
    assert!(matches!(receive(&mut w, stalled, &frame), TerminalOutput::Show { frame: Frame::Data { .. }, .. }));
}

fn encoded(frame: Frame<'_>) -> Vec<u8> {
    let mut wire = vec![];
    frame.write(&mut wire);
    wire
}

#[test]
fn discarded_bytes_are_credited_once_to_their_attachment_and_gaps_resume_at_the_viewer() {
    let mut w = pair();
    shell(&mut w, 1);
    let stream = attach(&mut w, 1);
    let channel = stream.channel();
    let data = |offset| encoded(Frame::Data { channel, offset, bytes: b"abcd" });
    let TerminalOutput::Show { through: old, .. } = receive(&mut w, stream, &data(0)) else { panic!() };
    let TerminalOutput::Credit(late) = receive(&mut w, stream, &data(0)) else { panic!() };
    let TerminalOutput::Show { frame: Frame::Data { offset: 4, bytes: b"cd", .. }, credit: Some(overlap), .. } = receive(&mut w, stream, &data(2)) else { panic!() };
    assert_eq!(overlap.frame(w.a.model()), Some(Frame::Credit { channel, bytes: 2 }));
    let picture = encoded(Frame::Snapshot { channel, grid: GRID, offset: 10, format: SnapshotFormat::Vt, bytes: b"snapshot" });
    let TerminalOutput::Show { through, credit: Some(replaced), .. } = receive(&mut w, stream, &picture) else { panic!() };
    assert_eq!(replaced.frame(w.a.model()), Some(Frame::Credit { channel, bytes: 6 }));
    assert!(w.a.tries(|cx| Ok(old.discarded(cx))).unwrap().is_none());
    assert_eq!(draw(&mut w, through), 0);
    let TerminalOutput::Show { through, .. } = receive(&mut w, stream, &data(10)) else { panic!() };
    assert_eq!(draw(&mut w, old), 0);
    assert_eq!(draw(&mut w, through), 4);
    assert_eq!(draw(&mut w, through), 0);
    let TerminalOutput::Resync(ask) = receive(&mut w, stream, &data(15)) else { panic!() };
    assert_eq!(ask.have.unwrap().offset.get(), 14);
    assert!(!stream.is_current(w.a.model()));
    assert!(late.frame(w.a.model()).is_none());
    // The viewer lost a frame after it had reached the hub. The new link has none of its credit.
    let TerminalChange::Attached { stream: current, .. } = reconnect(&mut w) else { panic!() };
    let bytes = next(&mut w).unwrap_err();
    let TerminalOutput::Show { frame: Frame::Snapshot { .. }, through, credit: None } = receive(&mut w, current, &bytes) else { panic!() };
    let retry = w.a.tries(|cx| Ok(through.discarded(cx))).unwrap().unwrap();
    assert_eq!(retry.have.unwrap().offset.get(), 14);
    assert_eq!(draw(&mut w, through), 0);
}

#[test]
fn terminal_gone_only_retires_the_addressed_viewer_once() {
    let mut w = pair();
    shell(&mut w, 1);
    shell(&mut w, 2);
    let other = attach(&mut w, 2);
    let live = attach(&mut w, 1);
    let tab = live.tab();
    let gone = |w: &mut TwoCores, to| {
        let msg = CoreMessage::TerminalGone(TerminalGone { tab: TabId::here(1), to, refusal: Refusal::new(ErrorCode::NotFound, "private peer detail") });
        w.a.tries(|cx| on_core_message(cx, w.id_b, w.a_to_b_gen.unwrap(), msg, 200).map_err(|why| why.0)).unwrap()
    };
    assert!(gone(&mut w, TerminalTo::Channel(other.channel())).ignored);
    assert!(live.is_current(w.a.model()));
    let retires_once = |w: &mut TwoCores, to: TerminalTo| {
        let effect = gone(w, to.clone());
        let Some(TerminalChange::Gone { tab: ended, why }) = effect.terminal else { panic!() };
        assert_eq!(ended, tab);
        assert_eq!(why.code(), ErrorCode::Gone);
        assert!(!why.message().contains("private peer detail"));
        assert!(gone(w, to).ignored);
        assert!(other.is_current(w.a.model()));
    };
    retires_once(&mut w, TerminalTo::Channel(live.channel()));
    assert!(!live.is_current(w.a.model()));
    let ask = w.a.tries(|cx| open_terminal(cx, tab)).unwrap();
    assert!(gone(&mut w, TerminalTo::Channel(live.channel())).ignored);
    retires_once(&mut w, TerminalTo::Attach(ask.attach));
}

#[test]
fn bad_terminal_stream_ends_alone() {
    let mut w = pair();
    shell(&mut w, 1);
    shell(&mut w, 2);
    let other = attach(&mut w, 2);
    for case in 0..8 {
        let stream = attach(&mut w, 1);
        let channel = stream.channel();
        let picture = |format, bytes: &[u8]| encoded(Frame::Snapshot { channel, grid: GRID, offset: 0, format, bytes });
        let wire = match case {
            0 => picture(SnapshotFormat::Ghostty, b"no"),
            1 => picture(SnapshotFormat::Vt, &vec![0; (2 << 20) + 1]),
            2 => encoded(Frame::Resize { channel, offset: 0, grid: Grid { cols: u16::MAX, ..GRID } }),
            3 => encoded(Frame::Credit { channel, bytes: u32::MAX }),
            4 => encoded(Frame::Data { channel, offset: u64::MAX, bytes: b"x" }),
            5 => vec![255; 9],
            6 => {
                let wire = picture(SnapshotFormat::Vt, b"screen");
                for _ in 1..4 {
                    assert!(matches!(receive(&mut w, stream, &wire), TerminalOutput::Show { .. }));
                }
                wire
            }
            _ => {
                for offset in 0..4 {
                    let part = encoded(Frame::Data { channel, offset: offset * 65536, bytes: &[0; 65536] });
                    assert!(matches!(receive(&mut w, stream, &part), TerminalOutput::Show { .. }));
                }
                encoded(Frame::Data { channel, offset: 0, bytes: b"x" })
            }
        };
        assert!(matches!(receive(&mut w, stream, &wire), TerminalOutput::Broken(_)));
        assert!(!stream.is_current(w.a.model()));
        assert!(other.is_current(w.a.model()));
        w.a.does(|cx| {
            close_terminal(cx, stream.tab());
        });
    }
    let ask = w.a.tries(|cx| open_terminal(cx, TabId::on(w.id_b, 1))).unwrap();
    let mut reply = TerminalAttached {
        tab: ask.tab,
        to: TerminalTo::Attach(ask.attach),
        channel: other.channel(),
        run: "test".into(),
        input: 0u32.into(),
        refused: 0u32.into(),
        output: 0u32.into(),
        grid: GRID,
        takes: true,
    };
    for tab in [TabId::on(w.id_a, 1), ask.tab] {
        reply.tab = tab;
        let msg = CoreMessage::TerminalAttached(reply.clone());
        let effects = w.a.tries(|cx| on_core_message(cx, w.id_b, w.a_to_b_gen.unwrap(), msg, 200).map_err(|why| why.0)).unwrap();
        if tab == ask.tab {
            assert!(matches!(effects.terminal, Some(TerminalChange::Gone { .. })));
        } else {
            assert!(effects.ignored);
        }
        assert!(other.is_current(w.a.model()));
    }
}

fn effects(w: &mut TwoCores) -> Vec<LinkEffect> {
    w.a.tries(|cx| Ok(take_pending_effects(cx, w.id_b))).unwrap()
}

fn frames(w: &mut TwoCores, stream: TerminalStream) -> Vec<Vec<u8>> {
    effects(w)
        .into_iter()
        .map(|it| {
            let LinkEffect::Terminal { machine, conn_gen, stream: owner, frame } = it else { panic!("unexpected effect: {it:?}") };
            assert_eq!((machine, conn_gen, owner), (w.id_b, stream.generation(), stream));
            frame
        })
        .collect()
}

fn attached(w: &mut TwoCores, link: LinkId) -> TerminalAttached {
    while let Some(out) = w.a.takes(link) {
        match out {
            Sending::Message(bytes) => {
                if let FromCore::Message(CoreMessage::TerminalAttached(it)) = read_core(&bytes).unwrap() {
                    return it;
                }
            }
            Sending::Frame(bytes) => assert!(matches!(Frame::split(&bytes, u32::MAX), Ok(Some((Frame::Credit { .. }, _))))),
            Sending::Stream(..) => panic!("unexpected stream"),
        }
    }
    panic!("no terminal.attached on {link:?}")
}

fn next_frame(w: &mut TwoCores, link: LinkId) -> Vec<u8> {
    let Some(Sending::Frame(frame)) = w.a.takes(link) else { panic!("expected a viewer frame") };
    frame
}

fn say(w: &mut TwoCores, link: LinkId, channel: Channel, said: OnChannel) {
    w.a.turn(Event::OnChannel { link, channel, said });
}

#[test]
fn viewer_attachment_is_routed_once_for_a_window_and_browser() {
    let mut w = pair();
    shell(&mut w, 1);
    let browser = w.a.browser();
    let tab = TabId::on(w.id_b, 1);
    let ask = TerminalAttach { tab, attach: Default::default(), formats: vec![PictureFormat::Vt], have: None };
    for who in [&w.win_a, &browser] {
        w.a.says(who, &ClientMessage::TerminalAttach(ask.clone()));
    }
    let batch = effects(&mut w);
    let [LinkEffect::Send { messages, .. }] = &batch[..] else { panic!("one subscription for two viewers: {batch:?}") };
    let [ClientMessage::TerminalAttach(remote)] = &messages[..] else { panic!() };
    assert_eq!(remote.tab, TabId::here(1));
    assert_ne!(remote.attach, ask.attach);
    w.b.turn(Event::Said { link: w.b_link_for_a.unwrap(), bytes: write(&messages[0]) });
    let TerminalChange::Attached { stream, .. } = next(&mut w).unwrap() else { panic!() };
    let (win, page) = (w.win_a.link, browser.link);
    let (window, phone) = (attached(&mut w, win), attached(&mut w, page));
    for it in [&window, &phone] {
        assert_eq!((it.tab, &it.to), (tab, &TerminalTo::Attach(ask.attach)));
    }
    let (a, b) = (window.channel, phone.channel);
    assert_ne!(a, b);
    assert_ne!(window.run, phone.run);
    let snapshot = next(&mut w).unwrap_err();
    w.a.does(|cx| on_terminal_frame(cx, stream, &snapshot));
    for (link, local) in [(win, a), (page, b)] {
        assert!(matches!(Frame::split(&next_frame(&mut w,link),u32::MAX),Ok(Some((Frame::Snapshot{channel,..},_))) if channel==local));
    }
    let channel = stream.channel();
    let data = |offset| encoded(Frame::Data { channel, offset, bytes: b"abcdef" });
    let ack = |bytes| encoded(Frame::Credit { channel, bytes });
    w.a.does(|cx| on_terminal_frame(cx, stream, &data(0)));
    for (link, channel) in [(win, a), (page, b)] {
        assert_eq!(next_frame(&mut w, link), encoded(Frame::Data { channel, offset: 0, bytes: b"abcdef" }));
    }
    say(&mut w, win, b, OnChannel::Took(6));
    say(&mut w, win, a, OnChannel::Took(4));
    assert!(effects(&mut w).is_empty());
    say(&mut w, page, b, OnChannel::Took(2));
    assert_eq!(frames(&mut w, stream), [ack(2)]);
    // A replacement returns exactly the unread tail. Late credit pays off only the old local windows.
    w.a.does(|cx| on_terminal_frame(cx, stream, &snapshot));
    assert_eq!(frames(&mut w, stream), [ack(4)]);
    w.a.does(|cx| on_terminal_frame(cx, stream, &data(0)));
    for (link, channel, old) in [(win, a, 2), (page, b, 4)] {
        next_frame(&mut w, link);
        next_frame(&mut w, link);
        say(&mut w, link, channel, OnChannel::Took(old));
    }
    assert!(effects(&mut w).is_empty());
    let key = |by_user| OnChannel::Typed { by_user, offset: 0, bytes: b"key".to_vec() };
    say(&mut w, page, a, key(true));
    say(&mut w, win, a, key(true));
    say(&mut w, win, a, key(true));
    say(&mut w, page, b, key(false));
    assert_eq!(frames(&mut w, stream), [encoded(Frame::Data { channel, offset: 0, bytes: b"key" }), encoded(Frame::Report { channel, offset: 3, bytes: b"key" })]);
    w.a.does(|cx| on_terminal_frame(cx, stream, &ack(4)));
    assert_eq!(next_frame(&mut w, win), encoded(Frame::Credit { channel: a, bytes: 3 }));
    assert_eq!(next_frame(&mut w, page), encoded(Frame::Credit { channel: b, bytes: 1 }));
    say(&mut w, win, a, OnChannel::Took(6));
    w.a.leaves(&browser);
    assert_eq!(frames(&mut w, stream), [ack(6)]);
    w.a.does(|cx| on_terminal_frame(cx, stream, &ack(2)));
    assert!(w.a.takes(win).is_none());
    w.a.says(&w.win_a, &ClientMessage::TerminalDetach(TerminalDetach { tab }));
    let batch = effects(&mut w);
    assert!(matches!(&batch[..],[LinkEffect::Send{messages,..}] if matches!(&messages[..],[ClientMessage::TerminalDetach(it)] if it.tab==TabId::here(1))));
    assert!(!stream.is_current(w.a.model()));
}

fn request(tab: TabId) -> ClientMessage {
    ClientMessage::TerminalAttach(TerminalAttach { tab, attach: 3u32.into(), formats: vec![PictureFormat::Vt], have: None })
}

fn watching(w: &mut TwoCores, page: Option<&Someone>) -> (ChildKey, TerminalStream, TerminalAttached, Option<Channel>) {
    let child = shell(w, 1);
    let ask = request(TabId::on(w.id_b, 1));
    w.a.says(&w.win_a, &ask);
    if let Some(page) = page {
        w.a.says(page, &ask);
    }
    let batch = effects(w);
    let [LinkEffect::Send { messages, .. }] = &batch[..] else { panic!() };
    w.b.turn(Event::Said { link: w.b_link_for_a.unwrap(), bytes: write(&messages[0]) });
    let TerminalChange::Attached { stream, .. } = next(w).unwrap() else { panic!() };
    let win = w.win_a.link;
    let local = attached(w, win);
    let other = page.map(|page| attached(w, page.link).channel);
    let snapshot = next(w).unwrap_err();
    w.a.does(|cx| on_terminal_frame(cx, stream, &snapshot));
    next_frame(w, win);
    if let Some(page) = page {
        next_frame(w, page.link);
    }
    (child, stream, local, other)
}

fn feed(w: &mut TwoCores, stream: TerminalStream, frame: Frame<'_>) {
    w.a.does(|cx| on_terminal_frame(cx, stream, &encoded(frame)));
}

fn key(offset: u64) -> OnChannel {
    OnChannel::Typed { by_user: true, offset, bytes: b"k".to_vec() }
}

#[test]
fn viewer_reconnect_never_rewinds_uncredited_data() {
    let mut w = pair();
    let win = w.win_a.link;
    let (child, stream, local, _) = watching(&mut w, None);
    print(&mut w, child, b"abc");
    let bytes = next(&mut w).unwrap_err();
    w.a.does(|cx| on_terminal_frame(cx, stream, &bytes));
    assert_eq!(next_frame(&mut w, win), encoded(Frame::Data { channel: local.channel, offset: 0, bytes: b"abc" }));
    w.cut_a_to_b();
    let TerminalChange::Attached { stream: current, .. } = reconnect(&mut w) else { panic!() };
    let fresh = attached(&mut w, win);
    assert_eq!(fresh.to, TerminalTo::Channel(local.channel));
    assert_eq!(fresh.run, local.run);
    assert_eq!(fresh.output.get(), 3, "sent but uncredited bytes must not be replayed");
    say(&mut w, win, local.channel, OnChannel::Took(3));
    w.a.does(|cx| on_terminal_frame(cx, stream, &[]));
    assert!(current.is_current(w.a.model()));
    assert!(effects(&mut w).is_empty());
    print(&mut w, child, b"d");
    let bytes = next(&mut w).unwrap_err();
    w.a.does(|cx| on_terminal_frame(cx, current, &bytes));
    assert_eq!(next_frame(&mut w, win), encoded(Frame::Data { channel: fresh.channel, offset: 3, bytes: b"d" }));
    w.a.does(|cx| on_terminal_frame(cx, current, &[]));
    assert!(w.a.reads(win).iter().any(|m| matches!(m,CoreMessage::TerminalGone(it) if it.to==TerminalTo::Channel(fresh.channel))));
    assert!(!current.is_current(w.a.model()));
}

#[test]
fn viewer_join_replays_the_picture_and_marks_without_touching_the_writer() {
    let mut w = pair();
    let win = w.win_a.link;
    let browser = w.a.browser();
    let hub = w.a.pairs(crate::engine::testing::a_machine()).unwrap();
    let tab = TabId::on(w.id_b, 1);
    w.a.says(&hub, &request(tab));
    assert!(w.a.reads(hub.link).iter().any(|m| matches!(m,CoreMessage::TerminalGone(gone) if gone.tab==tab)));
    assert!(effects(&mut w).is_empty());
    let (_, stream, local, _) = watching(&mut w, None);
    let tail = |channel| [Frame::Resize { channel, offset: 0, grid: GRID }, Frame::Scroll { channel, offset: 0 }, Frame::Data { channel, offset: 0, bytes: b"abc" }];
    for frame in tail(stream.channel()) {
        feed(&mut w, stream, frame);
        next_frame(&mut w, win);
    }
    w.a.says(&browser, &request(tab));
    assert!(stream.is_current(w.a.model()), "reading must not end the writer's attachment");
    say(&mut w, win, local.channel, key(0));
    let out = frames(&mut w, stream);
    assert_eq!(out, [encoded(Frame::Data { channel: stream.channel(), offset: 0, bytes: b"k" })]);
    let it = attached(&mut w, browser.link);
    assert!(matches!(Frame::split(&next_frame(&mut w, browser.link), u32::MAX), Ok(Some((Frame::Snapshot { offset: 0, .. }, _)))));
    for frame in tail(it.channel) {
        assert_eq!(next_frame(&mut w, browser.link), encoded(frame));
    }
    feed(&mut w, stream, Frame::Credit { channel: stream.channel(), bytes: 1 });
    assert_eq!(next_frame(&mut w, win), encoded(Frame::Credit { channel: local.channel, bytes: 1 }));
    assert!(w.a.takes(win).is_none());
}

#[test]
fn viewer_paste_refusal_rotates_after_the_accepted_prefix_and_recovers() {
    let mut w = pair();
    let win = w.win_a.link;
    let (_, stream, local, _) = watching(&mut w, None);
    for n in 0..4 {
        say(&mut w, win, local.channel, OnChannel::Typed { by_user: true, offset: n * 65536, bytes: vec![0; 65536] });
    }
    let full = u64::from(TERMINAL_CREDIT_MAX);
    say(&mut w, win, local.channel, key(full));
    say(&mut w, win, local.channel, key(full + 1));
    assert_eq!(frames(&mut w, stream).len(), 4);
    assert!(!w.a.reads(win).iter().any(|m| matches!(m, CoreMessage::TerminalAttached(_))));
    feed(&mut w, stream, Frame::Credit { channel: stream.channel(), bytes: TERMINAL_CREDIT_MAX });
    let fresh = attached(&mut w, win);
    assert_eq!((fresh.run, fresh.to, fresh.input.get(), fresh.refused.get()), (local.run, TerminalTo::Channel(local.channel), full, 1));
    say(&mut w, win, local.channel, key(full));
    say(&mut w, win, fresh.channel, key(full));
    assert_eq!(frames(&mut w, stream), [encoded(Frame::Data { channel: stream.channel(), offset: full, bytes: b"k" })]);
}

#[test]
fn viewer_stalled_full_window_does_not_pin_the_other_and_recovers() {
    let mut w = pair();
    let win = w.win_a.link;
    let browser = w.a.browser();
    let (_, stream, local, other) = watching(&mut w, Some(&browser));
    let channel = stream.channel();
    for i in 0..4 {
        feed(&mut w, stream, Frame::Data { channel, offset: i * 65536, bytes: &[0; 65536] });
        next_frame(&mut w, win);
        next_frame(&mut w, browser.link);
    }
    assert!(effects(&mut w).is_empty());
    say(&mut w, win, local.channel, OnChannel::Took(TERMINAL_CREDIT_MAX));
    assert_eq!(frames(&mut w, stream), [encoded(Frame::Credit { channel, bytes: TERMINAL_CREDIT_MAX })]);
    let b = other.unwrap();
    say(&mut w, browser.link, b, OnChannel::Took(TERMINAL_CREDIT_MAX));
    assert!(effects(&mut w).is_empty());
    assert!(matches!(Frame::split(&next_frame(&mut w, browser.link), u32::MAX), Ok(Some((Frame::Snapshot { .. }, _)))));
    for i in 0..4 {
        assert_eq!(next_frame(&mut w, browser.link), encoded(Frame::Data { channel: b, offset: i * 65536, bytes: &[0; 65536] }));
    }
    say(&mut w, browser.link, b, OnChannel::Took(TERMINAL_CREDIT_MAX));
    assert!(effects(&mut w).is_empty());
}

#[test]
fn viewer_only_the_keyboard_owner_resizes_and_focus_is_shared() {
    let mut w = pair();
    let win = w.win_a.link;
    let browser = w.a.browser();
    let (_, stream, local, other) = watching(&mut w, Some(&browser));
    let channel = stream.channel();
    let b = other.unwrap();
    let small = Grid { cols: 40, ..GRID };
    say(&mut w, win, local.channel, OnChannel::Fits(GRID));
    say(&mut w, win, local.channel, OnChannel::Focus(true));
    assert_eq!(frames(&mut w, stream), [encoded(Frame::Resize { channel, grid: GRID, offset: 0 }), encoded(Frame::Focus { channel, gained: true })]);
    say(&mut w, browser.link, b, OnChannel::Fits(small));
    say(&mut w, browser.link, b, OnChannel::Focus(false));
    assert!(effects(&mut w).is_empty(), "a passive viewer must not resize or blur the terminal");
    say(&mut w, browser.link, b, OnChannel::Typed { by_user: false, offset: 0, bytes: b"r".to_vec() });
    say(&mut w, browser.link, b, key(1));
    assert_eq!(
        frames(&mut w, stream),
        [encoded(Frame::Report { channel, offset: 0, bytes: b"r" }), encoded(Frame::Resize { channel, grid: small, offset: 0 }), encoded(Frame::Data { channel, offset: 1, bytes: b"k" })]
    );
    w.a.leaves(&w.win_a);
    assert_eq!(frames(&mut w, stream), [encoded(Frame::Focus { channel, gained: false })]);
}

#[test]
fn viewer_cache_miss_refreshes_once_with_the_same_run_and_pending_typing() {
    let mut w = pair();
    let browser = w.a.browser();
    let win = w.win_a.link;
    let (_, stream, local, _) = watching(&mut w, None);
    for n in 0..5 {
        feed(&mut w, stream, Frame::Data { channel: stream.channel(), offset: n * 65536, bytes: &[0; 65536] });
        next_frame(&mut w, win);
        say(&mut w, win, local.channel, OnChannel::Took(65536));
        assert_eq!(frames(&mut w, stream), [encoded(Frame::Credit { channel: stream.channel(), bytes: 65536 })]);
    }
    say(&mut w, win, local.channel, key(0));
    w.a.says(&browser, &request(stream.tab()));
    let batch = effects(&mut w);
    let [LinkEffect::Send { messages, .. }] = &batch[..] else { panic!("one refresh even with input in flight: {batch:?}") };
    let [ClientMessage::TerminalAttach(it)] = &messages[..] else { panic!() };
    assert_eq!(it.have.as_ref().unwrap().offset, deckhand_protocol::number::Count::MAX);
    say(&mut w, win, local.channel, key(1));
    w.b.turn(Event::Said { link: w.b_link_for_a.unwrap(), bytes: write(&messages[0]) });
    let TerminalChange::Attached { stream: current, dropped: None, .. } = next(&mut w).unwrap() else { panic!() };
    let keys = frames(&mut w, current);
    assert_eq!(keys, [0, 1].map(|offset| encoded(Frame::Data { channel: current.channel(), offset, bytes: b"k" })));
    assert!(w.a.takes(win).is_none(), "same run and channel for the existing viewer");
    let snapshot = next(&mut w).unwrap_err();
    w.a.does(|cx| on_terminal_frame(cx, current, &snapshot));
    let page = attached(&mut w, browser.link);
    for (link, local) in [(win, local.channel), (browser.link, page.channel)] {
        assert!(matches!(Frame::split(&next_frame(&mut w,link),u32::MAX),Ok(Some((Frame::Snapshot{channel,..},_))) if channel==local));
    }
    assert!(effects(&mut w).is_empty());
}

#[test]
fn viewer_disable_revokes_channels_and_pending_input() {
    let mut w = pair();
    let win = w.win_a.link;
    let (_, stream, local, _) = watching(&mut w, None);
    say(&mut w, win, local.channel, key(0));
    w.a.tries(|cx| crate::machines::set_machine_enabled(cx, w.id_b, false)).unwrap();
    assert!(w.a.reads(win).iter().any(|m| matches!(m,CoreMessage::TerminalGone(it) if it.to==TerminalTo::Channel(local.channel))));
    assert!(effects(&mut w).is_empty());
    assert!(!stream.is_current(w.a.model()));
    say(&mut w, win, local.channel, key(1));
    assert!(effects(&mut w).is_empty());
}

#[test]
fn viewer_peer_refusal_revokes_the_frozen_picture() {
    let mut w = pair();
    let win = w.win_a.link;
    let (_, stream, local, _) = watching(&mut w, None);
    w.a.does(|cx| assert!(crate::machines::on_disconnect(cx, w.id_b, stream.generation(), MachineState::Refused, None, None)));
    assert!(w.a.reads(win).iter().any(|m| matches!(m,CoreMessage::TerminalGone(it) if it.to==TerminalTo::Channel(local.channel))));
    assert!(effects(&mut w).is_empty());
}

#[test]
fn viewer_reopens_only_the_broken_stream_at_the_retained_head() {
    let mut w = pair();
    let win = w.win_a.link;
    let (child, old, local, _) = watching(&mut w, None);
    print(&mut w, child, b"abc");
    let bytes = next(&mut w).unwrap_err();
    w.a.does(|cx| on_terminal_frame(cx, old, &bytes));
    next_frame(&mut w, win);
    say(&mut w, win, local.channel, key(0));
    let ask = w.a.tries(|cx| open_terminal(cx, old.tab())).unwrap();
    let have = ask.have.clone().unwrap();
    assert_eq!(have.offset.get(), 3);
    assert!(effects(&mut w).is_empty());
    w.b.turn(Event::Said { link: w.b_link_for_a.unwrap(), bytes: write(&ClientMessage::TerminalAttach(ask)) });
    let TerminalChange::Attached { stream, dropped: None, .. } = next(&mut w).unwrap() else { panic!() };
    assert_eq!(frames(&mut w, stream), [encoded(Frame::Data { channel: stream.channel(), offset: 0, bytes: b"k" })]);
    assert!(w.a.takes(win).is_none());
    feed(&mut w, old, Frame::Credit { channel: old.channel(), bytes: 1 });
    feed(&mut w, stream, Frame::Data { channel: stream.channel(), offset: 3, bytes: b"d" });
    assert_eq!(next_frame(&mut w, win), encoded(Frame::Data { channel: local.channel, offset: 3, bytes: b"d" }));
    // A same-run peer channel change names its own sent head, even while our viewer owes four bytes.
    let reply = TerminalAttached {
        tab: TabId::here(1),
        to: TerminalTo::Channel(stream.channel()),
        channel: Channel::new(100).unwrap(),
        run: have.run,
        output: 4u32.into(),
        input: 1u32.into(),
        refused: have.refused,
        takes: true,
        grid: GRID,
    };
    let msg = CoreMessage::TerminalAttached(reply);
    let changed = w.a.tries(|cx| on_core_message(cx, w.id_b, stream.generation(), msg, 200).map_err(|err| err.0)).unwrap();
    let Some(TerminalChange::Attached { stream: new, .. }) = changed.terminal else { panic!() };
    assert_eq!(next_frame(&mut w, win), encoded(Frame::Credit { channel: local.channel, bytes: 1 }));
    feed(&mut w, new, Frame::Data { channel: new.channel(), offset: 4, bytes: b"e" });
    assert_eq!(next_frame(&mut w, win), encoded(Frame::Data { channel: local.channel, offset: 4, bytes: b"e" }));
    say(&mut w, win, local.channel, OnChannel::Took(4));
    assert!(effects(&mut w).is_empty());
    say(&mut w, win, local.channel, OnChannel::Took(1));
    assert_eq!(frames(&mut w, new), [encoded(Frame::Credit { channel: new.channel(), bytes: 1 })]);
}
