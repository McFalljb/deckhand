//! One live receiver-local decision. It is neither a forwarded question nor a grant for a future login.
use super::{Machines, PairCommit, PairHandle, PairOffer, PublicKey, accept_pair_offer, confirm_ssh, local_public_key, may_pair_here, pending_handle_of, pending_pair_of, record_of, removal_rev_of};
use crate::{
    engine::{Cx, Outcome, io::LinkId, tokens_match},
    model::Model,
    views::See,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{AcceptToken, Asker, Is, Target},
    caller::Caller,
    command::{CommandName, desk::Done},
    error::{ErrorCode, Refusal},
    id::{AskId, MachineId},
    policy::Reach,
    table::Table,
    text::{Line, Text, Wall},
    version::OrNew,
    view::{AskRow, Asked, AskedToConfirm},
};
use sha2::{Digest, Sha256};
use std::time::Duration;

// Leave time for both commits inside the SSH helper's 30-second read deadline.
const LIFETIME: Duration = Duration::from_secs(25);

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Asking(AcceptToken),
    Approved,
    Accepted(PairHandle),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Consent {
    pub ask: AskId,
    pub window: LinkId,
    pub until: Moment,
    at: Wall,
    local: MachineId,
    key: PublicKey,
    offer: PairOffer,
    repair: bool,
    revision: u64,
    phase: Phase,
}

fn refused() -> Refusal {
    Refusal::new(ErrorCode::NotAccepting, "This login needs approval in the receiving Mac's window.")
}

fn operation(repair: bool) -> CommandName {
    if repair { CommandName::MachineRepair } else { CommandName::MachinePair }
}

impl Consent {
    fn current(&self, model: &Model) -> bool {
        let hub = self.offer.initiator_machine;
        model.engine.window() == Some(self.window)
            && model.engine.setup().os.as_str() == "macos"
            && may_pair_here(model, false)
            && model.engine.machine() == self.local
            && local_public_key(model) == Some(self.key)
            && removal_rev_of(model, hub) == self.revision
            && record_of(model, hub).is_none_or(|r| r.enabled && r.public_key == self.offer.initiator_key)
    }
    fn live(&self, cx: &Cx<'_>, ask: AskId) -> bool {
        self.ask == ask && cx.now().mono < self.until && self.current(cx.model)
    }
}

/// Only after the helper passed local credential and signature checks. Nothing is reserved before the user agrees.
pub fn request_consent(cx: &mut Cx<'_>, offer: PairOffer, key: PublicKey, repair: bool) -> Result<AskId, Refusal> {
    let window = cx.model.engine.window().ok_or_else(refused)?;
    let local = cx.model.engine.machine();
    let hub = offer.initiator_machine;
    let revision = removal_rev_of(cx.model, hub);
    super::check_not_self(local, Some(key), hub, offer.initiator_key)?;
    if offer.initiator_attempt == 0 || offer.initiator_key.0 == [0; 32] || (repair && revision > 0 && record_of(cx.model, hub).is_none() && pending_handle_of(cx.model, hub).is_none()) {
        return Err(refused());
    }
    let token = AcceptToken::told_to(Asker::UserHere, operation(repair), &Target::new(Reach::AllLocal, Is::Deckhand), cx.random_secret()).ok_or_else(refused)?;
    let ask = cx.new_id();
    let now = cx.now();
    let consent = Consent { ask, window, at: now.wall, until: now.mono.after(LIFETIME), local, key, offer, repair, revision, phase: Phase::Asking(token) };
    if !consent.current(cx.model) {
        return Err(refused());
    }
    cx.model[Machines].consent.insert((), consent);
    Ok(ask)
}

