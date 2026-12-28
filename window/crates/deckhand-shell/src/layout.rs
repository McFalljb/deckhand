//! `layouts/main.json`, where the slots are, and `panels/<name>/panel.json`, which slot a panel is in.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

/// Every slot there is. The names are frozen: panels and mods say them.
pub const SLOTS: [&str; 8] = ["sidebar", "work", "inspector", "ide", "overlays", "status_bar", "update_bar", "kit_gallery"];

/// The window's arrangement.
#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub name: String,
    /// When given, all of [`SLOTS`]: it is there to be read.
    #[serde(default)]
    slots: Vec<String>,
    pub root: Node,
    /// Slots over the whole window, the last on top.
    #[serde(default)]
    pub layers: Vec<Node>,
}

/// A slot, or a row or a column of more.
#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    slot: Option<String>,
    row: Option<Vec<Node>>,
    column: Option<Vec<Node>>,
    /// It takes the room the others leave.
    #[serde(default)]
    pub grow: bool,
    /// Its width in a row, its height in a column. Without one it is as large as what is in it.
    size: Option<Size>,
    /// Shown only while this is true: one of [`FIELDS`] (`navigation.left_open`) or the window's own
    /// (`ui.ide_open`, and `ui.inspector_shown`, which it works out itself), `!` before it for the opposite.
    when: Option<String>,
    /// It stays there while `when` is not so, this large: the panel in it draws what fits.
    collapsed_size: Option<f32>,
    /// The panels of its slot are each over the last, as large as the slot, not below each other. It
    /// needs a size or `grow`: nothing in it says how large it is. When omitted, `work` defaults to true
    /// so user layouts without `"stack"` keep the workspace at full height under Jobs/Mods/Atlas.
    #[serde(default)]
    stack: Option<bool>,
}

#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(untagged)]
enum Size {
    Fixed(f32),
    /// A field that holds it, as `when` names one.
    Bound {
        from: String,
        default: f32,
        min: f32,
        max: f32,
    },
}

pub enum Kind<'a> {
    Slot(&'a str),
    Row(&'a [Node]),
    Column(&'a [Node]),
}

impl Node {
    pub fn kind(&self) -> Kind<'_> {
        match (&self.slot, &self.row, &self.column) {
            (Some(slot), ..) => Kind::Slot(slot),
            (_, Some(row), _) => Kind::Row(row),
            (.., column) => Kind::Column(column.as_deref().unwrap_or_default()),
        }
    }

    /// Whether this slot stacks its panels over each other instead of dividing height.
    pub fn is_stacked(&self) -> bool {
        self.stack.unwrap_or_else(|| matches!(self.kind(), Kind::Slot("work")))
    }

    /// `look` finds a field by its path.
    pub fn shown(&self, look: &impl Fn(&str) -> Option<Value>) -> bool {
        let Some(when) = &self.when else { return true };
        let (path, want) = when.strip_prefix('!').map_or((when.as_str(), true), |path| (path, false));
        (look(path) == Some(Value::Bool(true))) == want
    }

    /// Whether it is drawn, and has a place for `slot` that is.
    fn shows(&self, slot: &str, look: &impl Fn(&str) -> Option<Value>) -> bool {
        self.shown(look)
            && match self.kind() {
                Kind::Slot(own) => own == slot,
                Kind::Row(nodes) | Kind::Column(nodes) => nodes.iter().any(|node| node.shows(slot, look)),
            }
    }

    /// `None` with a `collapsed_size`: it is not drawn. `Some(None)`: it is as large as what is in it.
    pub fn room(&self, look: &impl Fn(&str) -> Option<Value>) -> Option<Option<f32>> {
        if self.shown(look) { Some(self.size(look)) } else { self.collapsed_size.map(Some) }
    }

    /// The field its size is from, that size at first, and the least and the most it may be.
    pub fn bound(&self) -> Option<(&str, f32, [f32; 2])> {
        match self.size.as_ref()? {
            Size::Fixed(_) => None,
            Size::Bound { from, default, min, max } => Some((from, *default, [*min, *max])),
        }
    }

    fn size(&self, look: &impl Fn(&str) -> Option<Value>) -> Option<f32> {
        Some(match self.size.as_ref()? {
            Size::Fixed(size) => *size,
            Size::Bound { from, default, min, max } => look(from).and_then(|v| v.as_f64()).filter(|v| *v > 0.).map_or(*default, |v| v as f32).clamp(*min, *max),
        })
    }

    fn fields<'a>(&'a self, into: &mut Vec<&'a str>) {
        into.extend(self.when.as_deref().map(|when| when.strip_prefix('!').unwrap_or(when)));
        if let Some(Size::Bound { from, .. }) = &self.size {
            into.push(from);
        }
        if let Kind::Row(nodes) | Kind::Column(nodes) = self.kind() {
            nodes.iter().for_each(|node| node.fields(into));
        }
    }

    fn check(&self, seen: &mut BTreeSet<String>) -> Result<(), String> {
        if [self.slot.is_some(), self.row.is_some(), self.column.is_some()].into_iter().filter(|given| *given).count() != 1 {
            return Err("a node needs one of `slot`, `row` and `column`".into());
        }
        if let Some(when) = &self.when {
            path(when.strip_prefix('!').unwrap_or(when))?;
        }
        if self.collapsed_size.is_some_and(|size| size <= 0. || self.when.is_none()) {
            return Err("a `collapsed_size` is more than 0, and for a node with a `when`".into());
        }
        if self.stack.is_some() && self.slot.is_none() {
            return Err("a `stack` is for a `slot`".into());
        }
        match &self.size {
            Some(Size::Fixed(size)) if *size <= 0. => return Err(format!("a size of {size}")),
            Some(Size::Bound { from, default, min, max }) => {
                path(from)?;
                if !(*min > 0. && min <= default && default <= max) {
                    return Err(format!("the size from {from} needs 0 < min <= default <= max"));
                }
            }
            _ => {}
        }
        match self.kind() {
            Kind::Slot(slot) if !SLOTS.contains(&slot) => Err(format!("there is no slot `{slot}`; the slots are {}", SLOTS.join(", "))),
            Kind::Slot(slot) if !seen.insert(slot.into()) => Err(format!("the slot `{slot}` is there twice")),
            Kind::Slot(_) => Ok(()),
            Kind::Row(nodes) | Kind::Column(nodes) => nodes.iter().try_for_each(|node| node.check(seen)),
        }
    }
}

