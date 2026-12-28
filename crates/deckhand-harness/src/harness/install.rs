//! An install belongs to the copy on the checklist. Neither the click nor a restarted core supplies a command to run.

use std::time::Duration;

use deckhand_holder_wire::{
    ChildKey,
    launch::{Role, Size},
};
use deckhand_protocol::{
    caller::Placement,
    command::{
        agents::{AgentInstall, InstallAction},
        desk::OpenedReply,
    },
    error::{ErrorCode, Refusal},
    id::TabId,
    text::{HarnessId, Line},
    view::{InstallOffer, Installer},
};
use serde::{Deserialize, Serialize};

use super::{
    Facts, Harness, Harnesses, Sought, adapter,
    find::{self, Places, Shell},
    folders,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Id, Kind, Last},
        },
        on,
    },
    launch::{self, Env, For, LaunchPlan, MayRun, Owner, Spec},
    model::{Model, place::Place},
    terminal,
    views::See,
};

/// Sessions puts the install in a tab in the unit of its start, and closes that tab on dismissal.
pub struct InstallTabs(pub fn(&mut Cx<'_>, TabId, Option<ChildKey>) -> Result<(), Refusal>);

#[derive(Clone, Debug, PartialEq)]
struct CopyAt {
    at: Place,
    real: Place,
    id: Id,
    size: u64,
    written: i64,
}
fn executable(files: &mut dyn Files, at: &Place) -> Option<CopyAt> {
    let found = files.at(at, Last::Followed).ok()?;
    let it = found.is.filter(|it| it.kind == Kind::File && it.mode & 0o111 != 0 && it.mode & 0o6000 == 0)?;
    Some(CopyAt { at: at.clone(), real: found.real, id: it.id, size: it.size, written: it.written })
}

/// Only these words, from the manifest and the worker, can ever reach the terminal. None are shell code.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Plan {
    command: Line,
    update: bool,
    argv: Vec<String>,
    checks: Vec<CopyAt>,
    writable: Vec<Place>,
    absent: Vec<Place>,
}
pub(super) fn quote(word: &str) -> String {
    if !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-@=".contains(&b)) {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}
fn instruction(update: bool, what: &str) -> Plan {
    Plan { command: Line::cleaned(what), update, argv: vec![], checks: vec![], writable: vec![], absent: vec![] }
}
fn writable(files: &mut dyn Files, at: &Place) -> bool {
    files.at(at, Last::Followed).is_ok_and(|found| found.real == *at && found.is.is_some_and(|it| it.kind == Kind::Folder)) && files.writable(at)
}

/// An unknown layout is never an invitation to install a second copy. The manager must be the one beside this copy.
pub(super) fn plan(files: &mut dyn Files, places: &Places, facts: &Facts, saw: &Sought) -> Option<Plan> {
    let program = match saw {
        Sought::There(it) => Some(it),
        Sought::NotThere => None,
        Sought::Unsure(_) => return None,
    };
    let update = program.is_some();
    let manual = |text: &str| Some(instruction(update, text));
    let name = facts.program;
    if name == "agy" {
        return manual("https://antigravity.google/docs/getting-started");
    }
    let mut checks = vec![];
    let mut dirs = vec![];
    let mut absent = vec![];
    let (tool, args) = if let Some(program) = program {
        let current = executable(files, &program.at).filter(|it| it.id == program.is)?;
        let path = String::from(current.real.clone());
        let bin = program.at.folder()?;
        checks.push(current);
        if path.contains("/nix/store/") || path.contains("/.nix-profile/") {
            return manual(&format!("nix profile upgrade {name}"));
        }
        if path.contains("/mise/") || path.contains("/.asdf/") {
            return manual(&format!("Update {name} with its version manager: {path}"));
        }
        if path.contains("/yarn/") || path.contains("/.yarn/") {
            return manual(&format!("yarn global upgrade {}", facts.installs.npm.unwrap_or(name)));
        }
        if let Some(cask) = facts.installs.called.iter().find(|it| path.contains(&format!("/Caskroom/{it}/"))) {
            (bin.inside("brew")?, vec!["upgrade".into(), "--cask".into(), cask.to_string()])
        } else if facts.installs.versions.is_some_and(|root| path.contains(root)) && !matches!(name, "codex" | "copilot") {
            let mut args = vec!["update".into()];
            if name == "pi" {
                args.push("--self".into());
            }
            (program.at.clone(), args)
        } else if let Some(pkg) = facts.installs.npm
            && let Some((prefix, _)) = path.split_once(&format!("/lib/node_modules/{pkg}/"))
        {
            let root = Place::new(prefix).ok()?;
            let bin = root.inside("bin")?;
            dirs = vec![bin.clone(), root.inside("lib/node_modules")?];
            (bin.inside("npm")?, vec!["install".into(), "-g".into(), "--prefix".into(), prefix.into(), format!("{pkg}@latest")])
        } else if let Some(pkg) = facts.installs.npm
            && (path.contains("/.bun/") || path.contains("/pnpm/"))
        {
            let manager = if path.contains("/.bun/") { "bun" } else { "pnpm" };
            (bin.inside(manager)?, vec!["add".into(), "-g".into(), format!("{pkg}@latest")])
        } else {
            return manual(&format!("Update {name} the way you installed this copy: {path}"));
        }
    } else {
        let (manager, args) = if name == "copilot" {
            ("brew", vec!["install".into(), "--cask".into(), "copilot-cli".into()])
        } else {
            let pkg = facts.installs.npm?;
            ("npm", vec!["install".into(), "-g".into(), format!("{pkg}@latest")])
        };
        let mut tool = None;
        for bin in places.programs() {
            absent.push(bin.inside(name)?);
            if tool.is_none() {
                tool = executable(files, &bin.inside(manager)?).map(|it| it.at);
            }
        }
        let Some(tool) = tool else {
            return manual(&format!("{manager} {}", args.join(" ")));
        };
        (tool, args)
    };
    let argv: Vec<String> = std::iter::once(String::from(tool.clone())).chain(args).collect();
    let command = Line::new(argv.iter().map(|it| quote(it)).collect::<Vec<_>>().join(" ")).ok()?;
    let Some(manager) = executable(files, &tool) else {
        return manual(command.as_str());
    };
    if !dirs.iter().all(|dir| writable(files, dir)) || String::from(tool.clone()).contains(':') {
        return manual(command.as_str());
    }
    if !checks.contains(&manager) {
        checks.push(manager);
    }
    Some(Plan { command, update, argv, checks, writable: dirs, absent })
}

/// A last look in the terminal, after the holder's queue. Use system utilities, not a login profile or a manager shim.
const GUARD: &str = r#"set -eu
refuse() { printf '%s\n' 'The install could not be checked. Nothing ran. Check again.' >&2; exit 1; }
[ "$(/usr/bin/id -u)" -gt 0 ] && [ "$(/usr/bin/id -ru)" -gt 0 ] || refuse
check() {
    [ -x "$1" ] && [ ! -u "$1" ] && [ ! -g "$1" ] || refuse
    rp=/bin/realpath
    [ -x "$rp" ] || rp=/usr/bin/realpath
    actual=$("$rp" "$1") || refuse
    [ "$actual" = "$2" ] || refuse
    case "$(/usr/bin/uname)" in
        Darwin) id=$(/usr/bin/stat -Lf '%d:%i:%z:%m' "$1") || refuse ;;
        Linux) id=$(/usr/bin/stat -Lc '%d:%i:%s:%Y' "$1") || refuse ;;
        *) refuse ;;
    esac
    [ "$id" = "$3" ] || refuse
}
no=$(/usr/bin/mktemp -d "${TMPDIR:-/tmp}/deckhand-install.XXXXXXXX") || refuse
trap '/bin/rm -f "$no/sudo"; /bin/rmdir "$no"' EXIT
/bin/ln -s /usr/bin/false "$no/sudo" || refuse
[ -x "$no/sudo" ] || refuse
export SUDO_ASKPASS=/usr/bin/false
"#;
impl Plan {
    pub(super) fn launch(&self, home: Place, name: &str) -> LaunchPlan {
        use std::fmt::Write as _;
        assert!(!self.argv.is_empty() && !self.checks.is_empty());
        let mut script = GUARD.to_string();
        if !self.update {
            writeln!(script, "if command -v {} >/dev/null 2>&1; then refuse; fi", quote(name)).unwrap();
            for at in &self.absent {
                writeln!(script, "[ ! -x {} ] || refuse", quote(&String::from(at.clone()))).unwrap();
            }
        }
        for at in &self.writable {
            writeln!(script, "[ -w {} ] || refuse", quote(&String::from(at.clone()))).unwrap();
        }
        for it in &self.checks {
            writeln!(
                script,
                "check {} {} {}:{}:{}:{}",
                quote(&String::from(it.at.clone())),
                quote(&String::from(it.real.clone())),
                it.id.dev,
                it.id.ino,
                it.size,
                it.written.div_euclid(1_000_000_000)
            )
            .unwrap();
        }
        script.push_str("export PATH=\"$no:${1%/*}:$PATH\"\n[ \"$(command -v sudo)\" = \"$no/sudo\" ] || refuse\nprintf '%s\\n' \"$0\"\n\"$@\"\n");
        let args = ["-c".into(), script, self.command.to_string()].into_iter().chain(self.argv.clone()).collect();
        let env = Env { is_for: For::Nobody { path: None, passes: vec![] }, sets: Default::default() };
        let spec = Spec { program: Place::new("/bin/sh").unwrap(), args, folder: home, env };
        LaunchPlan { spec, role: Role::Terminal(Size { columns: 80, rows: 24, width: 0, height: 0 }), placement: Placement::Host, speaks: None }
    }
}