pub(super) fn show(see: &See<'_>, into: &mut Table<AskId, AskRow>) {
    let Some(q) = see.model[Machines].consent.get(&()) else { return };
    let Phase::Asking(token) = &q.phase else { return };
    if !matches!(see.who, Caller::UserHere {}) || !q.current(see.model) {
        return;
    }
    // No peer-supplied prose: even a machine name could pose as a trusted instruction.
    let action = if q.repair { "Repair" } else { "Pair" };
    let hub = q.offer.initiator_machine;
    let key = q.offer.initiator_key;
    let fingerprint = deckhand_protocol::text::Sha256(Sha256::digest(key.0).into());
    let summary = Text::new(format!("{action} with machine {hub}? Deckhand could not verify the SSH login. This machine could view and control sessions here. Check its Deckhand public key before approving.\nEd25519: {key}\nSHA-256: {fingerprint}")).expect("fixed size");
    let asked = Asked::Confirm(AskedToConfirm { command: OrNew::Known(operation(q.repair)), summary, token: Some(token.clone()), may_cancel: true, detail: None });
    into.0.insert(q.ask, AskRow { ask: q.ask, by: Caller::Core {}, asked, at: q.at, until: None, project: None, session: None, tab: None });
}

pub(super) fn answer(cx: &mut Cx<'_>, ask: AskId, yes: Option<AcceptToken>) -> Outcome<Done> {
    let q = cx.model[Machines].consent.get(&()).ok_or_else(refused)?;
    let Phase::Asking(token) = &q.phase else { return Err(refused()) };
    if !matches!(cx.caller, Caller::UserHere {}) || cx.link() != Some(q.window) || !q.live(cx, ask) {
        return Err(refused());
    }
    match yes {
        Some(word) if tokens_match(token.reveal(), word.reveal()) => cx.model[Machines].consent.change(&()).unwrap().phase = Phase::Approved,
        Some(_) => return Err(refused()),
        None => end_consent(cx, ask),
    }
    Ok(Done {}.into())
}

/// The edge waits off the writer. None means the exchange ended, never approval.
pub fn consent_approved(model: &Model, ask: AskId) -> Option<bool> {
    let q = model[Machines].consent.get(&())?;
    (q.ask == ask && q.current(model)).then_some(matches!(q.phase, Phase::Approved))
}

pub fn accept_consented(cx: &mut Cx<'_>, ask: AskId, offer: PairOffer, key: PublicKey, repair: bool, addresses: &[Line]) -> Result<(PairHandle, PairCommit), Refusal> {
    let mut q = cx.model[Machines].consent.get(&()).cloned().ok_or_else(refused)?;
    if !q.live(cx, ask) || q.phase != Phase::Approved || q.offer != offer || q.key != key || q.repair != repair {
        return Err(refused());
    }
    let (handle, commit) = accept_pair_offer(cx, offer, key, addresses)?;
    q.phase = Phase::Accepted(handle.clone());
    cx.model[Machines].consent.insert((), q);
    Ok((handle, commit))
}

/// Consume the decision in the same writer unit as the ordinary, durable two-sided confirmation.
pub fn confirm_consented(cx: &mut Cx<'_>, ask: AskId, handle: &PairHandle, revision: u64) -> Result<MachineId, Refusal> {
    let q = cx.model[Machines].consent.get(&()).ok_or_else(refused)?;
    let pair = pending_pair_of(cx.model, &handle.key).ok_or_else(refused)?;
    if !q.live(cx, ask)
        || !matches!(&q.phase, Phase::Accepted(h) if h == handle)
        || q.revision != revision
        || pair.initiator_attempt != q.offer.initiator_attempt
        || pair.bound_peer() != Some((q.offer.initiator_machine, q.offer.initiator_key))
    {
        return Err(refused());
    }
    end_consent(cx, ask);
    confirm_ssh(cx, handle, revision, false)
}

pub fn end_consent(cx: &mut Cx<'_>, ask: AskId) {
    cx.model[Machines].consent.remove_each(|_, q| q.ask == ask);
}

