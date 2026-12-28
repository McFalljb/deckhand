//! The real serve loop, worker pool, socket links and engine. Only the holder is synthetic.
use deckhand_core::{
    engine::{
        Core, Event, HOLDER_NEEDS, Setup,
        io::{BeganWith, FromHolder, Holder, Mark, Peer, ProcessId, Signed},
    },
    model::place::Place,
    terminal,
};
use deckhand_files::{credentials::Places, system::Trash};
use deckhand_holder_wire::{
    ChildKey, Moment,
    launch::{Kind, Size},
    message::ToCore,
    record::{ChildRecord, Input, InputState, Process, Program},
};
use deckhand_os::{machine, places, wake};
use deckhand_protocol::{
    caller::Caller,
    command::{
        CommandArgs,
        desk::{ConfirmAccept, FolderProject, ListenAt, NewProject, ProjectAdd, WebDevices, WebPair, WebSetAccess, WebSetListen},
        files::{DocAtPath, DocImage, DocOpen, DocTarget},
    },
    frame::Frame,
    hello::{BrowserHello, Client, ClientRun, Hello, WindowHello, write_hello},
    id::{ClientId, RequestId, StoreEpoch, TabId},
    image::ImageRoute,
    limits::FRAME_BYTES_MAX,
    message::{ClientMessage, CoreMessage, FromCore, PictureFormat, Ping, Request, Said, TerminalAttach, ViewSubscribe, read_core, write},
    number::Count,
    text::{FileArg, Line, Secret, SocketAddress},
    version::PROTOCOL,
    view::{OneView, Selector, ViewName},
};
use deckhand_serve::{
    io::{HolderLink, World, logs::Logs, store::Store, watch::Eyes, workers::Workers},
    link::{self, Around, ByteStream, Links},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::net::UnixStream,
    path::Path,
    sync::mpsc,
    thread,
    time::Duration,
};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket, client::IntoClientRequest};

const WAIT: Duration = Duration::from_secs(5);
struct NoHolder;
impl Holder for NoHolder {
    fn tell_holder(&mut self, _: Vec<u8>) {}
    fn has_room(&self) -> bool {
        true
    }
}
impl HolderLink for NoHolder {
    fn stored(&mut self, _: Mark) {}
}