/// A new look retires the old offer even when its displayed words haven't changed.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Offer {
    target: Line,
    plan: Plan,
}
impl Offer {
    pub(super) fn new(cx: &mut Cx<'_>, plan: Plan) -> Self {
        Self { target: Line::cleaned(&cx.nonce()), plan }
    }
    pub(super) fn shown(&self, see: &See<'_>, harness: &HarnessId) -> InstallOffer {
        let copy = self.plan.checks.first().filter(|_| self.plan.update).and_then(|it| see.only_here(it.real.told()));
        let rule_cmd = if self.plan.update { super::rules::effective_update(see.model, harness, harness.as_str()) } else { super::rules::effective_install(see.model, harness, harness.as_str()) };
        let (command, runs_here) = match rule_cmd {
            Some(cmd) => (Line::cleaned(cmd), false),
            None => (self.plan.command.clone(), !self.plan.argv.is_empty()),
        };
        InstallOffer { item: Line::cleaned(harness.as_str()), target: self.target.clone(), command, update: self.plan.update, runs_here, copy }
    }
}
/// Surfaces an active rule's literal install or update command in `StartView` when no built-in plan exists.
pub(super) fn rule_offer(model: &Model, harness: &HarnessId, state: deckhand_protocol::view::StartState) -> Option<InstallOffer> {
    use deckhand_protocol::view::StartState;
    let (cmd, update) = match state {
        StartState::Missing => (super::rules::effective_install(model, harness, harness.as_str())?, false),
        StartState::TooOld | StartState::Ready => (super::rules::effective_update(model, harness, harness.as_str())?, true),
        StartState::Looking => return None,
    };
    Some(InstallOffer { item: Line::cleaned(harness.as_str()), target: Line::cleaned("rule"), command: Line::cleaned(cmd), update, runs_here: false, copy: None })
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The checklist changed. Nothing ran. Check again.")
}
fn agreed(see: &See<'_>, click: &AgentInstall) -> Result<Plan, Refusal> {
    let offer = find::offer(see.model, &click.harness).ok_or_else(stale)?;
    let shown = offer.shown(see, &click.harness);
    if !shown.runs_here
        || click.item.as_ref() != Some(&shown.item)
        || click.target.as_ref() != Some(&shown.target)
        || click.command.as_ref() != Some(&shown.command)
        || click.action != if shown.update { InstallAction::Update } else { InstallAction::Install }
    {
        return Err(stale());
    }
    Ok(offer.plan.clone())
}