/// What of the core's views a layout can go by.
pub(crate) const FIELDS: [&str; 6] = ["navigation.left_open", "navigation.right_open", "navigation.left_width", "navigation.right_width", "navigation.drawer_width", "desk.atlas_open"];

fn path(path: &str) -> Result<(), String> {
    if FIELDS.contains(&path) || path.strip_prefix("ui.").is_some_and(|field| !field.is_empty()) {
        return Ok(());
    }
    Err(format!("`{path}` is nothing that a layout can go by: that is `ui.` and a field of the window's own, or {}", FIELDS.join(", ")))
}

impl Layout {
    /// Plugin layouts arrange content, never the window's layers. A width is also a write
    /// target, so a readable field is not automatically safe to use in a resize handle.
    pub(crate) fn plugin(source: &str) -> Result<Self, String> {
        fn content(node: &Node, row: bool) -> Result<(), String> {
            if let Some(when) = &node.when
                && !matches!(when.strip_prefix('!').unwrap_or(when), "navigation.left_open" | "ui.inspector_shown" | "ui.ide_open")
            {
                return Err(format!("a plugin layout cannot follow {when}"));
            }
            if let Some((from, _, [min, max])) = node.bound() {
                let allowed = match (node.kind(), from) {
                    (Kind::Slot("sidebar"), "navigation.left_width") => min >= 200. && max <= 480.,
                    (Kind::Slot("ide"), "ui.ide_width") => min >= 200. && max <= 560.,
                    (Kind::Slot("inspector"), "navigation.right_width") => min >= 240. && max <= 560.,
                    _ => false,
                };
                if !row || !allowed {
                    return Err(format!("a plugin layout cannot resize {from} here"));
                }
            }
            if matches!(node.size, Some(Size::Fixed(n)) if !n.is_finite()) || node.collapsed_size.is_some_and(|n| !n.is_finite()) {
                return Err("a size must be finite".into());
            }
            match node.kind() {
                Kind::Slot("sidebar" | "ide" | "work" | "inspector" | "status_bar") => Ok(()),
                Kind::Slot(slot) => Err(format!("{slot} belongs to the window")),
                Kind::Row(nodes) | Kind::Column(nodes) => {
                    if nodes.is_empty() {
                        return Err("an empty row or column".into());
                    }
                    nodes.iter().try_for_each(|child| content(child, node.row.is_some()))
                }
            }
        }
        let layout = Self::parse(source)?;
        if !layout.layers.is_empty() {
            return Err("the window owns the layers above a plugin layout".into());
        }
        content(&layout.root, false)?;
        Ok(layout)
    }

