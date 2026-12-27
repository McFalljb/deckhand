//! Skills, subagents and instructions: trust, export to each agent, adoption.

use deckhand_protocol::view::LibraryView;

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Library {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Library {}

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
