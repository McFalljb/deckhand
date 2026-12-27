//! Whether an agent that follows this skill gets anywhere, and whether it may be given to one at all. No model reads it, and it is the
//! same at every permission level: `Free` lets an agent write a skill without asking, and not a bad one.
//! (v1: `skill_lint_markdown`)

use deckhand_protocol::{
    authority::Target,
    command::library::{LintReply, SkillLint},
    error::Refusal,
    text::Line,
};

use super::{
    Library,
    head::{self, Field, Head, Of},
    scope::Scope,
};
use crate::{
    engine::{Cx, Handle, Outcome},
    memory,
    model::place::Place,
};

const TEXT_BYTES_MAX: usize = 32 * 1024;
const DESCRIPTION_BYTES_MAX: usize = 512;

impl Handle<Library> for SkillLint {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::ITSELF)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<LintReply> {
        let home = cx.model.engine.home().cloned().unwrap_or_else(|| Place::new("/").expect("a place"));
        let problems = problems(self.text.as_str(), &home).iter().map(|it| Line::cleaned(it)).collect();
        Ok(LintReply { problems }.into())
    }
}

/// What has to be mended in this `SKILL.md`. Empty: nothing.
pub fn problems(raw: &str, home: &Place) -> Vec<String> {
    let mut all = vec![];
    if raw.len() > TEXT_BYTES_MAX {
        all.push(format!("It has more than {} KiB. Put what is only sometimes needed into files beside it.", TEXT_BYTES_MAX / 1024));
    }
    all.extend(memory::is_harmless(raw).err().map(|why| why.message().into()));
    let head = match Head::read(raw, Of::Skill) {
        Ok(head) => head,
        Err(why) => {
            all.push(why.into());
            return all;
        }
    };
    if let Some(stray) = head.stray() {
        all.push(format!("This line of its head says nothing: {}", stray.trim()));
    }
    match head.text(Field::NAME) {
        Ok(Some(name)) if head::is_name(&name) => {}
        Ok(_) => all.push("Its `name` has to be of a-z, 0-9, _ and -, at most 64 of them, and begin with one of the first two.".into()),
        Err(why) => all.push(format!("{why}.")),
    }
    match head.text(Field::DESCRIPTION) {
        Ok(Some(text)) if text.trim().is_empty() => all.push("Its `description` is empty. Say in one sentence when to use it.".into()),
        Ok(Some(text)) if text.len() > DESCRIPTION_BYTES_MAX => all.push(format!("Its `description` is longer than {DESCRIPTION_BYTES_MAX} bytes.")),
        Ok(Some(_)) => {}
        Ok(None) => all.push("It has no `description`. Say in one sentence when to use it.".into()),
        Err(why) => all.push(format!("{why}.")),
    }
    all.extend(Scope::of_a_skill(&head, home).err().map(|why| format!("Where it is offered can't be read: {why}.")));
    steps(head.body(), &mut all);
    all
}

/// It has steps with something to do or to look at in each, and says what to do when one fails.
fn steps(body: &str, all: &mut Vec<String>) {
    let mut steps: Vec<(u32, String)> = vec![];
    let (mut in_code, mut in_recovery, mut has_recovery, mut ways_out) = (false, false, false, 0);
    for raw in body.lines() {
        let line = raw.trim();
        let small = line.to_lowercase();
        let is_fence = line.starts_with("```");
        in_code ^= is_fence;
        if !in_code && !is_fence && line.starts_with('#') {
            let title = small.trim_start_matches(['#', ' ', '\t']);
            in_recovery = ["error recovery", "error-recovery", "troubleshooting"].iter().any(|it| title.starts_with(it));
            has_recovery |= in_recovery;
        } else if !in_code && is_table_of_errors(&small) {
            (in_recovery, has_recovery) = (true, true);
        } else if in_recovery {
            if is_fence || line.is_empty() || is_rule_of_table(line) {
                continue;
            }
            match says_nothing(&small) {
                Some(phrase) => all.push(format!("\"{phrase}\" is no way out of an error. Say what to do.")),
                None => ways_out += 1,
            }
        } else if let Some(number) = numbered(line).filter(|_| !in_code && !is_fence) {
            steps.push((number, line.into()));
        } else if let Some((_, step)) = steps.last_mut() {
            step.push('\n');
            step.push_str(raw);
        }
    }
    if steps.len() < 2 {
        all.push("It has to have at least two numbered steps: 1., 2., and so on.".into());
    } else {
        let vague = steps.iter().filter(|(_, step)| !can_be_done(step));
        all.extend(vague.map(|(number, _)| format!("Step {number} has no command (in backticks) and nothing to check. Say what to run, or what has to be so afterwards.")));
    }
    if !has_recovery {
        all.push("It doesn't say what to do when something fails. Add `## Error Recovery`, or a table with | Error | Recovery |.".into());
    } else if ways_out == 0 {
        all.push("What it says about errors names no way out of one.".into());
    }
}
/// `1. something`.
fn numbered(line: &str) -> Option<u32> {
    let (number, rest) = line.split_once('.')?;
    let is_step = number.bytes().all(|c| c.is_ascii_digit()) && rest.starts_with([' ', '\t']) && !rest.trim().is_empty();
    number.parse().ok().filter(|number| is_step && *number > 0)
}
fn can_be_done(step: &str) -> bool {
    const LOOKS: [&str; 9] = ["verify", "check", "expect", "exit 0", "assert", "returns 0", "status 0", "passes", "confirm"];
    let small = step.to_lowercase();
    let is_code = |(at, _): (usize, &str)| step[at + 1..].split_once('`').is_some_and(|(code, _)| !code.trim().is_empty());
    step.contains("```") || step.match_indices('`').any(is_code) || LOOKS.iter().any(|it| small.contains(it))
}
/// The first line of a table that says what to do about errors.
fn is_table_of_errors(small: &str) -> bool {
    let has = |words: [&str; 3]| words.iter().any(|it| small.contains(&format!("| {it}")));
    small.starts_with('|') && has(["error", "symptom", "failure"]) && has(["recovery", "fix", "action"])
}
fn is_rule_of_table(line: &str) -> bool {
    line.starts_with('|') && line.contains('-') && line.chars().all(|c| "-|: \t".contains(c))
}
/// The words in it that only look like a way out.
fn says_nothing(small: &str) -> Option<&'static str> {
    const WITHIN: [&str; 3] = ["try again", "try it again", "just retry"];
    const ALONE: [&str; 12] = ["retry", "retry it", "retry the command", "retry the step", "rerun", "rerun it", "re-run", "tbd", "todo", "n/a", "none", "see above"];
    let weak = |part: &str| {
        let part = part.trim().trim_end_matches(['.', '!']);
        WITHIN.iter().find(|it| part.contains(**it)).or_else(|| ALONE.iter().find(|it| part == **it)).copied()
    };
    if small.starts_with('|') {
        return small.split('|').find_map(weak);
    }
    let line = small.trim_start_matches(|c: char| c.is_ascii_digit() || "-*+. \t".contains(c));
    weak(line).or_else(|| weak(line.split_once(':')?.1))
}
