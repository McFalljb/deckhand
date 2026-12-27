//! What there is, by its whole id.

use std::collections::BTreeSet;

use deckhand_protocol::{
    id::{AgentId, AskId, DocId, PaneId, ProjectId, SessionId, TabId},
    table::Table,
    view::{PaneNode, Views, ViewsDelta},
};

macro_rules! live {
    ($( $field:ident: $id:ty = $view:ident; )*) => {
        /// The things that the window can hold something for. Which of them are drawn is for each screen to say.
        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        pub struct Live { $( pub $field: BTreeSet<$id>, )* pub panes: BTreeSet<PaneId> }
        impl Live {
            pub fn of(views: &Views) -> Self {
                Self { $( $field: ids(views.$view.as_ref()), )* panes: panes(views) }
            }
            /// Whether any of it can be another by this.
            pub(crate) fn is_in(moved: &ViewsDelta) -> bool {
                moved.panes.is_some() || moved.recoverable.is_some() $( || moved.$view.is_some() )*
            }
            /// What is here and not in `other`.
            pub(crate) fn without(&self, other: &Self) -> Self {
                Self { $( $field: self.$field.difference(&other.$field).copied().collect(), )* panes: self.panes.difference(&other.panes).copied().collect() }
            }
            pub fn is_empty(&self) -> bool {
                self.panes.is_empty() $( && self.$field.is_empty() )*
            }
        }
    };
}
live! {
    projects: ProjectId = projects;
    sessions: SessionId = sessions;
    tabs: TabId = tabs;
    agents: AgentId = agents;
    docs: DocId = docs;
    asks: AskId = confirmations;
}

fn ids<K: Ord + Copy, V>(rows: Option<&Table<K, V>>) -> BTreeSet<K> {
    rows.into_iter().flat_map(|rows| rows.0.keys().copied()).collect()
}
fn panes(views: &Views) -> BTreeSet<PaneId> {
    let layouts = views.panes.iter().flat_map(|all| all.0.values()).flat_map(|of| [Some(&of.main), of.files.as_ref()]).flatten();
    layouts.flat_map(|layout| &layout.nodes).filter_map(|node| if let PaneNode::Pane(leaf) = node { Some(leaf.pane) } else { None }).collect()
}
