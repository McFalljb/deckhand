//! What each viewer sees, computed from the model alone.

use std::collections::BTreeMap;

use deckhand_protocol::{
    caller::Caller,
    number::Count,
    view::{ViewName, Views, ViewsDelta},
};

use crate::model::Model;

/// What a view is built from: the model, and who it is for. What that one may not see goes through here, or not at all.
pub struct See<'a> {
    pub model: &'a Model,
    pub who: &'a Caller,
}

/// What a client was sent last, and what that was built from.
#[derive(Default)]
pub struct Shown {
    views: Views,
    /// For each view it has: the tables that were looked at, and the generation each had.
    read: BTreeMap<ViewName, Vec<(usize, u64)>>,
    rev: u32,
}

macro_rules! views {
    ($( $field:ident $view:ident: $($build:ident)::*; )*) => {
        fn build(view: ViewName, see: &See<'_>, views: &mut Views) {
            match view {
                $( ViewName::$view => views.$field = Some(crate::$($build)::*(see)), )*
                _ => {}
            }
        }
        fn take(view: ViewName, from: &mut Views, to: &mut Views) {
            match view {
                $( ViewName::$view => to.$field = from.$field.take(), )*
                _ => {}
            }
        }
        fn put(view: ViewName, from: &mut Views, to: &mut Views) {
            match view {
                $( ViewName::$view if from.$field.is_some() => to.$field = from.$field.take(), )*
                _ => {}
            }
        }
    };
}
views! {
    tabs Tabs: sessions::tabs;
    notifications Notifications: activity::bell;
}

impl Shown {
    pub fn views(&self) -> &Views {
        &self.views
    }
    pub fn rev(&self) -> Count {
        self.rev.into()
    }
    /// A client subscribes: it is sent these views whole.
    pub fn begin(&mut self, wanted: &[ViewName], model: &Model, who: &Caller) -> &Views {
        self.views = Views::default();
        self.read = wanted.iter().map(|view| (*view, build_noting(*view, model, who, &mut self.views))).collect();
        self.rev += 1;
        &self.views
    }
    /// Builds again what was built from something that moved. `None`: it looks the same.
    pub fn moved(&mut self, model: &Model, who: &Caller) -> Option<ViewsDelta> {
        let tables = model.tables();
        let (mut old, mut new) = (Views::default(), Views::default());
        for (view, read) in &mut self.read {
            if read.iter().any(|(table, generation)| tables[*table].generation() != *generation) {
                *read = build_noting(*view, model, who, &mut new);
                take(*view, &mut self.views, &mut old);
            }
        }
        let delta = old.diff(&new);
        self.read.keys().for_each(|view| put(*view, &mut new, &mut self.views));
        self.rev += u32::from(delta.is_some());
        delta
    }
}

/// Builds a view, and says which tables it looked at.
fn build_noting(view: ViewName, model: &Model, who: &Caller, into: &mut Views) -> Vec<(usize, u64)> {
    let tables = model.tables();
    for table in &tables {
        table.take_seen();
    }
    build(view, &See { model, who }, into);
    tables.iter().enumerate().filter(|(_, table)| table.take_seen()).map(|(at, table)| (at, table.generation())).collect()
}