    pub fn parse(source: &str) -> Result<Self, String> {
        let this: Self = serde_json::from_str(source).map_err(|error| error.to_string())?;
        let mut seen = BTreeSet::new();
        std::iter::once(&this.root).chain(&this.layers).try_for_each(|node| node.check(&mut seen))?;
        if !this.slots.is_empty() && this.slots.iter().map(String::as_str).collect::<BTreeSet<_>>() != BTreeSet::from(SLOTS) {
            return Err(format!("`slots` is not {}", SLOTS.join(", ")));
        }
        Ok(this)
    }

    /// Every field it follows, as [`Node::shown`] and [`Node::size`] look for them.
    pub fn fields(&self) -> Vec<&str> {
        let mut fields = Vec::new();
        std::iter::once(&self.root).chain(&self.layers).for_each(|node| node.fields(&mut fields));
        fields
    }

    /// Whether `slot` is over the whole window now.
    pub fn covers(&self, slot: &str, look: &impl Fn(&str) -> Option<Value>) -> bool {
        self.layers.iter().any(|node| node.shows(slot, look))
    }

    /// How wide a row draws `slot` once it is shown.
    pub fn width_of(&self, slot: &str, look: &impl Fn(&str) -> Option<Value>) -> Option<f32> {
        fn node<'a>(of: &'a Node, slot: &str) -> Option<&'a Node> {
            match of.kind() {
                Kind::Slot(own) => (own == slot).then_some(of),
                Kind::Row(nodes) | Kind::Column(nodes) => nodes.iter().find_map(|one| node(one, slot)),
            }
        }
        node(&self.root, slot)?.size(look)
    }

    /// The slots it has a place for.
    pub fn placed(&self) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        for node in std::iter::once(&self.root).chain(&self.layers) {
            node.check(&mut seen).expect("a parsed layout is valid");
        }
        seen
    }
}

/// `panel.json`.
#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub slot: String,
    /// Panels of one slot are in this order, then by name.
    #[serde(default)]
    pub order: i32,
    /// Its height, when it shares its slot. Those without one share what is left.
    pub height: Option<f32>,
    /// It isn't on the core's views and commands yet, so it isn't started: it could only fail. Whoever moves it takes this out.
    #[serde(default)]
    pub not_yet: bool,
}

impl Manifest {
    pub fn parse(source: &str) -> Result<Self, String> {
        let this: Self = serde_json::from_str(source).map_err(|error| error.to_string())?;
        if !SLOTS.contains(&this.slot.as_str()) {
            return Err(format!("there is no slot `{}`; the slots are {}", this.slot, SLOTS.join(", ")));
        }
        Ok(this)
    }
}

