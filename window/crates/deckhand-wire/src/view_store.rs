//! The window's copy of the core's views (view.full, then view.delta; ui_supervisor.odin's and
//! W0-A's view stream): one JSON document per selector, as the core wrote it (the core's JSON is
//! canonical: the same view always encodes to the same text, so text equality is value equality),
//! a revision, and subscribers that hear only about the selectors they asked for.
//!
//! - view.full replaces every selector (one it lacks is gone), and sets the revision.
//! - view.delta changes the selectors it names (`null`: the selector has no view now). A delta
//!   with no rev (a link's private one, such as web_result) leaves the revision as it is; the
//!   revision never goes back except at a full.
//! - A selector whose text did not change is not "changed": nobody is told.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::msg::{CoreMsg, RawViews};

/// One selector's view.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// as the core wrote it
    pub text: String,
    pub value: serde_json::Value,
    /// the store's revision when it last changed
    pub rev: u64,
}

pub type SubscriberId = u64;
type Callback = Box<dyn FnMut(&ViewStore, &BTreeSet<String>)>;

struct Subscriber {
    id: SubscriberId,
    /// None: every selector
    selectors: Option<BTreeSet<String>>,
    cb: Callback,
}

#[derive(Default)]
pub struct ViewStore {
    rev: u64,
    views: BTreeMap<String, Arc<View>>,
    subs: Vec<Subscriber>,
    next_sub: SubscriberId,
    fulls: u64,
}

impl std::fmt::Debug for ViewStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewStore").field("rev", &self.rev).field("views", &self.views.keys().collect::<Vec<_>>()).finish()
    }
}

