//! The writer answers these requests in committed units. Neither the edge nor the page gets a
//! second source of truth about which devices, codes or keys still work.

use deckhand_core::{
    docs::ImageRead,
    engine::{
        Broken, Core, Cx, Outcome, Step, Unasked,
        io::{Peer, Work},
        on,
    },
    web::{self, AuthError, PairOutcome, SubscribeOutcome, TestPushOutcome, UnpairOutcome},
};
use deckhand_protocol::{
    caller::Caller,
    command::{desk::Done, files::DocImage},
    error::{ErrorCode, Refusal},
    image::ImageRoute,
    text::Secret,
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use tokio::sync::oneshot;

use super::http::Reply;
use crate::link::{ByteStream, Links};

pub(super) enum Action {
    Pair { code: Secret, name: String },
    Who,
    Unpair(Secret),
    Upgrade,
    Connect { key: Secret, stream: ByteStream },
    Image(ImageRoute),
    Push { key: Secret, path: String, body: Value },
}

pub(super) struct Query {
    pub cookie: Secret,
    pub action: Action,
    pub answer: oneshot::Sender<Reply>,
}

fn json(status: u16, body: Value) -> Reply {
    Reply::new(status, "application/json", body.to_string().into_bytes())
}
fn paired(body: Value, cookie: &Secret, age: i64) -> Reply {
    let mut reply = json(200, body);
    reply.extra = format!("Set-Cookie: deckhand_web={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={age}\r\n", cookie.reveal());
    reply
}
fn refused(why: Refusal) -> Reply {
    Reply::status(match why.code() {
        ErrorCode::TooLarge => 413,
        ErrorCode::NotFound | ErrorCode::NotInDocument | ErrorCode::NotAnImage | ErrorCode::NotReadable => 404,
        ErrorCode::OutsideProject | ErrorCode::CredentialsFile | ErrorCode::NoAccess => 403,
        _ => 500,
    })
}

impl Query {
    pub fn answer(self, core: &mut Core, links: &Links) -> Result<(), Broken> {
        let Self { cookie, action, answer } = self;
        if answer.is_closed() {
            return Ok(());
        }
        match action {
            Action::Image(route) => {
                let output = Rc::new(RefCell::new(Some(answer)));
                let started = core.try_unit(|cx| {
                    let Some(device) = web::authenticate_cookie(cx.model, &cookie, cx.now().wall) else { return Ok(false) };
                    let caller = Caller::UserInBrowser { device: device.device };
                    let read = ImageRead::checked(cx.model, &caller, DocImage { doc: route.doc, source: route.source })?;
                    cx.begin(on::work(read.clone()), Picture { read, caller, cookie, output: output.clone() })?;
                    Ok(true)
                })?;
                if !matches!(started, Ok(true))
                    && let Some(to) = output.take()
                {
                    let _ = to.send(started.err().map_or_else(|| Reply::status(401), refused));
                }
            }
            Action::Connect { key, stream } => {
                let device = core.try_unit(|cx| {
                    let auth = web::authenticate_both(cx.model, &cookie, &key, cx.now().wall);
                    if let Ok(dev) = &auth {
                        web::touch_last_seen(cx, &dev.device);
                    }
                    Ok(auth)
                })?;
                let status = match device {
                    Ok(Ok(dev)) if links.door().open(stream, Peer::Browser { device: dev.device.clone() }) => 200,
                    Ok(Err(_)) if web::is_on(core.model()) => 403,
                    Ok(Err(_)) => 503,
                    _ => 500,
                };
                let _ = answer.send(Reply::status(status));
            }
            _ => {
                let reply = core.try_unit(|cx| reply(cx, &cookie, action))?.unwrap_or_else(refused);
                let _ = answer.send(reply);
            }
        }
        Ok(())
    }
}

fn reply(cx: &mut Cx<'_>, cookie: &Secret, action: Action) -> Result<Reply, Refusal> {
    Ok(match action {
        Action::Pair { code, name } => match web::pair_redeem(cx, code.reveal(), &name)? {
            PairOutcome::Paired(dev) => paired(json!({"paired":true,"key":dev.key.reveal()}), &dev.cookie, web::DEVICE_IDLE_SECS),
            PairOutcome::Wrong | PairOutcome::NoCode => json(403, json!({"paired":false,"error":"wrong or expired code"})),
            PairOutcome::Full => json(403, json!({"paired":false,"error":"too many paired browsers: revoke one in Settings first"})),
        },
        Action::Who => match web::whoami(cx, cookie) {
            Some(dev) => paired(json!({"paired":true,"name":dev.name,"core":dev.core,"version":dev.version}), cookie, dev.max_age_secs),
            None => json(401, json!({"paired":false})),
        },
        Action::Unpair(key) => match web::unpair(cx, Some(cookie), Some(&key))? {
            UnpairOutcome::Cleared { .. } => paired(json!({"paired":false}), &Secret::new(""), 0),
            UnpairOutcome::WrongKey => json(403, json!({"error":"not this browser's key"})),
        },
        Action::Upgrade => Reply::status(if web::authenticate_cookie(cx.model, cookie, cx.now().wall).is_some() { 200 } else { 401 }),
        Action::Push { key, path, body } => {
            let device = match web::authenticate_both(cx.model, cookie, &key, cx.now().wall) {
                Ok(dev) => dev.device,
                Err(AuthError::NotPaired) => return Ok(json(401, json!({"error":"not paired"}))),
                Err(AuthError::WrongKey) => return Ok(json(403, json!({"error":"not this browser's key"}))),
            };
            match path.as_str() {
                "/api/push/config" => {
                    let cfg = web::push_config_for(cx, &device)?;
                    json(200, json!({"vapid_public_key":cfg.vapid_public_key,"subscribed":cfg.subscribed,"count":cfg.count}))
                }
                "/api/push/subscribe" => match web::push_subscribe(
                    cx,
                    &device,
                    body["endpoint"].as_str().unwrap_or_default(),
                    body["keys"]["p256dh"].as_str().unwrap_or_default(),
                    body["keys"]["auth"].as_str().unwrap_or_default(),
                )? {
                    SubscribeOutcome::Subscribed { count, .. } => json(200, json!({"ok":true,"subscribed":true,"count":count})),
                    SubscribeOutcome::NotPaired => Reply::status(401),
                    SubscribeOutcome::Invalid(why) => json(400, json!({"error":why})),
                    _ => json(403, json!({"error":"too many subscriptions"})),
                },
                "/api/push/unsubscribe" => {
                    if !body.is_object() || body.get("endpoint").is_some_and(|v| !v.is_string()) {
                        return Ok(Reply::status(400));
                    }
                    let result = web::push_unsubscribe(cx, &device, body["endpoint"].as_str())?;
                    json(200, json!({"ok":true,"removed":result.removed,"subscribed":result.remaining>0,"count":result.remaining}))
                }
                "/api/push/test" => match web::push_test(cx, &device)? {
                    TestPushOutcome::Queued(n) => json(200, json!({"ok":true,"queued":n,"status":"queued"})),
                    TestPushOutcome::NotPaired => Reply::status(401),
                    TestPushOutcome::NoSubscription => json(400, json!({"ok":false,"error":"no subscription"})),
                },
                _ => Reply::status(404),
            }
        }
        Action::Connect { .. } | Action::Image(_) => unreachable!(),
    })
}

/// An `<img>` has the HttpOnly cookie but no page key. Use the exact same worker as `doc.image`,
/// and check the document and the cookie again before releasing its bytes.
#[derive(Clone)]
struct Picture {
    read: ImageRead,
    caller: Caller,
    cookie: Secret,
    output: Rc<RefCell<Option<oneshot::Sender<Reply>>>>,
}
impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Picture")
    }
}
impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.output, &other.output)
    }
}
impl Unasked for Picture {}
impl Step for Picture {
    type Came = <ImageRead as Work>::Made;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        if let Some(to) = self.output.take() {
            let reply = if web::authenticate_cookie(cx.model, &self.cookie, cx.now().wall).is_none() {
                Reply::status(401)
            } else {
                match self.read.current(cx.model, &self.caller).and(came) {
                    Ok((kind, bytes)) => Reply::new(200, kind.mime(), bytes),
                    Err(why) => refused(why),
                }
            };
            let _ = to.send(reply);
        }
        Ok(Done {}.into())
    }
}
