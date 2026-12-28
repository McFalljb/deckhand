//! The network thread owns sockets, not policy. Each binding gets a fresh, bounded channel to the
//! writer. A request from a retired listener can never be answered by the next one.

mod api;
mod assets;
mod http;
mod relay;

use deckhand_core::{
    engine::{Broken, Core, io::Peer},
    model::place::Words,
    web,
};
use deckhand_os::wake::Waker;
use deckhand_protocol::{
    command::CommandName,
    error::{ErrorCode, Liftable, Refusal},
    policy::{Lift, SettingRef, SwitchSetting},
    text::{Line, Secret},
};
use std::{
    io,
    net::TcpListener,
    sync::{Arc, Mutex},
    task::Poll,
    thread,
    time::Duration,
};
use tokio::{
    sync::{Semaphore, mpsc, oneshot, watch},
    task::JoinSet,
    time::{Instant, timeout},
};

use self::{
    api::{Action, Query},
    http::Reply,
};
use crate::link::Links;

const CONNECTIONS: usize = 64;
const RELAYS: usize = 32;

#[derive(Clone)]
struct Bridge {
    to_core: mpsc::Sender<Query>,
    waker: Waker,
    stop: watch::Receiver<Option<Refusal>>,
}
impl Bridge {
    async fn ask(&self, cookie: Secret, action: Action) -> Reply {
        let connecting = matches!(action, Action::Connect { .. });
        let (answer, receive) = oneshot::channel();
        if self.to_core.try_send(Query { cookie, action, answer }).is_ok() {
            self.waker.wake();
            if let Ok(Ok(reply)) = timeout(http::WAIT, receive).await {
                return reply;
            }
        }
        // A busy writer isn't a Web shutdown. Only a retired listener can report one here.
        Reply::status(if connecting && self.stop.borrow().is_none() { 500 } else { 503 })
    }
}

#[derive(Default)]
pub(crate) struct Runner {
    address: Option<String>,
    live: Option<Live>,
}
type Listener = Arc<Mutex<Option<tokio::net::TcpListener>>>;
struct Live {
    listener: Listener,
    requests: mpsc::Receiver<Query>,
    stop: watch::Sender<Option<Refusal>>,
    thread: thread::JoinHandle<()>,
}

fn switched_off() -> Refusal {
    let setting = SettingRef::Switch(SwitchSetting { command: CommandName::WebSetAccess });
    Refusal::liftable(Liftable::SwitchedOff, "Web access was turned off.", Lift { setting, also: vec![], capability: None })
}

impl Runner {
    pub(crate) fn sync(&mut self, core: &mut Core, links: &Links) -> Result<(), Broken> {
        let address = web::is_on(core.model()).then(|| web::effective_listen_address(core.model()));
        if self.address != address {
            self.address.clone_from(&address);
            if let Some(live) = self.live.take() {
                // NotAccepting would instruct the page to erase the pairing.
                let why = if address.is_some() { Refusal::new(ErrorCode::Interrupted, "The Web access address changed.") } else { switched_off() };
                live.stop(why.clone());
                // The old links may have bytes buffered in the engine even after their sockets close.
                let _ = core.try_unit(|cx| {
                    let old: Vec<_> = cx.model.engine.links().filter(|(_, link)| matches!(link.peer, Peer::Browser { .. })).map(|(id, _)| *id).collect();
                    for link in old {
                        cx.end_link(link, why.clone());
                    }
                    Ok(())
                })?;
            }
            if let Some(address) = address {
                let problem = match Live::start(&address, links.waker()) {
                    Ok(live) => {
                        self.live = Some(live);
                        None
                    }
                    Err(why) => Some(Words::new(&format!("Could not listen for browsers: {why}"))),
                };
                let _ = core.try_unit(|cx| {
                    web::report_listener(cx, problem.is_none(), problem.is_none().then(|| Line::cleaned(&address)), problem);
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    pub(crate) fn poll(&mut self, core: &mut Core, links: &Links) -> Result<bool, Broken> {
        self.sync(core, links)?;
        if let Some(live) = &mut self.live {
            for _ in 0..8 {
                let Ok(query) = live.requests.try_recv() else { return Ok(false) };
                query.answer(core, links)?;
            }
            return Ok(true);
        }
        Ok(false)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        if let Some(live) = self.live.take() {
            live.stop(Refusal::new(ErrorCode::Interrupted, "The core is stopping."));
            let _ = live.thread.join();
        }
    }
}
impl Live {
    fn start(address: &str, waker: Waker) -> io::Result<Self> {
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let listener = {
            let _enter = runtime.enter();
            Arc::new(Mutex::new(Some(tokio::net::TcpListener::from_std(listener)?)))
        };
        let accepting = listener.clone();
        let (to_core, requests) = mpsc::channel(CONNECTIONS + RELAYS);
        let (stop, stopped) = watch::channel(None);
        let bridge = Bridge { to_core, waker, stop: stopped };
        let thread = thread::Builder::new().name("web".into()).spawn(move || runtime.block_on(accept(accepting, bridge)))?;
        Ok(Self { listener, requests, stop, thread })
    }
    fn stop(&self, why: Refusal) {
        // Release the port before rebinding, even when the two addresses overlap. The only other
        // holder of the lock is one nonblocking poll_accept, never a client or a wait for readiness.
        self.listener.lock().unwrap().take();
        let _ = self.stop.send(Some(why));
    }
}

async fn accept(listener: Listener, mut bridge: Bridge) {
    let http = Arc::new(Semaphore::new(CONNECTIONS));
    let relays = Arc::new(Semaphore::new(RELAYS));
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = bridge.stop.changed() => break,
            Some(_) = tasks.join_next(), if !tasks.is_empty() => (),
            accepted = std::future::poll_fn(|cx| {
                listener.lock().unwrap().as_ref().map_or(Poll::Pending, |socket| socket.poll_accept(cx))
            }) => match accepted {
                Ok((socket, _)) => {
                    let Ok(slot) = http.clone().try_acquire_owned() else { continue };
                    tasks.spawn(http::serve(socket, Instant::now() + http::WAIT, bridge.clone(), slot, relays.clone()));
                },
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
        }
    }
    // The relays send the last word, even when no more core turns will run. A stalled reader gets no longer.
    let _ = timeout(Duration::from_millis(250), async { while tasks.join_next().await.is_some() {} }).await;
}
