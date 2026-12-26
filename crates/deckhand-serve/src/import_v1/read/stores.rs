//! The stores that are one file of JSON each: a line in [`Stores`], and a table of the fields that v2 can use. Every other key is
//! named in `left`.

use std::collections::BTreeMap;
use std::path::Path;

use deckhand_files::read::Links;

use super::fields::{At, Told, stored, words};
use super::{Found, Kind, Lost, MIB, Unread, here, json_at};

/// Each with its file, whether v1 follows a link there, and the key of its version with the one that v1 reads.
macro_rules! stores {
    ($($(#[$about:meta])* $name:ident: $type:ty = $file:literal $links:ident $key:literal $version:expr $(, $then:expr)?;)*) => {
        pub const FILES: &[&str] = &[$($file),*];

        #[derive(Clone, Debug, PartialEq)]
        pub struct Stores { $($(#[$about])* pub $name: Found<$type>,)* }

        pub fn read(data: &Path) -> Stores {
            Stores { $($name: here(|at| {
                #[allow(unused_mut, reason = "only some have something to do afterwards")]
                let mut it: $type = json_at(&data.join($file), Kind { links: Links::$links, most: 4 * MIB, version: ($key, $version) }, at)?;
                $($then(&mut it, at);)?
                Ok(it)
            }),)* }
        }

        impl Stores {
            pub fn unread(&self, to: &mut Vec<Lost>) {
                $(self.$name.unread($file, to);)*
            }
            /// The keys that nobody took up, each with its file.
            pub fn left(&self) -> Vec<String> {
                let mut left = vec![];
                $(left.extend(self.$name.iter().flat_map(|here| &here.left).map(|key| format!("{}: {key}", $file)));)*
                left
            }
        }
        $(impl Unread for $type {})*
    };
}

stores! {
    project_harnesses: ProjectHarnesses = "project-harnesses.json" Refuse "v" Some(1);
    /// Rules of the user's, or of a plugin's, for how a harness is installed, updated and understood.
    overlays: Overlays = "harness-overlays.json" Refuse "v" Some(1);
    workspace_ids: WorkspaceIds = "workspace-ids.json" Follow "v" None;
    tools: Tools = "tool-catalog.json" Refuse "v" Some(1);
    templates: Templates = "setup-templates.json" Refuse "v" Some(1);
    docks: Docks = "dry_docks.json" Refuse "v" Some(1);
    /// What Deckhand wrote into each managed instruction file. One with other bytes has been edited since.
    instructions_applied: Evidence = "instruction-plans/evidence.json" Refuse "v" None;
    machines: Machines = "machines.json" Follow "v" None;
    /// The browsers that were paired. v2 pairs them again. (Their keys are in `left`: where they are, and nothing of them.)
    devices: Devices = "web-devices.json" Follow "v" None;
    services: Services = "services.json" Refuse "v" None, |it: &mut Services, at: &mut At| {
        at.retain("services", &mut it.services, "its definition isn't the one that was approved", Service::is_as_approved);
    };
    plugins: PluginStates = "mod-state.json" Refuse "v" Some(1);
    update: Update = "update.json" Follow "v" None;
    /// By the skill's name, as the next one. (So every key is a skill, and none says a version.)
    skill_files_trusted: BTreeMap<String, Trusted> = "skill-asset-manifests.json" Refuse "" None;
    skill_uses: BTreeMap<String, SkillUses> = "metrics/skill-stats.json" Refuse "" None;
    proposals: Proposals = "metrics/pending-proposals.json" Refuse "version" None;
    /// Those that the user turned down for good.
    rejections: Rejections = "metrics/rejected-proposals.json" Refuse "version" None;
}

words! {
    enum Mode { Inherit = "" | "inherit", On = "on", Off = "off", }
    enum Review { Approved = "approved", Waits = "needs_review", Rejected = "rejected", }
    enum OverlayStatus { Active = "active", Pending = "pending", }
    /// `Pinned`: what counts is the revision that the link names, not the newest.
    enum LinkMode { Live = "live", Pinned = "pinned", }
    /// `Blamed`: it failed too often, and v1 turned it off.
    enum Hold { None = "none", Disabled = "disabled", Blamed = "blamed", }
}

stored! {
    struct ProjectHarnesses {
        /// `None`, here and in the lists below: one that can't be read. **What it turned off isn't on.**
        choices: Vec<Option<ProjectHarness>>,
    }
    struct ProjectHarness {
        /// The project's folder, as in every store here.
        workspace: Told<String>,
        harness: Told<String>,
        /// Its folder. Empty: the usual one.
        account: Told<String>,
        model: Told<String>,
        thinking: Told<String>,
        flags: Told<String>,
    }

    struct Overlays {
        overlays: Vec<Overlay>,
    }
    struct Overlay {
        overlay_id: String,
        /// `user` or `mod`. Empty, from before there was one: a `mod_id` says whose it is.
        owner_kind: String,
        mod_id: String,
        harness: String,
        row_id: String,
        status: Told<OverlayStatus>,
        min_version: String,
        install_cmd: String,
        update_cmd: String,
        /// If there is one, it counts instead of the command above: this is what was approved.
        expanded_install_cmd: Option<Told<String>>,
        expanded_update_cmd: Option<Told<String>>,
        why: String,
        created_ts: i64,
        status_rules: Vec<StatusRule>,
    }
    struct StatusRule {
        match_text: String,
        target_status: String,
    }

    struct WorkspaceIds {
        entries: Vec<WorkspaceId>,
    }
    struct WorkspaceId {
        id: i64,
        path: String,
    }

    struct Tools {
        /// Only what is on here or in the project, for all projects that don't say otherwise.
        managed_only: Told<bool>,
        defs: Vec<Tool>,
        globals: Vec<Option<ToolChoice>>,
        workspaces: Vec<Option<ProjectTools>>,
    }
    struct Tool {
        id: String,
        name: String,
        kind: String,
        owner: String,
        origin: String,
        version: String,
        /// Empty: it is for all.
        project: Told<String>,
        /// Where it may be used, as the next two. An empty list is everywhere.
        harnesses: Told<Vec<String>>,
        projects: Told<Vec<String>>,
        models: Told<Vec<String>>,
        review_required: Told<bool>,
        review: Told<Review>,
        locked: Told<bool>,
        default_on: Told<bool>,
        invalid: Told<bool>,
    }
    struct ToolChoice {
        id: Told<String>,
        mode: Told<Mode>,
        origin: String,
    }
    struct ProjectTools {
        key: Told<String>,
        managed_only: Told<Mode>,
        tools: Vec<Option<ToolChoice>>,
    }

    struct Templates {
        templates: Vec<Template>,
        links: Vec<Option<TemplateLink>>,
    }
    struct Template {
        id: String,
        rev: i64,
        name: String,
        harness: String,
        model: String,
        selections: Vec<Option<Selection>>,
        provenance: Provenance,
        /// The earlier revisions, which pinned links need.
        history: Vec<Revision>,
    }
    struct Provenance {
        /// The project's folder.
        created_from: String,
    }
    struct Selection {
        id: Told<String>,
        mode: Told<Mode>,
    }
    struct Revision {
        rev: i64,
        selections: Vec<Option<Selection>>,
    }
    struct TemplateLink {
        project_id: Told<String>,
        template_id: Told<String>,
        mode: Told<LinkMode>,
        pinned_rev: i64,
        /// Without it a project seems to lack changes that it has.
        applied_rev: i64,
        overrides: Vec<Option<Selection>>,
    }

    struct Docks {
        docks: Vec<Dock>,
        recipes: Vec<Recipe>,
    }
    struct Dock {
        id: String,
        name: String,
        /// It is never moved: worktrees and conversations say where they are.
        root_dir: String,
        recipe_id: String,
        created_at: i64,
        last_opened_at: i64,
        resources: Vec<Resource>,
    }
    struct Recipe {
        id: String,
        name: String,
        description: String,
        /// (without the last two of its fields)
        resources: Vec<Resource>,
        /// `<tool>=on` or `=off`.
        tool_overrides: Vec<String>,
    }
    struct Resource {
        alias: String,
        method: String,
        source_path: String,
        branch: String,
        mount_path: String,
        made_branch: bool,
    }

    struct Evidence {
        targets: Vec<Applied>,
    }
    struct Applied {
        harness: String,
        /// Empty: for all projects.
        workspace: String,
        destination: String,
        digest: String,
        change_id: i64,
        status: String,
        error: String,
        ts: i64,
        sources: Vec<Source>,
    }
    struct Source {
        path: String,
        /// Empty: it wasn't there.
        digest: String,
    }

    struct Machines {
        machines: Vec<Machine>,
    }
    struct Machine {
        /// v1's own name for it, also in other stores.
        no: i64,
        name: String,
        target: String,
        os: String,
        arch: String,
        via: String,
    }
    struct Devices {
        devices: Vec<Device>,
    }
    struct Device {
        name: String,
    }

    struct Services {
        services: Vec<Service>,
    }
    struct Service {
        id: String,
        /// Of what was approved: `toml` and `argv0`.
        hash: String,
        argv0: String,
        stopped_by_user: Told<bool>,
        restarts: i64,
        last_exit: Option<Exit>,
        /// What may still run, now and from before.
        instance: Option<Process>,
        previous: Option<Process>,
        /// All of its `service.toml` as it was approved, with when it starts.
        toml: String,
    }
    struct Exit {
        code: i64,
        signal: i64,
    }
    struct Process {
        pid: i64,
        pgid: i64,
        start_time: i64,
    }

    struct PluginStates {
        mods: BTreeMap<String, PluginState>,
    }
    struct PluginState {
        /// Of its `mod.toml`, its worker and the scripts in `ui/`. Empty: it wasn't approved.
        approved_hash: Told<String>,
        hold: Told<Hold>,
        archived: Told<bool>,
        last_error: String,
        use_count: i64,
        error_count_total: i64,
        total_ms: i64,
        first_seen_ts: i64,
        last_used_ts: i64,
        /// What it was meant to make better, before it and now. Below 0: nobody measured it.
        baseline_metric: f64,
        current_metric: f64,
    }

    struct Update {
        /// Whether Deckhand may look for updates by itself. Not there: it may.
        checks: Option<Told<bool>>,
        /// Where the app before this one is, and which version put it there.
        backup: String,
        backup_for: String,
    }

    /// The files beside a `SKILL.md` that the user allowed.
    struct Trusted {
        manifest_sha256: Told<String>,
    }
    struct SkillUses {
        usage_count: i64,
        last_used_ts: i64,
        first_seen_ts: i64,
        /// A draft of this version is active, if this is still its file. v1 left that as it was.
        graduated_version: i64,
        draft_hash: String,
    }

    struct Proposals {
        proposals: Vec<Proposal>,
    }
    struct Proposal {
        id: String,
        /// v1 acts on `customization` only, and keeps the others.
        kind: String,
        signature: String,
        scope_key: String,
        /// Empty: all, as for the next two.
        scope_projects: Told<String>,
        scope_harnesses: Told<String>,
        scope_models: Told<String>,
        session_id: String,
        summary: String,
        why: String,
        /// In how many conversations it came up.
        seen_sessions: i64,
        similar_to: String,
        conflict_note: String,
        custom_cmd_type: String,
        custom_cmd_json: String,
        created_ts: i64,
    }
    struct Rejections {
        entries: Vec<Rejection>,
    }
    struct Rejection {
        id: String,
        /// By these three a proposal is known again.
        signature: String,
        target_surface: String,
        scope_key: String,
        summary: String,
        reason: String,
        created_ts: i64,
    }
}

impl Service {
    fn is_as_approved(&self) -> bool {
        let approved = format!("deckhand-service-v1\0{}:{}\0argv0\0{}", self.toml.len(), self.toml, self.argv0);
        self.hash == super::ledger::hash(&approved)
    }
}
