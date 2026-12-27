//! Atlas: its own session, its model and its overview.

use deckhand_protocol::{
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::desk::{AtlasShow, Done},
    error::Refusal,
    policy::Reach,
    view::AtlasView,
};

use crate::{
    engine::{Cx, Handle, Outcome, command::stubs},
    model::{Domain, rows::state},
    sessions,
    views::See,
};

state! {
    pub struct Atlas {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Atlas {}

pub fn atlas(_: &See<'_>) -> Option<AtlasView> {
    None
}

impl Handle<Atlas> for AtlasShow {
    /// An agent may bring Atlas before the user. Atlas itself doesn't, and only the user takes it away again.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let is_itself = matches!(cx.caller, Caller::Agent { role: AgentRole::Atlas, .. });
        Ok(Target::new(Reach::AllLocal, Is::Setting { guarded: !self.open || is_itself, window: false }))
    }
    /// Who has no Atlas yet is refused: W4-H starts it.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        sessions::shows_atlas(cx, self.open)?;
        Ok(Done {}.into())
    }
}

stubs! {
    Atlas;
    desk: AtlasStart AtlasPickModel AtlasSetModel AtlasSetName AtlasDraft;
}
