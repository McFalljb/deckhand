//! Only one prompt may own a session's comments. Nothing is removed on offer, paste, or tab close.
//! A bridge pulls on a typed message, so it has no cached copy to replace or clear on reconnect.

use super::{Comments, News, Note, own_session, target, words};
use crate::{
    activity,
    engine::{
        Cx, GivenUp, Handle, LinkId, On, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, Last, New, NewFile, NewFolder, folders_above},
        },
        links, on,
    },
    harness,
    limits::{CALL_WAIT, COMMENT_IMAGE_BYTES_MAX, COMMENT_IMAGES_MAX},
    model::{self, Model, place::Place},
    sessions::{self, Sessions},
};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    agent::{Fact, IntegrationAbility},
    authority::Target,
    caller::Caller,
    command::{
        agents::{CommentImage, CommentRow, CommentSend, CommentTake, CommentTakeReply, ImageData},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AttachmentId, CommentId, SessionId, TabId},
    image::ImageKind,
    message::{CallWhat, GivePrompt},
    number::Positive,
    text::{Line, Text},
    which::OrAll,
};
use std::{sync::Arc, time::Duration};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Crop {
    Missing,
    Omitted,
    Png(Arc<[u8]>),
}
impl Crop {
    pub(super) fn read(image: ImageData) -> Self {
        if image.mime.as_str() != "image/png" {
            return Self::Missing;
        }
        if image.data.len() > COMMENT_IMAGE_BYTES_MAX.div_ceil(3) * 4 {
            return Self::Omitted;
        }
        match BASE64_STANDARD.decode(image.data) {
            Ok(bytes) if ImageKind::of(&bytes) == Some(ImageKind::Png) => Self::Png(bytes.into()),
            _ => Self::Missing,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Via {
    /// A direct call to a connected integration. Only the call's success counts.
    Call(LinkId),
    /// Only a fixed line was typed. Its hook will ask for this selection with comment.take.
    Line(harness::HeldId),
    /// The worker is making pictures. Nobody has been told the attachment number yet.
    Preparing(LinkId),
    /// The hook reports comments_taken on this same link after printing the whole block.
    Hook(LinkId),
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Offer {
    id: AttachmentId,
    agent: AgentId,
    via: Via,
    refs: Vec<(CommentId, UnitNo)>,
    until: Moment,
}
impl Offer {
    pub(super) fn check(&self, model: &Model, session: SessionId) {
        assert_eq!(sessions::main_agent(model, session), Some(self.agent));
        for (id, rev) in &self.refs {
            if let Some(it) = model[Comments].notes.get(id) {
                assert_eq!(it.row.session, session);
                assert!(*rev <= it.rev && (*rev != it.rev || !it.row.resolved));
            }
        }
        assert!(!self.refs.is_empty() && self.refs.len() <= crate::limits::COMMENTS_MAX);
        assert!(self.refs.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
    /// The engine times the prompt call and picture worker. Only a hook can fail to ask or acknowledge.
    pub(super) fn until(&self) -> Option<Moment> {
        matches!(self.via, Via::Hook(_) | Via::Line(_)).then_some(self.until)
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ticket {
    session: SessionId,
    id: AttachmentId,
}
impl Ticket {
    fn current(self, model: &Model) -> Option<&Offer> {
        model[Comments].offers.get(&self.session).filter(|it| it.id == self.id)
    }
    fn end(self, cx: &mut Cx<'_>, delivered: bool) {
        if self.current(cx.model).is_none() {
            return;
        }
        let comments = &mut cx.model[Comments];
        let offer = comments.offers.remove(&self.session).unwrap();
        if delivered && !comments.notes.remove_each(|id, it| it.row.session == self.session && !it.row.resolved && offer.refs.contains(&(*id, it.rev))).is_empty() {
            cx.tell(News::Changed(self.session));
        }
    }
}
fn not_now(why: &str) -> Refusal {
    Refusal::new(ErrorCode::NotNow, why)
}
fn main_agent(model: &Model, session: SessionId) -> Result<AgentId, Refusal> {
    sessions::main_agent(model, session).ok_or_else(|| Refusal::new(ErrorCode::Unsupported, "This session has no agent for comments."))
}
fn pointer() -> Text {
    Text::new("Here are my comments.").unwrap()
}

/// Nothing has been sent yet. A closing tab may still have other things to ask about.
pub(super) fn ready(cx: &Cx<'_>, session: SessionId) -> Result<(AgentId, Option<(LinkId, bool)>), Refusal> {
    if own_session(cx) == Some(session) {
        return Err(not_now("This is where you run yourself."));
    }
    let agent = main_agent(cx.model, session)?;
    if !activity::is_shown(&cx.see(), agent) {
        return Err(activity::no_such_agent());
    }
    if cx.model[Comments].offers.get(&session).is_some() {
        return Err(not_now("The comments are being sent."));
    }
    if matches!(activity::does(cx.model, agent), None | Some((ActivityState::NeedsUser(_) | ActivityState::Unknown(_) | ActivityState::Exited(_) | ActivityState::NotStarted(_), _))) {
        return Err(not_now("The agent isn't ready to take a message."));
    }
    if let Some(link) = activity::link(cx.model, agent) {
        let integration = cx.model.engine.links().find(|(id, _)| **id == link).and_then(|(_, it)| it.integration.as_ref());
        let Some(integration) = integration.filter(|it| it.abilities.contains(&IntegrationAbility::Prompt)) else {
            return Err(not_now("The integration can't take a prompt."));
        };
        return Ok((agent, Some((link, integration.abilities.contains(&IntegrationAbility::Images)))));
    }
    match harness::can(cx.model, agent, &harness::Do::Prompt(pointer())) {
        harness::Can::No(why) => return Err(Refusal::new(ErrorCode::Unsupported, why)),
        harness::Can::NotYet(why) => return Err(not_now(why)),
        harness::Can::Yes => {}
    }
    harness::may_give(cx.model, agent).map_err(|why| not_now(harness::words_for(why)))?;
    Ok((agent, None))
}

/// A picture is never obtained by opening a path supplied by a caller. Number only the ones actually included.
fn pictures<'a>(supported: bool, notes: impl Iterator<Item = &'a Note>, mut attach: impl FnMut(CommentId, u32, &Arc<[u8]>) -> bool) -> Vec<(&'a CommentRow, String)> {
    let (mut count, mut bytes) = (0, 0);
    notes
        .map(|note| {
            let image = match &note.crop {
                None => String::new(),
                Some(Crop::Missing) => " · image missing".into(),
                Some(Crop::Png(png)) if supported && count < COMMENT_IMAGES_MAX && bytes + png.len() <= COMMENT_IMAGE_BYTES_MAX => {
                    if attach(note.row.comment, (count + 1) as u32, png) {
                        count += 1;
                        bytes += png.len();
                        format!(" · image {count}")
                    } else {
                        " · image missing".into()
                    }
                }
                _ if !supported => " · image not attached (the integration takes only text)".into(),
                _ => " · image not attached (too many images)".into(),
            };
            (&note.row, image)
        })
        .collect()
}

fn send(cx: &mut Cx<'_>, session: SessionId, which: impl Fn(Option<TabId>) -> bool) -> Result<Option<(On<Done>, Ticket)>, Refusal> {
    let (agent, over) = ready(cx, session)?;
    let id: AttachmentId = cx.new_id();
    let notes: Vec<_> = cx.model[Comments].of(session).filter(|it| !it.row.resolved && which(it.row.tab)).collect();
    if notes.is_empty() {
        return Err(not_now("There are no comments to send."));
    }
    let refs = notes.iter().map(|it| (it.row.comment, it.rev)).collect();
    let (via, on) = if let Some((link, images)) = over {
        let mut crops = vec![];
        let rows = pictures(images, notes.into_iter(), |_, _, png| {
            crops.push(ImageData { mime: Line::new("image/png").unwrap(), data: BASE64_STANDARD.encode(png) });
            true
        });
        let delivery = u32::try_from(id.local.get()).ok().and_then(Positive::new).ok_or_else(|| not_now("No more prompt numbers are available."))?;
        let text = Text::new(format!("Here are my comments:\n\n{}", words::block(&rows))).unwrap();
        let prompt = GivePrompt { delivery, text, wake: true, steer: false, expands: false, images: (!crops.is_empty()).then_some(crops), from: None };
        (Via::Call(link), Some(on::call(Some(link), CallWhat::Prompt(prompt))))
    } else {
        let what = harness::What::Prompt(pointer());
        let held = harness::give(cx, agent, harness::Give { what, within: Some(Duration::ZERO) })?;
        (Via::Line(held), None)
    };
    let until = cx.now().mono.after(CALL_WAIT);
    cx.model[Comments].offers.insert(session, Offer { id, agent, via, refs, until });
    Ok(on.map(|on| (on, Ticket { session, id })))
}
impl Handle<Comments> for CommentSend {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target(cx, self.session)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let tab = match self.which {
            OrAll::This(it) => Some(it.tab),
            OrAll::All(_) => None,
        };
        if let Some((on, ticket)) = send(cx, self.session, |it| tab.is_none() || it == tab)? {
            return cx.wait(on, ticket);
        }
        Ok(Done {}.into())
    }
}
pub(super) fn closing(cx: &mut Cx<'_>, session: SessionId, tabs: &[TabId]) {
    if let Ok(Some((on, ticket))) = send(cx, session, |tab| tab.is_some_and(|it| tabs.contains(&it)))
        && cx.begin(on, ticket).is_err()
    {
        ticket.end(cx, false);
    }
}
impl Step for Ticket {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came.map_err(|why| Refusal::new(why.code(), "The agent didn't accept the comments."))?;
        if !self.still(cx) {
            return Err(not_now("The agent's connection changed."));
        }
        let agent = self.current(cx.model).expect("still wanted").agent;
        self.end(cx, true);
        activity::prompted(cx, agent);
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        self.end(cx, false);
    }
}
impl Unasked for Ticket {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.current(cx.model).is_some_and(|it| matches!(it.via, Via::Call(link) if activity::link(cx.model, it.agent) == Some(link)))
    }
}

/// The hook needs files that outlive the comments themselves. Write a new, private file, never over an existing one.
#[derive(PartialEq)]
struct Pictures {
    data: Place,
    files: Vec<(CommentId, String, Arc<[u8]>)>,
}
impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pictures({})", self.files.len())
    }
}
impl Work for Pictures {
    type Made = Vec<(CommentId, Place)>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = CALL_WAIT;
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let Ok(found_data) = files.at(&self.data, Last::Followed) else { return Ok(vec![]) };
        if found_data.is.as_ref().is_some_and(|it| it.kind != Kind::Folder) {
            return Ok(vec![]);
        }
        let real_data = found_data.real;
        if found_data.is.is_none() {
            let Ok(()) = folders_above(files, &real_data).1 else { return Ok(vec![]) };
            if files.make(&real_data, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).is_err() {
                return Ok(vec![]);
            }
        }
        let (Some(apps), Some(shots)) = (real_data.inside("apps"), real_data.inside("apps/shots")) else {
            return Ok(vec![]);
        };
        for dir in [&apps, &shots] {
            match files.at(dir, Last::Itself) {
                Ok(found) if found.is.is_none() => {
                    if files.make(dir, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).is_err() {
                        return Ok(vec![]);
                    }
                }
                Ok(found) if found.is.as_ref().is_some_and(|it| it.kind == Kind::Folder) && found.real == *dir => {}
                _ => return Ok(vec![]),
            }
        }
        Ok(self
            .files
            .into_iter()
            .filter_map(|(id, name, text)| {
                let path = shots.inside(&name)?;
                if path.told().as_str().contains(['\n', '\r']) {
                    return None;
                }
                files.make(&path, &New::File(NewFile { text, mode: 0o600 })).ok()?;
                Some((id, path))
            })
            .collect())
    }
}

fn empty(more: u32) -> CommentTakeReply {
    CommentTakeReply { count: 0, more, attachment: None, text: None, images: None }
}
#[derive(Debug, Clone, PartialEq)]
struct Taken {
    ticket: Ticket,
    limit: usize,
    more: u32,
}
impl Taken {
    /// Fit a prefix of whole comments, including the hook's heading and image lines. The heading takes under 120 bytes.
    fn group(&self, model: &Model, offer: &Offer, paths: &[(CommentId, Place)]) -> (CommentTakeReply, Vec<(CommentId, UnitNo)>) {
        let notes = model[Comments].of(self.ticket.session).filter(|it| !it.row.resolved && offer.refs.contains(&(it.row.comment, it.rev)));
        let mut images = vec![];
        let mut rows = pictures(true, notes, |id, number, _| {
            let Some((_, path)) = paths.iter().find(|(comment, _)| *comment == id) else {
                return false;
            };
            images.push((id, CommentImage { number, path: path.told() }));
            true
        });
        let total = rows.len() as u32;
        while let Some((last, _)) = rows.last() {
            let text = words::block(&rows);
            let extra = if images.is_empty() { 0 } else { 120 + images.iter().map(|(_, it)| it.path.as_str().len() + 16).sum::<usize>() };
            if text.as_str().len() + extra <= self.limit {
                let refs = rows.iter().map(|(row, _)| (row.comment, model[Comments].notes.get(&row.comment).unwrap().rev)).collect();
                let count = rows.len() as u32;
                let images = (!images.is_empty()).then(|| images.into_iter().map(|(_, it)| it).collect());
                return (CommentTakeReply { count, more: total - count, attachment: Some(offer.id), text: Some(text), images }, refs);
            }
            if images.last().is_some_and(|(id, _)| *id == last.comment) {
                images.pop();
            }
            rows.pop();
        }
        (empty(total), vec![])
    }
}
impl Step for Taken {
    type Came = Vec<(CommentId, Place)>;
    type Reply = CommentTakeReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<CommentTakeReply> {
        let Some(offer) = self.ticket.current(cx.model) else {
            return Ok(empty(0).into());
        };
        let Via::Preparing(link) = offer.via else {
            return Err(not_now("This offer is over."));
        };
        if Some(link) != cx.link() {
            return Err(not_now("The hook has disconnected."));
        }
        let (mut reply, refs) = self.group(cx.model, offer, &came?);
        reply.more += self.more;
        if refs.is_empty() {
            self.ticket.end(cx, false);
        } else {
            let until = cx.now().mono.after(CALL_WAIT);
            let offer = cx.model[Comments].offers.change(&self.ticket.session).unwrap();
            (offer.via, offer.refs, offer.until) = (Via::Hook(link), refs, until);
        }
        Ok(reply.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        self.ticket.end(cx, false);
    }
}
impl Handle<Comments> for CommentTake {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CommentTakeReply> {
        let (Caller::Agent { agent, .. }, (Some(tab), Some(session)), Some(link)) = (cx.caller, cx.at(), cx.link()) else {
            return Err(activity::no_such_agent());
        };
        let agent = *agent;
        if cx.see().is_elsewhere()
            || cx.model[Sessions].tab(tab)?.session != session
            || activity::in_tab(cx.model, tab) != Some(agent)
            || main_agent(cx.model, session)? != agent
            || cx.child().is_some_and(|child| !activity::is_at(cx.model, agent, child))
            || match activity::link(cx.model, agent) {
                Some(current) => current != link,
                None => !harness::started(cx.model, agent).is_some_and(|it| it.terminal),
            }
        {
            return Err(activity::no_such_agent());
        }
        let refs = match cx.model[Comments].offers.get(&session) {
            Some(offer) if offer.agent == agent && matches!(offer.via, Via::Line(_)) => offer.refs.clone(),
            Some(_) => return Ok(empty(0).into()),
            None => cx.model[Comments].of(session).filter(|it| !it.row.resolved).map(|it| (it.row.comment, it.rev)).collect(),
        };
        if refs.is_empty() {
            return Ok(empty(0).into());
        }
        let id = cx.new_id();
        let ticket = Ticket { session, id };
        let until = cx.now().mono.after(CALL_WAIT);
        let offer = Offer { id, agent, via: Via::Hook(link), refs, until };
        let step = Taken { ticket, limit: self.max.unwrap_or(u32::MAX) as usize, more: 0 };
        let mut pictures_to_make = vec![];
        let mut paths = vec![];
        let notes = cx.model[Comments].of(session).filter(|it| !it.row.resolved && offer.refs.contains(&(it.row.comment, it.rev)));
        pictures(true, notes, |comment, number, bytes| {
            let name = format!("comment-{id}-{number}.png");
            let Some(path) = cx.model.engine.data().inside(&format!("apps/shots/{name}")) else {
                return false;
            };
            if path.told().as_str().contains(['\n', '\r']) {
                return false;
            }
            paths.push((comment, path));
            pictures_to_make.push((comment, name, bytes.clone()));
            true
        });
        let (reply, refs) = step.group(cx.model, &offer, &paths);
        if refs.is_empty() {
            cx.model[Comments].offers.remove(&session);
            return Ok(reply.into());
        }
        pictures_to_make.retain(|(id, _, _)| refs.iter().any(|(wanted, _)| wanted == id));
        let via = if pictures_to_make.is_empty() { Via::Hook(link) } else { Via::Preparing(link) };
        cx.model[Comments].offers.insert(session, Offer { refs, via, ..offer });
        if pictures_to_make.is_empty() {
            return Ok(reply.into());
        }
        let work = Pictures { data: cx.model.engine.data().clone(), files: pictures_to_make };
        cx.wait(on::work(work), Taken { more: reply.more, ..step })
    }
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    if let Some(links::News::Went(link)) = news.of() {
        cx.model[Comments].offers.remove_each(|_, it| matches!(it.via, Via::Call(over) | Via::Hook(over) | Via::Preparing(over) if over == *link));
    }
    if let Some(harness::News::Composed { held, how }) = news.of()
        && *how != harness::How::Taken
    {
        cx.model[Comments].offers.remove_each(|_, it| it.via == Via::Line(*held));
    }
    match news.of() {
        Some(activity::News::Apart(agent) | activity::News::Gone(agent) | activity::News::Changed { agent, to: ActivityState::Exited(_), .. }) => {
            cx.model[Comments].offers.remove_each(|_, it| it.agent == *agent);
        }
        Some(activity::News::Saw { agent, seen }) => {
            let Some((session, offer)) = cx.model[Comments].offers.iter().find(|(_, it)| it.agent == *agent) else {
                return;
            };
            let ticket = Ticket { session: *session, id: offer.id };
            if let Via::Hook(link) = offer.via
                && Some(link) == cx.link()
                && seen.facts.iter().any(|fact| matches!(fact, Fact::CommentsTaken(it) if it.attachment == offer.id))
            {
                ticket.end(cx, true);
            } else if let Via::Call(over) | Via::Hook(over) | Via::Preparing(over) = offer.via
                && activity::link(cx.model, *agent).is_some_and(|link| over != link)
            {
                ticket.end(cx, false);
            }
        }
        _ => {}
    }
}
