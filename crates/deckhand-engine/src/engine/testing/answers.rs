//! What git and other programs say in a made-up world: **the test writes each answer.** Nobody imitates git. What a domain does with
//! the real one is shown in a temporary folder: [`a_real_worker`](super::a_real_worker).

use std::{
    any::Any,
    cell::{Cell, RefCell},
    ffi::{OsStr, OsString},
    rc::Rc,
    time::Duration,
};

use deckhand_files::{
    acts::Gate,
    git::{GitError, Kind, typed},
};
use deckhand_protocol::error::Refusal;

use super::disk::Steps;
use crate::{
    engine::io::{
        Run,
        git::{self, *},
    },
    model::place::Place,
};

/// Every copy has the same answers.
///
/// A question is written as one would type it, behind the checkout's folder:
/// - `/w/r: status --porcelain=v1 -z`, `/w/r: commit`, `/w/r: submodules`;
/// - `/w/r: clone /w/copy`, and then `--branch=main` or `--at=0123…`, and `--shared`, if they are wanted;
/// - `find /w/r/a`, and `/w/r: npm test` for a program that runs in that folder.
///
/// A word that isn't plain, as with a space in it, is in quotes: `/w/r: ls-files -z -- "a b"` has one name, and without them two
/// ([`typed`]).
#[derive(Clone, Default)]
pub struct Answers(Rc<RefCell<Script>>);
/// Gives a `Result<T, Refusal>`: the act knows its `T`.
type Says = Box<dyn FnOnce() -> Box<dyn Any>>;
#[derive(Default)]
struct Script {
    waiting: Vec<(String, Says)>,
    is_late: bool,
    left: Option<Duration>,
    limits: Vec<Duration>,
    asked: Vec<(String, Vec<u8>)>,
}

impl Answers {
    /// To this question, the next time that it is asked. `says` can do what git would have done, on the made-up disk, and gives what the
    /// act gives: an [`Answer`], a [`Did`], a [`Cloned`], a [`Committed`], an `Option<Found>`, a `Vec<Submodule>`, or a [`Ran`].
    pub fn to<T: 'static>(&self, question: &str, says: impl FnOnce() -> Result<T, Refusal> + 'static) {
        self.0.borrow_mut().waiting.push((question.into(), Box::new(|| Box::new(says()))));
    }
    /// Called while something is said: that took all the time that this git had. Another one that the worker asks for has its own.
    pub fn takes_all_the_time(&self) {
        self.0.borrow_mut().is_late = true;
    }
    /// Simulate time used by git or another program sharing its deadline.
    pub fn time_left(&self, left: Duration) {
        self.0.borrow_mut().left = Some(left);
    }
    /// How much time each started program had.
    pub fn run_limits(&self) -> Vec<Duration> {
        self.0.borrow().limits.clone()
    }
    /// All that was asked since somebody looked, and what it was given to read: a patch, names, the message of a commit.
    pub fn asked(&self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut self.0.borrow_mut().asked)
    }
    /// Whether every answer was wanted.
    pub fn all_given(&self) -> bool {
        self.0.borrow().waiting.is_empty()
    }

    /// Right before it begins, `steps` can have something happen, as in the real one. (That asks oftener: before each program.)
    fn says<T: 'static>(&self, steps: &Steps, question: String, input: &[u8]) -> Result<T, Refusal> {
        let mut said = Err(refusal(GitError::Stopped));
        steps.through(&mut || {
            if steps.goes_on() {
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
        run.by(|run| {
            self.0.borrow_mut().limits.push(run.within);
            Ok(self.says(steps, format!("{}: {}", typed([run.folder.as_os_str()]), typed([&run.program].into_iter().chain(&run.args).map(OsStr::new))), b""))
        })?
    }
    pub(super) fn git(&self, steps: &Steps) -> impl Git + use<> {
        MadeUp { answers: self.clone(), steps: steps.clone(), is_late: Cell::default() }
    }
}

struct MadeUp {
    answers: Answers,
    steps: Steps,
    is_late: Cell<bool>,
}
impl MadeUp {
    fn answers<T: 'static>(&self, question: String, input: &[u8]) -> Result<T, Refusal> {
        if self.is_late.get() {
            return Err(refusal(GitError::TimedOut));
        }
        let said = self.answers.says(&self.steps, question, input);
        self.is_late.set(std::mem::take(&mut self.answers.0.borrow_mut().is_late));
        said
    }
    fn says<T: 'static>(&self, of: &Repository, question: &str, input: &[u8]) -> Result<T, Refusal> {
        self.answers(format!("{}: {question}", typed([of.work_tree().as_os_str()])), input)
    }
    /// (what git may not be asked is refused here, too)
    fn asks<C: Kind, T: 'static>(&self, of: &Repository, ask: &Ask<C>) -> Result<T, Refusal> {
        ask.check().map_err(refusal)?;
        self.says(of, &ask.typed(), ask.input())
    }
}
impl Git for MadeUp {
    fn remaining(&self) -> Duration {
        if self.is_late.get() { Duration::ZERO } else { self.answers.0.borrow().left.unwrap_or(Duration::MAX) }
    }
    fn find(&self, folder: &Place) -> Result<Option<Found>, Refusal> {
        self.answers(typed(["find".as_ref(), folder.path().as_os_str()]), b"")
    }
    fn submodules(&self, of: &Repository) -> Result<Vec<Submodule>, Refusal> {
        self.says(of, "submodules", b"")
    }
    fn ask(&self, of: &Repository, what: &Ask<git::Look>, most: usize) -> Result<Answer, Refusal> {
        let mut answer: Answer = self.asks(of, what)?;
        answer.code = answer.code.filter(|_| answer.out.len() <= most);
        answer.out.truncate(most);
        Ok(answer)
    }
    fn change(&self, of: &Repository, what: &Ask<Change>) -> Result<Did, Refusal> {
        self.asks(of, what)
    }
    fn clone_to(&self, of: &Repository, to: &Place, how: &CloneAs) -> Result<Cloned, Refusal> {
        how.check().map_err(refusal)?;
        let CloneAs { branch, at, borrows } = how;
        let options = branch.iter().map(|it| format!("--branch={it}")).chain(at.iter().map(|it| format!("--at={it}"))).chain(borrows.then(|| "--shared".into()));
        let options: Vec<_> = options.map(OsString::from).collect();
        self.says(of, &typed(["clone".as_ref(), to.path().as_os_str()].into_iter().chain(options.iter().map(OsString::as_os_str))), b"")
    }
    fn commit(&self, of: &Repository, message: &str) -> Result<Committed, Refusal> {
        self.says(of, "commit", message.as_bytes())
    }
}

/// A repository whose checkout is here, as `find` would say it.
pub fn repository(work_tree: &str) -> Repository {
    let git = format!("{work_tree}/.git");
    serde_json::from_value(serde_json::json!({ "work_tree": work_tree, "git_dir": git, "common_dir": git })).expect("a row that has one")
}
/// A checkout of the repository in `main`, which is another folder.
pub fn linked(work_tree: &str, main: &str) -> Repository {
    let common = format!("{main}/.git");
    let git = format!("{common}/worktrees/{}", work_tree.rsplit('/').next().unwrap_or_default());
    serde_json::from_value(serde_json::json!({ "work_tree": work_tree, "git_dir": git, "common_dir": common })).expect("a row that has one")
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
