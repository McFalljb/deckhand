//! `deckhand check`: everything the shell reads, without a window.

use std::{collections::BTreeMap, path::Path, rc::Rc};

use gpui_kit::{AnyElement, App, IntoElement as _, Window, div};

use crate::{
    files, layout,
    provider::{Link, Provider, Sources, own_sources},
    shell::{Shell, check_theme, key_sources},
    surface::{HostApi, SurfaceHost, SurfaceMount},
    trust::{Origin, Request, Trust},
};

/// What [`Shell::check`] found.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Report {
    /// The files that are right, as `defaults/keys.json` or `ui/panels/mine`.
    pub good: Vec<String>,
    /// The others, and why.
    pub problems: BTreeMap<String, String>,
}

impl Report {
    fn add(&mut self, name: String, result: Result<(), String>) {
        match result {
            Ok(()) => self.good.push(name),
            Err(why) => drop(self.problems.insert(name, why)),
        }
    }
}

/// Runs nothing: a script that is only loaded has no event to ask anything in.
struct Nobody;

impl SurfaceHost for Nobody {
    fn mount_surface(&self, _: SurfaceMount, _: &mut Window, _: &mut App) -> AnyElement {
        div().into_any_element()
    }
}

impl HostApi for Nobody {
    fn send(&self, _: u64, _: Request, _: &mut App) {}

    fn run_action(&self, _: &'static deckhand_kit::ActionSpec, _: Origin, _: &mut App) {}

    fn pick_folder(&self, _: crate::Chosen, _: &mut App) {}

    fn copy_files(&self, _: Vec<String>, _: &mut App) {}

    fn copy_secret(&self, _: String, _: &mut App) {}

    fn copied_files(&self, _: crate::Copied, _: &mut App) {}

    fn look(&self, _: serde_json::Value, _: crate::Finds, _: &mut App) {}
    fn replace(&self, _: serde_json::Value, _: crate::Finds, _: &mut App) {}
    fn git(&self, _: serde_json::Value, _: crate::Finds, _: &mut App) {}
}

impl Shell {
    /// Reads the window's own files and the user's: every theme, layout, keys file and manifest, and
    /// loads every panel's script (its modules resolve, its top level runs, it exports a view).
    pub fn check(defaults_dir: &Path, user_dir: Option<&Path>) -> Report {
        let mut report = Report::default();
        let defaults = match files::read(defaults_dir) {
            Ok(files) => files,
            Err(error) => {
                report.add("defaults".into(), Err(error.to_string()));
                return report;
            }
        };
        for name in ["layouts/main.json", "keys.json", "lib/store.js"] {
            if !defaults.contains_key(name) {
                report.add(format!("defaults/{name}"), Err("it is not there".into()));
            }
        }
        check(&mut report, "defaults", Trust::Bundled, &defaults, None);
        match user_dir.map(files::read) {
            Some(Ok(user)) => check(&mut report, "ui", Trust::User, &user, Some(&defaults)),
            Some(Err(error)) => report.add("ui".into(), Err(error.to_string())),
            None => {}
        }
        report
    }
}

fn check(report: &mut Report, root: &str, trust: Trust, files: &Sources, shipped: Option<&Sources>) {
    for (name, source) in files::themes(files) {
        report.add(format!("{root}/{name}.json"), check_theme(name, source));
    }
    for (name, source) in files.iter().filter(|(name, _)| name.starts_with("layouts/")) {
        report.add(format!("{root}/{name}"), layout::Layout::parse(source).map(drop));
    }
    if key_sources(files).next().is_some() {
        let keys = shipped.into_iter().flat_map(key_sources).chain(key_sources(files));
        report.add(format!("{root}/keys.json"), crate::keys::Keys::parse(keys).map(drop));
    }

    let own = Rc::new(own_sources(files, shipped.unwrap_or(files)));
    let provider = Provider::new(trust, shipped.unwrap_or(files), &Link::new(Rc::new(Nobody)));
    let panels = layout::panels(files);
    let provider = match provider {
        Ok(provider) => provider,
        Err(error) => return report.add(format!("{root}/lib"), Err(format!("{error:#}"))),
    };
    for (name, manifest) in panels {
        let path = format!("panels/{name}/panel.json");
        let manifest = manifest.or(shipped.and_then(|files| files.get(&path))).ok_or("it has no panel.json that names its slot".to_string());
        let manifest = manifest.and_then(|source| layout::Manifest::parse(source).map_err(|why| format!("panel.json: {why}")));
        let loaded = provider.load(&own, &format!("panels/{name}/main.js")).map(drop).map_err(|error| format!("{error:#}"));
        report.add(format!("{root}/panels/{name}"), manifest.and(loaded));
    }
}
