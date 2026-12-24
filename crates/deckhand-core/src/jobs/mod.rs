//! Scheduled work: cron, steps, limits, the watchdog.

use deckhand_protocol::view::JobsView;

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Jobs {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Jobs {}

pub fn jobs(_: &See<'_>) -> Option<JobsView> {
    None
}

stubs! {
    automation: JobList JobRuns JobReport JobFollowUp JobRun JobStop JobPause JobResume JobSave JobCreate JobMarkRead JobSetEnabled JobTrash JobSetOwner JobOpen
        JobSetPiPath JobSetLimits;
    desk: ViewJobForm;
}