pub(super) fn invalidate(cx: &mut Cx<'_>, peer: MachineId) {
    cx.model[Machines].consent.remove_each(|_, q| q.offer.initiator_machine == peer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::testing::{Ends, Heard};
    use crate::machines::{
        self, PairedHow,
        proofs::{TwoCores, confirm_ok, enable_reachable},
    };
    use deckhand_protocol::{
        command::desk::{ConfirmAccept, ConfirmCancel, MachineRemove, MachineSetEnabled, MachineSetReachable},
        view::ViewName,
    };

    fn setup() -> (TwoCores, PairOffer) {
        let mut t = TwoCores::new();
        let (_, offer) = t.b.commits(|cx| machines::begin_pair_with_identity(cx, t.id_a, t.key_a, "receiver", PairedHow::Direct, &[])).unwrap();
        enable_reachable(&mut t.a, &mut t.win_a);
        (t, offer)
    }

    #[test]
    fn only_the_receiving_window_can_see_or_decide_and_only_once() {
        let (mut t, offer) = setup();
        let mut browser = t.a.browser();
        t.a.watch(&mut browser, &[ViewName::Confirmations]);
        let request = |cx: &mut Cx<'_>| request_consent(cx, offer.clone(), t.key_a, false);
        let ask = t.a.commits(request).unwrap();
        let (_, words, token) = t.a.question(&mut t.win_a).unwrap();
        assert!(words.contains("Pair") && words.contains("could not verify the SSH login") && words.contains(&t.id_b.to_string()) && words.contains(&t.key_b.to_string()));
        assert!(words.contains(&deckhand_protocol::text::Sha256(Sha256::digest(t.key_b.0).into()).to_string()));
        t.a.hears(&mut browser);
        assert!(browser.views.views().confirmations.as_ref().unwrap().0.is_empty());
        for who in [Caller::UserElsewhere { machine: t.id_b }, Caller::Script {}] {
            let see = See { model: t.a.model(), who: &who, client: None };
            assert!(crate::views::build(&see, &[ViewName::Confirmations]).confirmations.is_none_or(|rows| rows.0.is_empty()));
        }
        let yes = ConfirmAccept { ask, token: token.clone() };
        t.a.asks(&mut browser, yes.clone());
        assert!(matches!(t.a.answer(&mut browser), Heard::Refused(_)));
        t.a.asks(&mut browser, ConfirmCancel { ask });
        assert!(matches!(t.a.answer(&mut browser), Heard::Refused(_)));
        let accept = |cx: &mut Cx<'_>| accept_consented(cx, ask, offer.clone(), t.key_a, false, &[]);
        assert!(t.a.commits(accept).is_err());
        t.a.asks(&mut t.win_a, ConfirmCancel { ask });
        assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
        assert!(t.a.question(&mut t.win_a).is_none());
        assert!(t.a.commits(accept).is_err());
        let new = t.a.commits(request).unwrap();
        t.a.asks(&mut t.win_a, yes);
        assert!(matches!(t.a.answer(&mut t.win_a), Heard::Refused(_)));
        t.a.asks(&mut t.win_a, ConfirmAccept { ask: new, token });
        assert!(matches!(t.a.answer(&mut t.win_a), Heard::Refused(_)));
        assert_eq!(consent_approved(t.a.model(), new), Some(false));
        t.a.later(LIFETIME);
        assert!(t.a.question(&mut t.win_a).is_none());
        t.a.commits(request).unwrap();
        t.a.leaves(&t.win_a);
        assert!(t.a.commits(request).is_err());
        t.win_a = t.a.window();
        assert!(t.a.question(&mut t.win_a).is_none());
        assert!(t.a.commits(|cx| Ok(machines::take_all_pending_effects(cx))).unwrap().is_empty());
    }

    #[test]
    fn approval_binds_both_keys_operation_attempt_and_final_commit() {
        let (mut t, offer) = setup();
        let ask = t.a.commits(|cx| request_consent(cx, offer.clone(), t.key_a, true)).unwrap();
        let (_, words, token) = t.a.question(&mut t.win_a).unwrap();
        assert!(words.starts_with("Repair"));
        for expected in [true, false] {
            t.a.asks(&mut t.win_a, ConfirmAccept { ask, token: token.clone() });
            assert_eq!(t.a.answer(&mut t.win_a) == Heard::Done, expected);
        }
        for (wrong, key, repair) in [
            (PairOffer { initiator_attempt: offer.initiator_attempt + 1, ..offer.clone() }, t.key_a, true),
            (PairOffer { initiator_key: PublicKey([3; 32]), ..offer.clone() }, t.key_a, true),
            (PairOffer { initiator_machine: MachineId([3; 8]), ..offer.clone() }, t.key_a, true),
            (offer.clone(), PublicKey([3; 32]), true),
            (offer.clone(), t.key_a, false),
        ] {
            assert!(t.a.commits(|cx| accept_consented(cx, ask, wrong, key, repair, &[])).is_err());
            assert!(pending_handle_of(t.a.model(), t.id_b).is_none());
        }
        let accept = |cx: &mut Cx<'_>| accept_consented(cx, ask, offer.clone(), t.key_a, true, &[]);
        let (handle, commit) = t.a.commits(accept).unwrap();
        assert!(t.a.commits(accept).is_err());
        assert!(machines::lets_in(t.a.model(), t.id_b).is_err());
        let rev = commit.responder_removal_rev;
        let wrong = PairHandle { attempt: handle.attempt + 1, ..handle.clone() };
        assert!(t.a.commits(|cx| confirm_consented(cx, ask, &wrong, rev)).is_err());
        assert!(t.a.commits(|cx| confirm_consented(cx, ask, &handle, rev + 1)).is_err());
        let confirm = |cx: &mut Cx<'_>| confirm_consented(cx, ask, &handle, rev);
        assert_eq!(t.a.commits(confirm).unwrap(), t.id_b);
        assert!(t.a.commits(confirm).is_err());
        assert!(machines::lets_in(t.a.model(), t.id_b).is_ok());
    }

    #[test]
    fn consent_never_enables_a_receiver_or_prompts_on_linux() {
        let (mut t, mut offer) = setup();
        enable_reachable(&mut t.b, &mut t.win_b);
        offer.initiator_machine = t.id_a;
        offer.initiator_key = t.key_a;
        assert!(t.b.commits(|cx| request_consent(cx, offer.clone(), t.key_b, false)).is_err());
        assert!(t.b.question(&mut t.win_b).is_none());
        t.a.asks(&mut t.win_a, MachineSetReachable { on: false });
        assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
        offer.initiator_machine = t.id_b;
        offer.initiator_key = t.key_b;
        assert!(t.a.commits(|cx| request_consent(cx, offer, t.key_a, false)).is_err());
        assert!(!machines::is_reachable(t.a.model()) && t.a.question(&mut t.win_a).is_none());
    }

    #[test]
    fn all_exits_invalidate_the_accepted_exchange_even_after_recovery() {
        for cut in ["clock", "late_tick", "disconnect", "window", "remove", "disable", "unreachable", "key", "superseded", "restart"] {
            let (mut t, offer) = setup();
            let request = |cx: &mut Cx<'_>| request_consent(cx, offer.clone(), t.key_a, false);
            let ask = t.a.commits(request).unwrap();
            confirm_ok(&mut t.a, &mut t.win_a);
            let (handle, commit) = t.a.commits(|cx| accept_consented(cx, ask, offer.clone(), t.key_a, false, &[])).unwrap();
            match cut {
                "clock" => t.a.later(LIFETIME),
                "late_tick" => t.a.there.0.borrow_mut().now += LIFETIME.as_millis() as u64,
                "disconnect" => t.a.does(|cx| end_consent(cx, ask)),
                "window" => {
                    t.a.leaves(&t.win_a);
                    t.win_a = t.a.window();
                }
                "remove" => {
                    t.a.asks(&mut t.win_a, MachineRemove { machine: t.id_b });
                    confirm_ok(&mut t.a, &mut t.win_a);
                }
                "disable" => {
                    for on in [false, true] {
                        t.a.asks(&mut t.win_a, MachineSetEnabled { on });
                        assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
                    }
                }
                "unreachable" => {
                    t.a.asks(&mut t.win_a, MachineSetReachable { on: false });
                    assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
                    enable_reachable(&mut t.a, &mut t.win_a);
                }
                "key" => {
                    for key in [PublicKey([3; 32]), t.key_a] {
                        t.a.does(|cx| machines::set_local_public_key(cx, key));
                    }
                }
                "superseded" => {
                    let next = t.a.commits(request).unwrap();
                    t.a.does(|cx| end_consent(cx, ask));
                    assert_eq!(consent_approved(t.a.model(), next), Some(false));
                }
                "restart" => {
                    t.a.restart(Ends::Killed);
                    t.a.does(|cx| machines::set_local_public_key(cx, t.key_a));
                    t.win_a = t.a.window();
                }
                _ => unreachable!(),
            }
            assert!(t.a.commits(|cx| confirm_consented(cx, ask, &handle, commit.responder_removal_rev)).is_err(), "{cut}");
            assert!(record_of(t.a.model(), t.id_b).is_none(), "{cut}");
        }
    }
}
