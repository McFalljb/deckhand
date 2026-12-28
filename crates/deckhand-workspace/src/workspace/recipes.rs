//! Recipes are wishes, not observations. The sources need only exist when a dock is actually made.

use super::{Workspace, docks, place, worktrees};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::place::Place,
    views::See,
};
use deckhand_protocol::{
    command::{
        desk::Done,
        files::{DockList, DockListReply, DockMethod, DockRecipeDelete, DockRecipeSave, DockResource, RecipeReply, RecipeRow},
    },
    error::{ErrorCode, Refusal},
    id::RecipeId,
    text::{FileArg, FileKind, Line},
};
use std::collections::BTreeSet;

pub fn bad(why: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}
pub fn name(name: &Line) -> Result<Line, Refusal> {
    let text = name.as_str().trim();
    if text.is_empty() || text.len() > 120 {
        return Err(bad("Give the dock or recipe a name of at most 120 bytes."));
    }
    Ok(Line::cleaned(text))
}
pub fn slug(name: &Line, default: &str, n: usize) -> String {
    let base = name.as_str().split(|c: char| !c.is_ascii_alphanumeric()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-").to_ascii_lowercase();
    let base = if base.is_empty() { default } else { &base[..base.len().min(48)] };
    if n == 1 { base.into() } else { format!("{base}-{n}") }
}
pub fn validate(resources: &mut [DockResource]) -> Result<(), Refusal> {
    if !(1..=32).contains(&resources.len()) {
        return Err(bad("Give the dock or recipe 1 to 32 resources."));
    }
    let mut names = BTreeSet::new();
    for it in resources {
        let alias = it.alias.as_str().trim();
        if alias.is_empty()
            || alias.len() > 64
            || alias.starts_with(['.', '-'])
            || alias.contains("..")
            || !alias.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            || !names.insert(alias.to_ascii_lowercase())
        {
            return Err(bad("Give each resource its own simple folder name, at most 64 bytes."));
        }
        it.alias = Line::cleaned(alias);
        if it.branch.as_ref().is_some_and(|branch| !matches!(it.method, DockMethod::Worktree | DockMethod::Clone) || !worktrees::branch_ok(branch.as_str())) {
            return Err(bad("Give a valid branch for a clone or worktree only."));
        }
        if !matches!(it.source.kind(), FileKind::Whole(_)) {
            return Err(bad("Name the source by its whole path."));
        }
    }
    Ok(())
}
impl Handle<Workspace> for DockRecipeSave {
    fn run(mut self, cx: &mut Cx<'_>) -> Outcome<RecipeReply> {
        let name = checked_recipe(&mut self)?;
        let rows = &mut cx.model[Workspace].recipes;
        let recipe = match self.recipe {
            Some(id) if rows.get(&id).is_some() => id,
            Some(_) => return Err(place::missing()),
            None if rows.len() >= 256 => return Err(bad("There are already 256 recipes.")),
            None => (1..=257).filter_map(|n| RecipeId::named(&slug(&name, "recipe", n)).ok()).find(|id| rows.find(id).is_none()).ok_or_else(place::taken)?,
        };
        rows.insert(recipe.clone(), RecipeRow { recipe: recipe.clone(), name, resources: self.resources, description: self.description, tools: self.tools });
        Ok(RecipeReply { recipe }.into())
    }
}
impl Handle<Workspace> for DockRecipeDelete {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model[Workspace].recipes.remove(&self.recipe).ok_or_else(place::missing)?;
        Ok(Done {}.into())
    }
}
pub fn resource(see: &See<'_>, spec: &DockResource) -> DockResource {
    let mut resource = spec.clone();
    if see.is_elsewhere() {
        resource.source = Place::new(spec.source.as_str()).ok().and_then(|at| see.file_of(&at)).unwrap_or_else(|| FileArg::new(spec.alias.as_str()).expect("an alias"));
    }
    resource
}
pub fn list(see: &See<'_>, query: Option<&Line>) -> DockListReply {
    let query = query.map_or_else(String::new, |line| line.as_str().to_lowercase());
    let matches = |id: String, name: &Line, extra: String, items: &[DockResource]| {
        let mut text = format!("{id} {name} {extra}");
        for it in items {
            text.push_str(&format!(" {} {:?}", it.alias, it.method))
        }
        let text = text.to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    };
    let docks = see.model[Workspace]
        .docks
        .iter()
        .filter(|(id, row)| matches(id.to_string(), &row.name, row.recipe.as_ref().map(ToString::to_string).unwrap_or_default(), &row.resources))
        .map(|(id, row)| docks::row(see, id, row))
        .collect();
    let recipes = see.model[Workspace]
        .recipes
        .iter()
        .filter(|(id, row)| matches(id.to_string(), &row.name, row.description.as_ref().map(ToString::to_string).unwrap_or_default(), &row.resources))
        .map(|(_, row)| RecipeRow { resources: row.resources.iter().map(|it| resource(see, it)).collect(), ..row.clone() })
        .collect();
    DockListReply { docks, recipes }
}
impl Handle<Workspace> for DockList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DockListReply> {
        Ok(list(&cx.see(), self.query.as_ref()).into())
    }
}

fn checked_recipe(save: &mut DockRecipeSave) -> Result<Line, Refusal> {
    let name = name(&save.name)?;
    validate(&mut save.resources)?;
    if save.description.as_ref().is_some_and(|it| it.as_str().len() > 2000) {
        return Err(bad("A recipe description may have 2,000 bytes."));
    }
    let mut tools = BTreeSet::new();
    if save.tools.iter().flatten().any(|it| it.tool.as_str().trim().is_empty() || !tools.insert(&it.tool)) {
        return Err(bad("Name each tool once."));
    }

    Ok(name)
}
pub fn brings_recipe(cx: &mut Cx<'_>, mut row: RecipeRow) -> Result<(), Refusal> {
    let mut save = DockRecipeSave { recipe: None, name: row.name, resources: row.resources, description: row.description.clone(), tools: row.tools.clone() };
    row.name = checked_recipe(&mut save)?;
    row.resources = save.resources;
    let table = &mut cx.model[Workspace].recipes;
    if table.len() >= 256 || table.find(&row.recipe).is_some() {
        return Err(place::taken());
    }
    table.insert(row.recipe.clone(), row);
    Ok(())
}