impl ViewStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// view.full messages taken (0: none yet; the window waits for the first at attach).
    pub fn fulls(&self) -> u64 {
        self.fulls
    }

    pub fn get(&self, selector: &str) -> Option<Arc<View>> {
        self.views.get(selector).cloned()
    }

    pub fn text(&self, selector: &str) -> Option<&str> {
        self.views.get(selector).map(|v| v.text.as_str())
    }

    /// A selector's view as T (None: no view, or not a T).
    pub fn decode<T: serde::de::DeserializeOwned>(&self, selector: &str) -> Option<T> {
        self.views.get(selector).and_then(|v| serde_json::from_value(v.value.clone()).ok())
    }

    pub fn selectors(&self) -> impl Iterator<Item = &str> {
        self.views.keys().map(String::as_str)
    }

    /// Told after every apply that changed one of `selectors` (None: any), with the changed
    /// selectors it asked for. Called on the thread that applies (the UI thread).
    pub fn subscribe(&mut self, selectors: Option<&[&str]>, cb: impl FnMut(&ViewStore, &BTreeSet<String>) + 'static) -> SubscriberId {
        self.next_sub += 1;
        let selectors = selectors.map(|s| s.iter().map(|x| x.to_string()).collect());
        self.subs.push(Subscriber { id: self.next_sub, selectors, cb: Box::new(cb) });
        self.next_sub
    }

    pub fn unsubscribe(&mut self, id: SubscriberId) -> bool {
        let n = self.subs.len();
        self.subs.retain(|s| s.id != id);
        n != self.subs.len()
    }

    /// A view message (others: false, untouched). Returns the selectors that changed.
    pub fn apply_msg(&mut self, m: &CoreMsg) -> Option<BTreeSet<String>> {
        match m {
            CoreMsg::ViewFull { rev, views } => Some(self.apply(true, *rev, views)),
            CoreMsg::ViewDelta { rev, views } => Some(self.apply(false, *rev, views)),
            _ => None,
        }
    }

    pub fn apply(&mut self, full: bool, rev: u64, views: &RawViews) -> BTreeSet<String> {
        let mut changed = BTreeSet::new();
        if full {
            self.fulls += 1;
            self.rev = rev;
            let gone: Vec<String> = self.views.keys().filter(|k| !views.contains_key(*k)).cloned().collect();
            for k in gone {
                self.views.remove(&k);
                changed.insert(k);
            }
            // a full restarts the revisions (a new core): what it keeps is as old as it
            for v in self.views.values_mut() {
                if v.rev > rev {
                    Arc::make_mut(v).rev = rev;
                }
            }
        } else if rev > self.rev {
            self.rev = rev;
        }
        for (sel, raw) in views {
            let text = raw.get();
            if text == "null" {
                if self.views.remove(sel).is_some() {
                    changed.insert(sel.clone());
                }
                continue;
            }
            if self.views.get(sel).is_some_and(|v| v.text == text) {
                continue;
            }
            let value = serde_json::from_str(text).expect("a RawValue is valid JSON");
            self.views.insert(sel.clone(), Arc::new(View { text: text.to_string(), value, rev: self.rev }));
            changed.insert(sel.clone());
        }
        debug_assert!(self.check().is_ok(), "{:?}", self.check());
        if !changed.is_empty() {
            self.notify(&changed);
        }
        changed
    }

    fn notify(&mut self, changed: &BTreeSet<String>) {
        let mut subs = std::mem::take(&mut self.subs);
        for s in &mut subs {
            let mine: BTreeSet<String> = match &s.selectors {
                None => changed.clone(),
                Some(want) => changed.intersection(want).cloned().collect(),
            };
            if !mine.is_empty() {
                (s.cb)(self, &mine);
            }
        }
        // a callback may not subscribe (it holds &self): the list comes back whole
        self.subs = subs;
    }

    /// The store's invariants: each view's value is its text's, no view is null, and none is
    /// newer than the store.
    pub fn check(&self) -> Result<(), String> {
        for (k, v) in &self.views {
            if v.value.is_null() {
                return Err(format!("{k}: a null view is kept"));
            }
            if v.rev > self.rev {
                return Err(format!("{k}: rev {} past the store's {}", v.rev, self.rev));
            }
            match serde_json::from_str::<serde_json::Value>(&v.text) {
                Ok(x) if x == v.value => {}
                _ => return Err(format!("{k}: its value is not its text's")),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn views(pairs: &[(&str, &str)]) -> RawViews {
        pairs.iter().map(|(k, v)| (k.to_string(), serde_json::value::RawValue::from_string(v.to_string()).unwrap())).collect()
    }

    fn set(xs: &[&str]) -> BTreeSet<String> {
        xs.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn full_then_deltas() {
        let mut s = ViewStore::new();
        assert_eq!(s.apply(true, 5, &views(&[("a", "1"), ("b", r#"{"x":[1]}"#)])), set(&["a", "b"]));
        assert_eq!((s.rev(), s.fulls()), (5, 1));
        assert_eq!(s.decode::<i64>("a"), Some(1));
        // unchanged text: not changed; null: gone; new: added
        assert_eq!(s.apply(false, 6, &views(&[("a", "1"), ("b", "null"), ("c", "true")])), set(&["b", "c"]));
        assert_eq!(s.text("b"), None);
        assert_eq!(s.get("c").unwrap().rev, 6);
        // a delta with no rev keeps the revision; one from the past never lowers it
        s.apply(false, 0, &views(&[("web_result", r#"{"seq":1}"#)]));
        assert_eq!(s.rev(), 6);
        s.apply(false, 2, &views(&[("a", "2")]));
        assert_eq!(s.rev(), 6);
        // a full drops what it lacks, and restarts the revision (a new core)
        assert_eq!(s.apply(true, 1, &views(&[("c", "true")])), set(&["a", "web_result"]));
        assert_eq!(s.selectors().collect::<Vec<_>>(), vec!["c"]);
        assert_eq!(s.rev(), 1);
        s.check().unwrap();
    }

    // Selector isolation: a subscriber of B never hears of a change to A only.
    #[test]
    fn subscribers_hear_only_their_selectors() {
        type Heard = Arc<Mutex<Vec<(char, Vec<String>)>>>;
        let heard: Heard = Arc::default();
        let mut s = ViewStore::new();
        let (ha, hb, hall) = (heard.clone(), heard.clone(), heard.clone());
        s.subscribe(Some(&["a"]), move |_, c| ha.lock().unwrap().push(('a', c.iter().cloned().collect())));
        let b = s.subscribe(Some(&["b"]), move |st, c| {
            assert!(st.text("b").is_some() || c.contains("b"));
            hb.lock().unwrap().push(('b', c.iter().cloned().collect()))
        });
        s.subscribe(None, move |_, c| hall.lock().unwrap().push(('*', c.iter().cloned().collect())));
        s.apply(true, 1, &views(&[("a", "1"), ("b", "1")]));
        s.apply(false, 2, &views(&[("a", "2")]));
        s.apply(false, 3, &views(&[("a", "2")])); // no change: nobody hears
        assert!(s.unsubscribe(b));
        s.apply(false, 4, &views(&[("b", "2")]));
        let got = heard.lock().unwrap().clone();
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(got, vec![('a', v(&["a"])), ('b', v(&["b"])), ('*', v(&["a", "b"])), ('a', v(&["a"])), ('*', v(&["a"])), ('*', v(&["b"]))]);
    }

    #[test]
    fn applies_core_messages() {
        let mut s = ViewStore::new();
        let m = CoreMsg::parse(r#"{"type":"view.full","rev":2,"views":{"sidebar":{"rows":[]}}}"#).unwrap();
        assert_eq!(s.apply_msg(&m), Some(set(&["sidebar"])));
        let t = CoreMsg::parse(r#"{"type":"toast","text":"x"}"#).unwrap();
        assert_eq!(s.apply_msg(&t), None);
    }
}
