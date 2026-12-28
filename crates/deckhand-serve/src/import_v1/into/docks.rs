//! Bring in existing dock folders by name, without inferring a right to remove anything in them.
use super::workspace::{SkippedItem, WorkspaceImportReport, push_unique, validate_candidate_place};
use crate::import_v1::read::{Not, V1, stores::Resource};
use deckhand_core::{
    engine::Cx,
    model::{Model, place::Place},
    workspace,
};
use deckhand_protocol::{
    command::{
        files::{DockMethod, DockResource, RecipeRow},
        library::{Inherited, ToolChoice},
    },
    id::{DockId, RecipeId},
    text::{FileArg, Line, Wall},
};
const FILE: &str = "dry_docks.json";
fn resources(model: &Model, root: Option<&Place>, items: &[Resource]) -> Option<Vec<DockResource>> {
    items
        .iter()
        .map(|item| {
            let method = match item.method.as_str() {
                "copy" => DockMethod::Copy,
                "clone" => DockMethod::Clone,
                "symlink" => DockMethod::Symlink,
                "worktree" => DockMethod::Worktree,
                _ => return None,
            };
            let source = validate_candidate_place(model, &item.source_path, true).ok()?;
            if let Some(root) = root
                && root.inside(&item.alias)?.told().as_str() != item.mount_path
            {
                return None;
            }
            let branch = if item.branch.is_empty() { None } else { Some(Line::new(&item.branch).ok()?) };
            Some(DockResource { method, source: FileArg::new(source.told().into_string()).ok()?, alias: Line::new(&item.alias).ok()?, branch })
        })
        .collect()
}
pub(super) fn stage(cx: &mut Cx<'_>, v1: &V1, report: &mut WorkspaceImportReport) {
    let stored = match &v1.stores.docks {
        Err(Not::Missing) => return,
        Err(_) => {
            push_unique(&mut report.names, FILE.into());
            report.unreadable.push(crate::import_v1::read::Lost { what: FILE.into(), why: "cannot read the dock definitions".into() });
            return;
        }
        Ok(stored) => stored,
    };
    if !stored.lost.is_empty() {
        push_unique(&mut report.names, FILE.into());
        report.unreadable.extend(stored.lost.iter().cloned());
    }
    let mut skip = |kind: &str, i: usize| {
        push_unique(&mut report.names, FILE.into());
        report.skipped.push(SkippedItem { what: format!("{FILE}: {kind}[{i}]"), why: "cannot verify this definition".into() });
    };
    for (i, r) in stored.it.recipes.iter().enumerate() {
        let mut bring = || {
            let mut tools = vec![];
            for raw in &r.tool_overrides {
                let (tool, mode) = raw.split_once('=')?;
                let set = match mode {
                    "on" => Inherited::On,
                    "off" => Inherited::Off,
                    _ => return None,
                };
                tools.push(ToolChoice { tool: Line::new(tool).ok()?, set });
            }
            let recipe = RecipeId::named(&r.id).ok()?;
            let row = RecipeRow {
                recipe,
                name: Line::new(&r.name).ok()?,
                resources: resources(cx.model, None, &r.resources)?,
                description: (!r.description.is_empty()).then(|| Line::cleaned(&r.description)),
                tools: (!tools.is_empty()).then_some(tools),
            };
            workspace::brings_recipe(cx, row).ok()
        };
        if bring().is_some() {
            report.recipes += 1;
        } else {
            skip("recipes", i);
        }
    }
    for (i, d) in stored.it.docks.iter().enumerate() {
        let mut bring = || {
            let id = DockId::named(&d.id).ok()?;
            let folder = validate_candidate_place(cx.model, &d.root_dir, true).ok()?;
            if d.id.contains('/') || cx.model.engine.data().inside(&format!("docks/{}", d.id))? != folder {
                return None;
            }
            let resources = resources(cx.model, Some(&folder), &d.resources)?;
            let recipe = if d.recipe_id.is_empty() { None } else { Some(RecipeId::named(&d.recipe_id).ok()?) };
            workspace::brings_dock(cx, id, Line::new(&d.name).ok()?, folder, Wall::at(d.created_at.saturating_mul(1000)), recipe, resources).ok()
        };
        if bring().is_some() {
            report.docks += 1;
        } else {
            skip("docks", i);
        }
    }
}