/// The panels among `files` (paths from the root), each with its manifest's source, if it has one.
pub(crate) fn panels(files: &BTreeMap<String, String>) -> BTreeMap<&str, Option<&String>> {
    let names = files.keys().filter_map(|path| path.strip_prefix("panels/")?.strip_suffix("/main.js").filter(|name| !name.contains('/')));
    names.map(|name| (name, files.get(&format!("panels/{name}/panel.json")))).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SHIPPED: &str = include_str!("../../../defaults/layouts/main.json");

    #[test]
    fn the_shipped_layout_places_every_slot() {
        let layout = Layout::parse(SHIPPED).unwrap();
        assert_eq!(layout.placed(), SLOTS.map(String::from).into());
        assert_eq!(layout.slots, SLOTS, "in the frozen order");
        assert_eq!(layout.name, "main");
    }

    #[test]
    fn plugin_layouts_bind_only_the_baseline_visibility_and_widths() {
        let layout = |node: Value| Layout::plugin(&json!({"name":"mine", "root":{"row":[node]}}).to_string());
        for (slot, visible, width) in
            [("sidebar", "navigation.left_open", "navigation.left_width"), ("ide", "ui.ide_open", "ui.ide_width"), ("inspector", "ui.inspector_shown", "navigation.right_width")]
        {
            let mut node = json!({"slot":slot,"when":format!("!{visible}"),"size":{"from":width,"default":280,"min":240,"max":480}});
            assert!(layout(node.clone()).is_ok());
            for field in ["ui.job_form", "ui.settings_open", "navigation.drawer_width", visible] {
                node["size"]["from"] = json!(field);
                assert!(layout(node.clone()).is_err(), "{field}");
            }
            for field in ["ui.job_form", "navigation.right_open", "desk.atlas_open", width] {
                assert!(layout(json!({"slot":slot,"when":field})).is_err(), "{field}");
            }
        }
        for slot in ["overlays", "kit_gallery", "update_bar"] {
            assert!(layout(json!({"slot":slot})).is_err());
        }
        assert!(Layout::plugin(r#"{"name":"tiny","root":{"slot":"work"},"layers":[{"slot":"sidebar"}]}"#).is_err());
    }

    #[test]
    fn a_layout_that_is_wrong_says_how() {
        for (root, why) in [
            (json!({}), "one of"),
            (json!({"slot": "work", "row": []}), "one of"),
            (json!({"slot": "nowhere"}), "no slot `nowhere`"),
            (json!({"row": [{"slot": "work"}, {"column": [{"slot": "work"}]}]}), "twice"),
            (json!({"slot": "work", "when": "open"}), "`open`"),
            (json!({"slot": "work", "size": 0}), "size"),
            (json!({"slot": "work", "size": {"from": "ui.b", "default": 5, "min": 10, "max": 20}}), "min"),
            (json!({"slot": "work", "widht": 1}), "widht"),
            (json!({"slot": "work", "collapsed_size": 48}), "collapsed_size"),
            (json!({"slot": "work", "when": "ui.b", "collapsed_size": 0}), "collapsed_size"),
            (json!({"row": [{"slot": "work"}], "stack": true}), "`stack`"),
            (json!({"column": [{"slot": "work"}], "stack": true}), "`stack`"),
        ] {
            let error = Layout::parse(&json!({"name": "main", "root": root}).to_string()).unwrap_err();
            assert!(error.contains(why), "{root}: {error}");
        }
        assert!(Layout::parse(&json!({"name": "main", "slots": ["work"], "root": {"slot": "work"}}).to_string()).is_err());
        assert!(Layout::parse(&json!({"name": "main", "root": {"slot": "work"}}).to_string()).is_ok(), "a layout may leave slots out");
    }

    #[test]
    fn a_node_follows_the_fields_it_names() {
        let node: Node = serde_json::from_value(json!({"slot": "work", "when": "!desk.zen", "size": {"from": "desk.w", "default": 250, "min": 200, "max": 300}})).unwrap();
        let with = |value: Value| move |path: &str| value.get(path).cloned();
        assert!(node.shown(&with(json!({}))));
        assert!(!node.shown(&with(json!({"desk.zen": true}))));
        for (given, want) in [(json!(null), 250.), (json!(0), 250.), (json!(50), 200.), (json!(280), 280.), (json!(9000), 300.)] {
            assert_eq!(node.size(&with(json!({"desk.w": given}))), Some(want));
        }
    }

    #[test]
    fn a_node_is_gone_or_collapsed_while_its_field_is_not_so() {
        let node = |more: Value| -> Node {
            let mut node = json!({"slot": "sidebar", "when": "desk.left_open", "size": 280});
            node.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value(node).unwrap()
        };
        let open = |is: bool| move |_: &str| Some(Value::Bool(is));
        assert_eq!([true, false].map(|is| node(json!({})).room(&open(is))), [Some(Some(280.)), None]);
        assert_eq!([true, false].map(|is| node(json!({"collapsed_size": 48})).room(&open(is))), [Some(Some(280.)), Some(Some(48.))]);
    }

    #[test]
    fn work_slot_stacks_by_default_unless_explicitly_disabled() {
        let parse = |v: Value| serde_json::from_value::<Node>(v).unwrap().is_stacked();
        assert!(parse(json!({"slot": "work"})));
        assert!(!parse(json!({"slot": "work", "stack": false})));
        assert!(!parse(json!({"slot": "sidebar"})));
        assert!(parse(json!({"slot": "sidebar", "stack": true})));
    }

    #[test]
    fn a_panel_is_a_folder_with_a_main_js() {
        let files = ["panels/a/main.js", "panels/a/panel.json", "panels/b/main.js", "panels/c/other.js", "panels/d/sub/main.js", "lib/main.js"].map(|path| (path.to_string(), path.to_string()));
        let files = BTreeMap::from(files);
        assert_eq!(panels(&files).into_iter().map(|(name, manifest)| (name, manifest.is_some())).collect::<Vec<_>>(), [("a", true), ("b", false)]);
        assert!(Manifest::parse(r#"{"slot": "sidebar", "order": 2}"#).is_ok());
        assert!(Manifest::parse(r#"{"slot": "side"}"#).unwrap_err().contains("no slot"));
    }
}
