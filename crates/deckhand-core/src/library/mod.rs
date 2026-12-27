//! Skills, subagents and instructions: trust, export to each agent, adoption.

use deckhand_protocol::{
    command::library::ProfileFields,
    error::{ErrorCode, Refusal},
    id::ProjectId,
    text::{HarnessId, Line},
    view::LibraryView,
};

use crate::{
    engine::command::stubs,
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Library {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Library {}

/// A profile, as it counts for this harness in this project.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub role: Line,
    /// One of Deckhand's own, changed or not.
    pub builtin: bool,
    pub fields: ProfileFields,
}
/// (Until W4-C C1 keeps the user's, there are Deckhand's own four, and what those say `harness::pick` knows.)
pub fn profile(_: &Model, _: &HarnessId, _: Option<ProjectId>, role: &Line) -> Result<Profile, Refusal> {
    const OWN: [&str; 4] = ["worker", "reviewer", "researcher", "simplifier"];
    let own = OWN.iter().find(|own| **own == role.as_str());
    let none = || Refusal::new(ErrorCode::NotFound, format!("There is no profile {role}. These are there: {}.", OWN.join(", ")));
    own.map(|_| Profile { role: role.clone(), builtin: true, fields: ProfileFields::default() }).ok_or_else(none)
}

pub fn library(_: &See<'_>) -> Option<LibraryView> {
    None
}

stubs! {
    Library;
    library: SkillList SkillWrite SkillLint SkillGraduate SkillScope SkillTrust SkillVerify SkillRemove SkillPurge SkillRecordUse SkillAdopt AgentProfileList
        AgentProfileSet AgentProfileCreate AgentProfileClone AgentProfileRemove AgentProfileArchive AgentProfilePurge AgentProfileAdopt LibraryInstructions
        LibraryInstructionsSet LibraryInstructionsAdopt LibraryInstructionPlan LibraryInstructionApply LibraryTools LibraryToolActivate LibraryToolPolicy
        LibraryPromptCreate LibraryTemplateSave LibraryTemplateApply LibraryTemplateSync LibraryTemplateUnlink LibraryAdoptions LibraryAdoptionRestore
        LibraryAdoptionPurge;
}
