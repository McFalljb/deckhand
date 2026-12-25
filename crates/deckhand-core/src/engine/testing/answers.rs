//! What git and other programs say in a made-up world: **the test writes each answer.** Nobody imitates git. What a domain does with
//! the real one is shown in a temporary folder: [`a_real_worker`](super::a_real_worker).

use std::{any::Any, cell::RefCell, rc::Rc};

use deckhand_files::{
    acts::Gate,
    git::{GitError, Kind},
};
use deckhand_protocol::error::Refusal;

use super::disk::Steps;
use crate::{
    engine::io::git::{self, *},
    launch::Run,
    model::place::Place,
};

/// Every copy has the same answers.
///
/// A question is written as one would type it, behind the checkout's folder:
/// - `/w/r: status --porcelain=v1 -z`, `/w/r: commit`, `/w/r: submodules`;
/// - `/w/r: clone /w/copy`, and then `--branch=main` and `--shared` if they are wanted;
/// - `find /w/r/a`, and `/w/r: npm test` for a program that runs in that folder.
#[derive(Clone, Default)]
pub struct Answers(Rc<RefCell<Script>>);
/// Gives a `Result<T, Refusal>`: the act knows its `T`.
type Says = Box<dyn FnOnce() -> Box<dyn Any>>;
#[derive(Default)]
struct Script {
    waiting: Vec<(String, Says)>,
    asked: Vec<(String, Vec<u8>)>,
}

impl Answers {
    /// To this question, the next time that it is asked. `says` can do what git would have done, on the made-up disk, and gives what the
    /// act gives: an [`Answer`], a [`Did`], a [`Committed`], an `Option<Found>`, a `Vec<Submodule>`, or a [`Ran`].
    pub fn to<T: 'static>(&self, question: &str, says: impl FnOnce() -> Result<T, Refusal> + 'static) {
        self.0.borrow_mut().waiting.push((question.into(), Box::new(|| Box::new(says()))));
    }
    /// All that was asked since somebody looked, and what it was given to read: a patch, names, the message of a commit.
    pub fn asked(&self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut self.0.borrow_mut().asked)
    }
    /// Whether every answer was wanted.
    pub fn all_given(&self) -> bool {
        self.0.borrow().waiting.is_empty()
    }

    /// `changes`: right before it begins, `steps` can have something happen, as in the real one.
    fn says<T: 'static>(&self, steps: &Steps, changes: bool, question: String, input: &[u8]) -> Result<T, Refusal> {
        let mut said = Err(refusal(GitError::Stopped));
        steps.through(&mut || {
            if if changes { steps.goes_on() } else { !steps.is_stopped() } {
                let says = {
                    let script = &mut *self.0.borrow_mut();
                    script.asked.push((question.clone(), input.into()));
                    let at = script.waiting.iter().position(|(it, _)| *it == question);
                    script.waiting.remove(at.unwrap_or_else(|| panic!("the test has no answer to: {question}"))).1
                };
                said = *says().downcast().unwrap_or_else(|_| panic!("the test answers something else to: {question}"));
            }
        });
        said
    }
    pub(super) fn runs(&self, steps: &Steps, run: &Run) -> Result<Ran, Refusal> {
        run.by(|run| Ok(self.says(steps, true, [&[format!("{}:", run.folder.display()), run.program.clone()][..], &run.args].concat().join(" "), b"")))?
    }
    pub(super) fn git(&self, steps: &Steps) -> impl Git + use<> {
        MadeUp { answers: self.clone(), steps: steps.clone() }
    }
}

struct MadeUp {
    answers: Answers,
    steps: Steps,
}
impl MadeUp {
    fn says<T: 'static>(&self, changes: bool, of: &Repository, question: &str, input: &[u8]) -> Result<T, Refusal> {
        self.answers.says(&self.steps, changes, format!("{}: {question}", of.work_tree().display()), input)
    }
    /// (what git may not be asked is refused here, too)
    fn asks<C: Kind, T: 'static>(&self, changes: bool, of: &Repository, ask: &Ask<C>) -> Result<T, Refusal> {
        ask.check().map_err(refusal)?;
        self.says(changes, of, &ask.typed(), ask.input())
    }
}
impl Git for MadeUp {
    fn find(&self, folder: &Place) -> Result<Option<Found>, Refusal> {
        self.answers.says(&self.steps, false, format!("find {}", folder.path().display()), b"")
    }
    fn submodules(&self, of: &Repository) -> Result<Vec<Submodule>, Refusal> {
        self.says(false, of, "submodules", b"")
    }
    fn ask(&self, of: &Repository, what: &Ask<git::Look>, most: usize) -> Result<Answer, Refusal> {
        let mut answer: Answer = self.asks(false, of, what)?;
        answer.code = answer.code.filter(|_| answer.out.len() <= most);
        answer.out.truncate(most);
        Ok(answer)
    }
    fn change(&self, of: &Repository, what: &Ask<Change>) -> Result<Did, Refusal> {
        self.asks(true, of, what)
    }
    fn clone_to(&self, of: &Repository, to: &Place, how: &CloneAs) -> Result<Did, Refusal> {
        let how = how.branch.iter().map(|branch| format!(" --branch={branch}")).chain(how.borrows.then(|| " --shared".into())).collect::<String>();
        self.says(true, of, &format!("clone {}{how}", to.path().display()), b"")
    }
    fn commit(&self, of: &Repository, message: &str) -> Result<Committed, Refusal> {
        self.says(true, of, "commit", message.as_bytes())
    }
}

/// A repository whose checkout is here, as `find` would say it.
pub fn repository(work_tree: &str) -> Repository {
    let git = format!("{work_tree}/.git");
    serde_json::from_value(serde_json::json!({ "work_tree": work_tree, "git_dir": git, "common_dir": git })).expect("a row that has one")
}
/// Git says this, and all is well.
pub fn answer(out: impl Into<Vec<u8>>) -> Result<Answer, Refusal> {
    Ok(Answer { code: Some(0), out: out.into(), errors: String::new() })
}
/// What was to change something has ended like this, and said this.
pub fn ran(end: End, said: impl Into<Vec<u8>>) -> Ran {
    Ran { end, said: said.into(), cut: false }
}
/// It did all of it.
pub fn done() -> Result<Did, Refusal> {
    Ok(Did { ran: ran(End::Code(0), ""), left: None })
}