struct Server(mpsc::Sender<()>, wake::Waker, Option<thread::JoinHandle<()>>);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.send(());
        self.1.wake();
        self.2.take().unwrap().join().unwrap();
    }
}
fn hello(client: Client, run: u64) -> Vec<u8> {
    write_hello(&Hello { protocol: PROTOCOL, client, version: None, run: Some(ClientRun { id: ClientId(run), received: Count::default() }) })
}
fn start(root: &Path) -> (Server, Window) {
    let (ready, started) = mpsc::sync_channel(1);
    let (stop, ends) = mpsc::channel();
    let root = root.canonicalize().unwrap();
    let token = Secret::new("test-window");
    let window = deckhand_core::engine::tokens::hash(&token);
    let join = thread::spawn(move || {
        let links = Links::new().unwrap();
        let data = root.join("data");
        places::Cores::of(&data).make().unwrap();
        places::close_to_others(&data).unwrap();
        let workers = Workers::new(Places { home: Some(root.clone()), data: data.clone(), ..Places::default() }, Trash::Folder(root.join("Trash")), links.waker());
        let eyes = Eyes::new(links.waker(), |_| {});
        let world = World { store: Store::of(&data), found: None, workers: workers.clone(), logs: Logs::new(&data, &root), eyes: eyes.clone(), bus: links.clone(), holder: NoHolder };
        let place = |p: &Path| Place::new(p.to_str().unwrap()).unwrap();
        let setup = Setup {
            home: place(&root),
            data: place(&data),
            socket: place(&root.join("test.sock")),
            home_said: None,
            name: Line::cleaned("desk"),
            os: Line::cleaned("linux"),
            arch: Line::cleaned("x86_64"),
            version: None,
            managed: false,
            runs_without_login: false,
            window,
            large_view: FRAME_BYTES_MAX as usize,
            holder_needs: HOLDER_NEEDS,
            began_with: BeganWith::default(),
            installed: None,
            integrations: None,
            failed_version: None,
            is_tried: false,
            gives_way: false,
            temporary: vec![],
            boot: "test".into(),
        };
        let mut core = Core::start(Box::new(world), setup, &deckhand_core::ALL).unwrap();
        let key = ChildKey::new(1).unwrap();
        core.try_unit(|cx| {
            terminal::starts_with(cx, key, None);
            terminal::shows(cx, TabId::here(1), Some(key), false);
            Ok(())
        })
        .unwrap()
        .unwrap();
        let record = ChildRecord {
            label: "shell".into(),
            process: Process::Running,
            program: Some(Program { pid: 101, born: 1, file: None }),
            input: Input { state: InputState::Open, accepted: 0, written: 0 },
            output_base: 0,
            told: 0,
            errors_end: 0,
            age_ms: 0,
            size: Some(Size { columns: 80, rows: 24, width: 640, height: 384 }),
            adopted: false,
        };
        let mut frame = vec![];
        ToCore::Child { key, kind: Kind::Terminal, record }.put(&mut frame).unwrap();
        core.turn(Event::Holder(FromHolder::Said(frame))).unwrap();
        ready.send((links.waker(), links.door())).unwrap();
        let (jobs, watch) = (workers.clone(), eyes.clone());
        let mut around = Around {
            now: || Moment(machine::awake()),
            ended: Box::new(move || jobs.take().or_else(|| watch.take())),
            is_told_to_end: Box::new(move || ends.try_recv().is_ok()),
            gives_way: None,
            holder: None,
            machines: None,
            edge: None,
        };
        link::live(&mut core, &links, &mut around).unwrap();
        assert!(workers.end(WAIT) && eyes.end(WAIT));
    });
    let (waker, door) = started.recv_timeout(WAIT).unwrap();
    let server = Server(stop, waker, Some(join));
    let (mut here, there) = UnixStream::pair().unwrap();
    here.set_read_timeout(Some(WAIT)).unwrap();
    assert!(door.open(ByteStream::socket(there.into()).unwrap(), Peer::Program { line: vec![ProcessId { pid: std::process::id(), started: 1 }], ours: Some(Signed { version: None }) }));
    here.write_all(&hello(Client::Window(WindowHello { token }), 1)).unwrap();
    here.write_all(b"\n").unwrap();
    let mut window = Window { socket: BufReader::new(here), epoch: StoreEpoch(0), seq: 0 };
    let CoreMessage::Welcome(welcome) = window.next() else { panic!("window rejected") };
    window.epoch = welcome.store_epoch;
    (server, window)
}
struct Window {
    socket: BufReader<UnixStream>,
    epoch: StoreEpoch,
    seq: u64,
}
impl Window {
    fn next(&mut self) -> CoreMessage {
        let mut line = vec![];
        self.socket.read_until(b'\n', &mut line).unwrap();
        let FromCore::Message(message) = read_core(&line).unwrap() else { panic!("unknown message") };
        message
    }
    fn send(&mut self, command: impl CommandArgs) -> RequestId {
        self.seq += 1;
        let id = RequestId { epoch: self.epoch, client: 1, seq: self.seq.into() };
        let mut msg = write(&ClientMessage::Command(Request { id, command: command.into() }));
        msg.push(b'\n');
        self.socket.get_mut().write_all(&msg).unwrap();
        id
    }
    fn ask<C: CommandArgs>(&mut self, command: C) -> C::Reply {
        let id = self.send(command);
        loop {
            match self.next() {
                CoreMessage::Result(r) if r.id == id => match r.result {
                    Said::Final(f) => return f.answer.read::<C>().unwrap(),
                    Said::NeedsConfirmation(n) => {
                        self.send(ConfirmAccept { ask: n.ask, token: n.token.unwrap() });
                    }
                    _ => (),
                },
                CoreMessage::Finished(f) if f.id == id => return f.answer.read::<C>().unwrap(),
                _ => (),
            }
        }
    }
    fn listen(&mut self) -> SocketAddr {
        // SocketAddress rejects zero. Ask the kernel for an ephemeral loopback port before selecting it.
        let addr = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        self.ask(WebSetListen { at: ListenAt::Address(SocketAddress::new(addr.to_string()).unwrap()) });
        addr
    }
}
fn connect(addr: SocketAddr) -> TcpStream {
    let socket = TcpStream::connect_timeout(&addr, WAIT).unwrap();
    socket.set_read_timeout(Some(WAIT)).unwrap();
    socket.set_write_timeout(Some(WAIT)).unwrap();
    socket
}
fn http(addr: SocketAddr, method: &str, path: &str, extra: &str, body: &str, status: u16) -> (String, Vec<u8>) {
    let mut socket = connect(addr);
    write!(socket, "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\n{extra}\r\n{body}", body.len()).unwrap();
    let mut all = vec![];
    socket.read_to_end(&mut all).unwrap();
    let split = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = std::str::from_utf8(&all[..split]).unwrap();
    assert_eq!(head.split_whitespace().nth(1).unwrap().parse::<u16>().unwrap(), status, "{method} {path}");
    for guard in ["Content-Security-Policy:", "X-Content-Type-Options: nosniff", "X-Frame-Options: DENY", "Referrer-Policy: no-referrer"] {
        assert!(head.contains(guard));
    }
    assert!(!head.contains("Access-Control-Allow-Origin"));
    (head.into(), all[split + 4..].into())
}
fn header<'a>(head: &'a str, name: &str) -> &'a str {
    head.lines().find_map(|l| l.strip_prefix(name)).unwrap()
}
fn pair(addr: SocketAddr, win: &mut Window) -> (String, String) {
    let code = win.ask(WebPair {}).code;
    let body = json!({"code":code.reveal(),"name":"phone"}).to_string();
    http(addr, "POST", "/api/pair", "Origin: https://other.invalid\r\n", &body, 403);
    let headers = format!("Origin: http://{addr}\r\n");
    let (head, result) = http(addr, "POST", "/api/pair", &headers, &body, 200);
    http(addr, "POST", "/api/pair", &headers, &body, 403);
    let cookie = header(&head, "Set-Cookie: ");
    assert!(cookie.contains("HttpOnly; SameSite=Strict; Path=/"));
    let key = serde_json::from_slice::<Value>(&result).unwrap()["key"].as_str().unwrap().to_owned();
    (cookie.split(';').next().unwrap().into(), key)
}
fn binary(frame: Frame<'_>) -> Message {
    let mut bytes = vec![];
    frame.write(&mut bytes);
    Message::binary(bytes)
}
type Ws = WebSocket<TcpStream>;
fn upgrade(addr: SocketAddr, cookie: &str) -> Ws {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request.headers_mut().insert("origin", format!("http://{addr}").parse().unwrap());
    request.headers_mut().insert("cookie", cookie.parse().unwrap());
    let (ws, response) = tungstenite::client(request, connect(addr)).unwrap();
    assert!(response.headers().contains_key("content-security-policy"));
    ws
}
fn browser_hello(ws: &mut Ws, key: &str, run: u64) {
    let msg = hello(Client::Browser(BrowserHello { key: Secret::new(key) }), run);
    ws.send(binary(Frame::Message(&msg))).unwrap();
}
fn ws(addr: SocketAddr, cookie: &str, key: &str, run: u64) -> Ws {
    let mut ws = upgrade(addr, cookie);
    browser_hello(&mut ws, key, run);
    ws
}
fn tell(ws: &mut Ws, msg: ClientMessage) {
    ws.send(binary(Frame::Message(&write(&msg)))).unwrap();
}
fn frame(ws: &mut Ws) -> Vec<u8> {
    let Message::Binary(bytes) = ws.read().unwrap() else { panic!("expected a binary frame") };
    assert_eq!(Frame::split(&bytes, FRAME_BYTES_MAX).unwrap().unwrap().1, bytes.len());
    bytes.to_vec()
}
fn next(ws: &mut Ws) -> CoreMessage {
    let bytes = frame(ws);
    let Frame::Message(msg) = Frame::split(&bytes, FRAME_BYTES_MAX).unwrap().unwrap().0 else { panic!("expected a message") };
    let FromCore::Message(msg) = read_core(msg).unwrap() else { panic!("unknown message") };
    msg
}