#[derive(Debug, PartialEq)]
struct Check {
    adapter: &'static dyn Harness,
    places: Places,
    shell: Shell,
}
impl Work for Check {
    type Made = Option<Plan>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let facts = self.adapter.facts();
        let saw = find::now(outside.files(), &self.places, facts, &self.shell);
        Ok(plan(outside.files(), &self.places, facts, &saw))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Clicked(AgentInstall);
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Run {
    harness: HarnessId,
    tab: TabId,
    pub(super) child: ChildKey,
    closed: bool,
}

pub(super) fn busy(cx: &Cx<'_>) -> bool {
    let rows = &cx.model[Harnesses].installer;
    rows.has_unread() || cx.waiting::<Clicked>().next().is_some() || rows.get(&()).is_some_and(|it| launch::may_run(cx.model, it.child) != MayRun::No)
}
/// Whose installer has a terminal. The output stays there until the user dismisses it.
pub fn installer(model: &Model) -> Option<Installer> {
    let it = model[Harnesses].installer.get(&()).filter(|it| !it.closed)?;
    Some(Installer { harness: it.harness.clone(), tab: it.tab })
}
impl Handle<Harnesses> for AgentInstall {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<OpenedReply> {
        if busy(cx) || cx.waiting::<folders::Set>().next().is_some() {
            return Err(Refusal::new(ErrorCode::Busy, "Another install or folder change is under way."));
        }
        if self.action == InstallAction::Dismiss {
            let run = cx.model[Harnesses].installer.get(&()).filter(|it| Some(it.tab) == self.tab && it.harness == self.harness).ok_or_else(stale)?;
            (cx.model.given::<InstallTabs>().0)(cx, run.tab, None)?;
            return Ok(OpenedReply { tab: None }.into());
        }
        agreed(&cx.see(), &self)?;
        let adapter = adapter::of(cx.model, &self.harness)?;
        let check = Check { adapter, places: Places::of(cx.model, adapter.facts())?, shell: find::said(cx.model, &self.harness) };
        cx.wait(on::work(check), Clicked(self))
    }
}
impl Step for Clicked {
    type Came = Option<Plan>;
    type Reply = OpenedReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<OpenedReply> {
        let plan = agreed(&cx.see(), &self.0)?;
        if came?.as_ref() != Some(&plan) {
            return Err(stale());
        }
        if let Some(it) = cx.model[Harnesses].installer.get(&()) {
            if launch::may_run(cx.model, it.child) != MayRun::No {
                return Err(stale());
            }
            (cx.model.given::<InstallTabs>().0)(cx, it.tab, None)?;
        }
        let harness = self.0.harness;
        let name = adapter::of(cx.model, &harness)?.facts().program;
        let tab = cx.new_id();
        let child = launch::start(cx, Owner::Tab(tab), plan.launch(cx.model.engine.setup().home.clone(), name))?;
        cx.model[Harnesses].installer.insert((), Run { harness, tab, child, closed: false });
        terminal::shows(cx, tab, Some(child), true);
        (cx.model.given::<InstallTabs>().0)(cx, tab, Some(child))?;
        Ok(OpenedReply { tab: Some(tab) }.into())
    }
}

/// The session let go of its tab. Keep the reservation while the program might still be there.
pub fn installer_closed(cx: &mut Cx<'_>, tab: TabId) {
    if cx.model[Harnesses].installer.get(&()).is_none_or(|it| it.tab != tab) {
        return;
    }
    let it = cx.model[Harnesses].installer.change(&()).expect("the tab of the install");
    it.closed = true;
    let child = it.child;
    terminal::shows(cx, tab, None, true);
    launch::let_go(cx, child);
    if launch::may_run(cx.model, child) == MayRun::No {
        cx.model[Harnesses].installer.remove(&());
    }
}
pub(super) fn start(cx: &mut Cx<'_>) {
    if let Some(it) = cx.model[Harnesses].installer.get(&()) {
        if !it.closed {
            terminal::shows(cx, it.tab, Some(it.child), true);
        } else if launch::may_run(cx.model, it.child) == MayRun::No {
            cx.model[Harnesses].installer.remove(&());
        }
    }
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &launch::News) {
    let Some(it) = cx.model[Harnesses].installer.get(&()) else { return };
    match news {
        launch::News::Gone(child) if *child == it.child => {
            if it.closed {
                cx.model[Harnesses].installer.remove(&());
            }
            find::anew(cx);
        }
        _ => {}
    }
}
pub(super) fn check(model: &Model) {
    if let Some(run) = model[Harnesses].installer.get(&())
        && let Some(start) = model[launch::Launches].get(run.child)
    {
        assert_eq!(start.owner, Owner::Tab(run.tab));
        assert_eq!(start.speaker, Some(launch::Speaker::Script));
    }
}
