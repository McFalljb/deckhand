//! What each client sees, computed from the model alone. A view is a function of `See`: the model, and who looks.

pub mod see;

use std::collections::BTreeMap;

use deckhand_protocol::{
    authority::{Is, Target, Verdict, decide},
    caller::Caller,
    command::CommandName,
    frame::Channel,
    limits::FRAME_BYTES_MAX,
    message::{CoreMessage, write},
    number::{Count, Serial},
    policy::Reach,
    stream::Streamed,
    view::{ClientView, MIRROR, Selector, ViewDelta, ViewFull, ViewLarge, ViewName, ViewRev, Views, ViewsDelta},
};

pub use see::See;

use crate::{
    engine::{
        io::{Io, LinkId, Sent},
        tokens::Given,
    },
    model::Model,
    tables,
};

/// Where the views of a client go.
pub struct To<'a> {
    pub link: LinkId,
    /// Of the core: a revision is of one run.
    pub run: Serial,
    pub io: &'a mut dyn Io,
    /// What is too large for a message gets one.
    pub channel: &'a dyn Fn() -> Channel,
}

/// What a client was sent last, and what that was built from.
pub struct Shown {
    wanted: Vec<ViewName>,
    views: Views,
    /// For each view it has: the tables that were looked at, and the generation each had. The one under `None` is of who
    /// may see what.
    read: BTreeMap<Option<ViewName>, Read>,
    rev: Count,
    /// It has no room for a change now. It gets everything whole when it has.
    waits: bool,
}
/// Which tables, and the generation each had.
type Read = Vec<(usize, u64)>;

/// Whether somebody may be shown a view at all. What of it is each view's own matter.
fn may_see(see: &See<'_>, view: ViewName) -> bool {
    match see.who {
        Caller::UserHere {} | Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } => true,
        Caller::Plugin { .. } => view.is_for_plugins() && may_look_everywhere(see),
        Caller::Agent { .. } | Caller::Script {} => view != ViewName::Plugins && may_look_everywhere(see),
        Caller::Sandboxed { .. } | Caller::App { .. } | Caller::TabHost { .. } | Caller::Core {} => false,
    }
}
pub(crate) fn may_look_everywhere(see: &See<'_>) -> bool {
    let all = Target::new(Reach::AllLocal, Is::Thing { started: false, taken_over: false });
    decide(see.who.asker(&Given(see.model)), CommandName::StateGet, &all) == Verdict::Allow
}

/// The caller's own view of itself.
pub(crate) fn client(see: &See<'_>) -> ClientView {
    ClientView { caller: see.who.clone() }
}

impl Shown {
    /// `rev`: the last one that this client was sent, by whichever link. `waits`: its link has no room yet.
    pub fn of(wanted: &[Selector], rev: Count, waits: bool) -> Self {
        let each = |selector: &Selector| match selector {
            Selector::View(one) => vec![one.view],
            Selector::Mirror(_) => MIRROR.to_vec(),
        };
        Self { wanted: wanted.iter().flat_map(each).collect(), views: Views::default(), read: BTreeMap::new(), rev, waits }
    }
    pub fn rev(&self) -> Count {
        self.rev
    }
    pub fn waits(&self) -> bool {
        self.waits
    }

    #[cfg(test)]
    pub(crate) fn generations(&self) -> BTreeMap<Option<ViewName>, Read> {
        self.read.clone()
    }

    /// Everything whole: at first, and where a slow reader has room again.
    pub fn all(&mut self, see: &See<'_>, to: &mut To<'_>) {
        self.build_all(see);
        self.rev = next(self.rev);
        self.waits = false;
        self.send_whole(to);
    }
    /// What moved. Built again is only what was built from something that moved.
    pub fn moved(&mut self, see: &See<'_>, to: &mut To<'_>) {
        let tables = see.model.tables();
        let has_moved = |read: &Read| read.iter().any(|(table, generation)| tables[*table].generation() != *generation);
        if self.waits {
            return;
        }
        if self.read.get(&None).is_some_and(has_moved) {
            let had: Vec<_> = self.read.keys().copied().collect();
            let before = std::mem::take(&mut self.views);
            self.build_all(see);
            if !had.iter().eq(self.read.keys()) {
                return self.all(see, to);
            }
            return self.send_moved(before.diff(&self.views), to);
        }
        let (mut old, mut new) = (Views::default(), Views::default());
        for (view, read) in &mut self.read {
            if let Some(view) = view
                && has_moved(read)
            {
                *read = noting(see.model, || tables::build(*view, see, &mut new));
                tables::take(*view, &mut self.views, &mut old);
            }
        }
        let moved = old.diff(&new);
        self.read.keys().flatten().for_each(|view| tables::take(*view, &mut new, &mut self.views));
        self.send_moved(moved, to);
    }

    fn build_all(&mut self, see: &See<'_>) {
        self.views = Views::default();
        let mut seen = vec![];
        let who = noting(see.model, || seen = self.wanted.iter().copied().filter(|view| may_see(see, *view)).collect());
        self.read = seen.into_iter().map(|view| (Some(view), noting(see.model, || tables::build(view, see, &mut self.views)))).collect();
        self.read.insert(None, who);
    }
    fn send_moved(&mut self, moved: Option<ViewsDelta>, to: &mut To<'_>) {
        let Some(moved) = moved else { return };
        let after = self.rev;
        self.rev = next(after);
        let message = write(&CoreMessage::ViewDelta(ViewDelta { after, at: ViewRev { epoch: to.run, rev: self.rev }, moved }));
        if message.len() > FRAME_BYTES_MAX as usize {
            self.send_whole(to);
        } else {
            self.waits = to.io.view(to.link, message, None) == Sent::No;
        }
    }
    fn send_whole(&mut self, to: &mut To<'_>) {
        let at = ViewRev { epoch: to.run, rev: self.rev };
        let message = write(&CoreMessage::ViewFull(ViewFull { at, views: self.views.clone() }));
        if message.len() <= FRAME_BYTES_MAX as usize {
            self.waits = to.io.view(to.link, message, None) == Sent::No;
            return;
        }
        let (bytes, channel) = (write(&self.views), (to.channel)());
        let message = write(&CoreMessage::ViewLarge(ViewLarge { at, views: Streamed::new(channel, &bytes) }));
        self.waits = to.io.view(to.link, message, Some((channel, bytes.into()))) == Sent::No;
    }

    /// What was put together from changes is what it would be if it were built now.
    pub fn check(&self, see: &See<'_>) {
        if self.waits {
            return;
        }
        let mut fresh = Views::default();
        for view in self.wanted.iter().filter(|view| may_see(see, **view)) {
            tables::build(*view, see, &mut fresh);
        }
        assert_eq!(self.views, fresh, "{:?} sees something old", see.who);
    }
}
pub(crate) fn next(rev: Count) -> Count {
    Count::new(rev.get() + 1).expect("nobody counts that far")
}

/// Which tables somebody looks at meanwhile.
fn noting(model: &Model, look: impl FnOnce()) -> Read {
    let tables = model.tables();
    for table in &tables {
        table.take_seen();
    }
    look();
    tables.iter().enumerate().filter(|(_, table)| table.take_seen()).map(|(at, table)| (at, table.generation())).collect()
}