#[test]
fn switched_off_between_upgrade_and_hello_keeps_pairing() {
    let root = tempfile::tempdir().unwrap();
    let (_server, mut win) = start(root.path());
    let addr = win.listen();
    win.ask(WebSetAccess { on: true });
    let (cookie, key) = pair(addr, &mut win);
    let mut page = upgrade(addr, &cookie);
    win.ask(WebSetAccess { on: false });
    browser_hello(&mut page, &key, 2);
    assert!(matches!(next(&mut page), CoreMessage::Refused(why) if why.protocol == PROTOCOL && why.refusal.code() == deckhand_protocol::error::ErrorCode::SwitchedOff));
    let Message::Close(close) = page.read().unwrap() else { panic!("expected close after refusal") };
    assert!(close.is_none_or(|frame| u16::from(frame.code) != 4401));
}

#[test]
fn guard_pairing_and_live_rebind_keep_devices_not_old_links() {
    let root = tempfile::tempdir().unwrap();
    let (_server, mut win) = start(root.path());
    let addr = win.listen();
    assert!(TcpStream::connect(addr).is_err());
    win.ask(WebSetAccess { on: true });
    let (cookie, key) = pair(addr, &mut win);
    let (head, _) = http(addr, "GET", "/", "", "", 200);
    http(addr, "GET", "/", &format!("If-None-Match: {}\r\n", header(&head, "ETag: ")), "", 304);
    for path in ["/assets/../index.html", "/assets/.private", "/assets/%2e%2e/index.html", "/assets/sw.js.gz"] {
        http(addr, "GET", path, "", "", 404);
    }
    for extra in ["Host: x\r\n", "Transfer-Encoding: chunked\r\n", "Cookie: a\r\nCookie: b\r\n", "X-Deckhand-Key: a\r\nX-Deckhand-Key: b\r\n"] {
        http(addr, "GET", "/", extra, "", 400);
    }
    http(addr, "GET", "/api/whoami", "Cookie: deckhand_web=bad\r\n", "", 401);
    let headers = format!("Cookie: {cookie}\r\n");
    http(addr, "GET", "/api/whoami", &headers, "", 200);
    http(addr, "POST", "/api/unpair", &format!("{headers}Origin: http://{addr}\r\nX-Deckhand-Key: wrong\r\n"), "", 403);
    http(addr, "GET", "/api/push/config", &headers, "", 403);
    http(addr, "GET", "/api/push/config", &format!("{headers}X-Deckhand-Key: {key}\r\n"), "", 200);
    let mut wrong = ws(addr, &cookie, "wrong", 2);
    assert!(matches!(next(&mut wrong), CoreMessage::Refused(why) if why.protocol == PROTOCOL && why.refusal.code() == deckhand_protocol::error::ErrorCode::NotAccepting));
    assert!(matches!(wrong.read(), Ok(Message::Close(Some(close))) if u16::from(close.code) == 4401));
    let mut first = ws(addr, &cookie, &key, 2);
    assert!(matches!(next(&mut first), CoreMessage::Welcome(_)));
    let rebound = win.listen();
    assert!(matches!(next(&mut first), CoreMessage::Refused(why) if why.refusal.code() == deckhand_protocol::error::ErrorCode::Interrupted));
    assert!(TcpStream::connect(addr).is_err());
    let mut second = ws(rebound, &cookie, &key, 2);
    assert!(matches!(next(&mut second), CoreMessage::Welcome(_)));
    win.ask(WebSetAccess { on: false });
    assert!(matches!(next(&mut second), CoreMessage::Refused(why) if why.refusal.code() == deckhand_protocol::error::ErrorCode::SwitchedOff));
    assert!(TcpStream::connect(rebound).is_err());
    win.ask(WebSetAccess { on: true });
    http(rebound, "GET", "/api/whoami", &headers, "", 200);
    http(rebound, "POST", "/api/unpair", &format!("{headers}Origin: http://{rebound}\r\nX-Deckhand-Key: {key}\r\n"), "", 200);
    http(rebound, "GET", "/api/whoami", &headers, "", 401);
}

