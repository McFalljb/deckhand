//! What the user chose, as it is in the store. A newer Deckhand can have written it, and what this one can't read of it never
//! allows more.

use deckhand_protocol::{
    caller::AgentRole,
    policy::{Capability, Control, Decision, PolicyAct, PolicyCapability, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, PolicyScript, Reach},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::DeserializeOwned, de::Error as _};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Choice {
    Known(PolicyChange),
    /// A newer Deckhand's, and it says what it is about. It stays in the store as it is.
    Newer(Value),
}

impl Choice {
    /// What it comes to here. `None`: it is about something that this Deckhand doesn't have, like an area of a newer one.
    pub fn counts(&self) -> Option<PolicyChange> {
        match self {
            Self::Known(change) => Some(change.clone()),
            Self::Newer(it) => strictest(it).expect("it was read"),
        }
    }
    /// Whether a later choice sets all that this one does.
    pub fn is_replaced_by(&self, later: &PolicyChange) -> bool {
        match (self.counts(), self, later) {
            (Some(change), ..) => change.is_replaced_by(later),
            (None, Self::Newer(it), PolicyChange::Preset(PolicyPreset { role, .. })) => role.is_none_or(|role| it["role"] == json!(role)),
            (None, ..) => false,
        }
    }
}

/// The strictest that could be chosen for whatever `it` is about. An error: it doesn't say what that is, so it can limit
/// anything there.
fn strictest(it: &Value) -> Result<Option<PolicyChange>, &'static str> {
    /// (A word that isn't known here is of something that isn't here either.)
    fn known<T: DeserializeOwned>(word: &Value) -> Result<Option<T>, &'static str> {
        let word = word.as_str().ok_or("nobody can say what this choice is about")?;
        Ok(serde_json::from_value(word.into()).ok())
    }
    let role = || known::<AgentRole>(&it["role"]);
    let decision = Decision::Deny;
    Ok(match it["kind"].as_str() {
        Some("capability") => role()?.zip(known::<Capability>(&it["capability"])?).map(|(role, capability)| PolicyChange::Capability(PolicyCapability { role, capability, decision })),
        Some("act") => role()?.zip(known(&it["act"])?).map(|(role, act)| PolicyChange::Act(PolicyAct { role, act, decision })),
        Some("control") => role()?.map(|role| PolicyChange::Control(PolicyControl { role, control: Control::OwnWork })),
        Some("reach") => role()?.map(|role| PolicyChange::Reach(PolicyReach { role, reach: Reach::OwnSession })),
        Some("script") => known(&it["act"])?.map(|act| PolicyChange::Script(PolicyScript { act, decision })),
        _ => return Err("this kind of choice isn't known"),
    })
}

impl Serialize for Choice {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Known(change) => change.serialize(to),
            Self::Newer(it) => it.serialize(to),
        }
    }
}
/// An error makes the whole row one that can't be read.
impl<'de> Deserialize<'de> for Choice {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let it = Value::deserialize(from)?;
        match PolicyChange::deserialize(&it) {
            Ok(PolicyChange::Follow(_)) => Err(D::Error::custom("to follow is to have no row")),
            Ok(change) => Ok(Self::Known(change)),
            Err(_) => strictest(&it).map_err(D::Error::custom).map(|_| Self::Newer(it)),
        }
    }
}