#[test]
fn browser_commands_images_views_and_terminal_channels_are_real_engine_frames() {
    let root = tempfile::tempdir().unwrap();
    let (_server, mut win) = start(root.path());
    let addr = win.listen();
    win.ask(WebSetAccess { on: true });
    let (cookie, key) = pair(addr, &mut win);
    let project = root.path().canonicalize().unwrap().join("site");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("doc.md"), "![alt](pic.bin)").unwrap();
    let gif = b"GIF89ahello";
    fs::write(project.join("pic.bin"), gif).unwrap();
    win.ask(ProjectAdd { what: NewProject::Folder(FolderProject { folder: FileArg::new(project.to_str().unwrap()).unwrap(), machine: None }) });
    let target = DocTarget::Path(DocAtPath { path: FileArg::new(project.join("doc.md").to_str().unwrap()).unwrap() });
    let doc = win.ask(DocOpen { target, attach: Some(true), interactive: None }).doc;
    let route = ImageRoute { doc, source: "pic.bin".into() };
    let headers = format!("Cookie: {cookie}\r\n");
    http(addr, "GET", &route.target(), "", "", 401);
    http(addr, "GET", &route.target(), &format!("{headers}Sec-Fetch-Site: cross-site\r\n"), "", 403);
    let (head, data) = http(addr, "GET", &route.target(), &headers, "", 200);
    assert!(head.contains("Content-Type: image/gif") && head.contains("Cache-Control: no-store"));
    assert_eq!(data, gif);
    http(addr, "GET", &ImageRoute { doc, source: "none.png".into() }.target(), &headers, "", 404);
    let mut page = ws(addr, &cookie, &key, 2);
    let CoreMessage::Welcome(welcome) = next(&mut page) else { panic!("welcome") };
    assert!(matches!(welcome.caller, Caller::UserInBrowser { .. }));
    assert_eq!(win.ask(WebDevices {}).devices[0].connected, Some(true));
    tell(&mut page, ClientMessage::Ping(Ping { n: Count::default() }));
    assert!(matches!(next(&mut page), CoreMessage::Pong(_)));
    let id = RequestId { epoch: welcome.store_epoch, client: 2, seq: 1u64.into() };
    tell(&mut page, ClientMessage::Command(Request { id, command: DocImage { doc, source: route.source }.into() }));
    let image = loop {
        match next(&mut page) {
            CoreMessage::Result(r) if r.id == id => {
                if let Said::Final(f) = r.result {
                    break f.answer.read::<DocImage>().unwrap();
                }
            }
            CoreMessage::Finished(f) if f.id == id => break f.answer.read::<DocImage>().unwrap(),
            _ => (),
        }
    };
    let channel = image.image.channel;
    assert!(matches!(Frame::split(&frame(&mut page),FRAME_BYTES_MAX).unwrap().unwrap().0,Frame::Data{channel:c,bytes,..} if c==channel && bytes==gif));
    assert!(matches!(Frame::split(&frame(&mut page),FRAME_BYTES_MAX).unwrap().unwrap().0,Frame::Close{channel:c} if c==channel));
    tell(&mut page, ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::View(OneView { view: ViewName::Settings })] }));
    assert!(matches!(next(&mut page), CoreMessage::ViewFull(_)));
    tell(&mut page, ClientMessage::TerminalAttach(TerminalAttach { tab: TabId::here(1), attach: Count::new(1).unwrap(), formats: vec![PictureFormat::Vt], have: None }));
    let CoreMessage::TerminalAttached(terminal) = next(&mut page) else { panic!("terminal") };
    assert!(matches!(Frame::split(&frame(&mut page),FRAME_BYTES_MAX).unwrap().unwrap().0,Frame::Snapshot{channel,..} if channel==terminal.channel));
    page.send(binary(Frame::Data { channel: terminal.channel, offset: 0, bytes: b"key" })).unwrap();
    assert!(matches!(Frame::split(&frame(&mut page),FRAME_BYTES_MAX).unwrap().unwrap().0,Frame::Credit{channel,bytes:3} if channel==terminal.channel));
    page.send(Message::text("not a frame")).unwrap();
    assert!(page.read().is_err());
}

#[test]
fn full_relays_leave_http_available_and_unpair_closes_every_link() {
    let root = tempfile::tempdir().unwrap();
    let (_server, mut win) = start(root.path());
    let addr = win.listen();
    win.ask(WebSetAccess { on: true });
    let (cookie, key) = pair(addr, &mut win);
    let upgrade = format!("Origin: http://{addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n");
    http(addr, "GET", "/ws", &upgrade, "", 401);
    let mut links: Vec<_> = (2..34)
        .map(|run| {
            let mut page = ws(addr, &cookie, &key, run);
            assert!(matches!(next(&mut page), CoreMessage::Welcome(_)));
            page
        })
        .collect();
    http(addr, "GET", "/ws", &format!("{upgrade}Cookie: {cookie}\r\n"), "", 503);
    http(addr, "POST", "/api/unpair", &format!("Cookie: {cookie}\r\nOrigin: http://{addr}\r\nX-Deckhand-Key: {key}\r\n"), "", 200);
    for page in &mut links {
        assert!(matches!(next(page), CoreMessage::Refused(why) if why.refusal.code() == deckhand_protocol::error::ErrorCode::NotAccepting));
    }
}
