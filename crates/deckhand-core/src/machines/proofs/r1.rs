//! R1 contract proofs: paired identity records, two-sided pairing commit, self-pairing refusal,
//! targets & names, case-folded uniqueness, backoff, waiting statuses, domain timer effects,
//! keeps_awake, views, secret/address redaction, real release target spellings, and unread-registry behavior.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::{ConfirmCancel, MachineConnect, MachinePair, MachineRemove, MachineRename, MachineReply, MachineSetEnabled, MachineSetReachable},
    error::ErrorCode,
    hello::{CoreInfo, Welcome},
    id::{MachineId, StoreEpoch},
    message::CoreMessage,
    number::{Count, Serial},
    text::{Line, Text},
    version::PROTOCOL,
    view::{MachineState, ViewFull, ViewRev, Views},
};

use super::{TwoCores, confirm_ok, enable_reachable, line, make_desk, watch_machines};
use crate::{
    engine::{
        io::Event,
        testing::{Desk, Ends, Heard, setup},
    },
    machines::{
        BACKOFF_MAX, BACKOFF_MIN, Backoff, FULL_RETRY_WAIT, LinkEffect, PairCommit, PairOffer, PairedHow, PrivateKey, PublicKey, RECONNECT_AFTER, UP_RESET, accept_pair_offer, adopt_connection,
        begin_pair_with_identity, cancel_pair, clean_name, clean_os_arch, clean_target, commit_pair_local, commit_pair_remote, complete_login, default_name, is_enabled, is_reachable, lets_in,
        link_state, name_key, on_core_message, on_disconnect, pending_effects_of, pending_handle_of, pending_pair_of, record_of, removal_rev_of, set_running_work, take_pending_effects, validate_name,
        validate_target, waits_for_user,
    },
    model::Domain,
};

#[test]
fn target_cleaning_validation_and_default_names() {
    assert_eq!(clean_target("  ssh me@nuc.home.arpa "), "me@nuc.home.arpa");
    assert_eq!(clean_target("ssh://me@nuc/"), "me@nuc");
    assert_eq!(clean_target("SSH nuc"), "nuc");
    assert_eq!(clean_target("sshbox"), "sshbox");

    // P0 #1: multi-byte UTF-8 straddling byte indices 4 and 6 must NEVER panic in clean_target!
    for utf8_target in ["abcéhost", "abcdeéhost", "ééé", "ssh éhost", "ssh://éhost/"] {
        let cleaned = clean_target(utf8_target);
        let err = validate_target(&cleaned).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "non-ASCII target {utf8_target:?} must be refused cleanly");
    }
    // End-to-end through public `MachinePair` command!
    let mut desk = make_desk("Mac-A", "macos", "arm64", 0x15);
    let mut win = desk.window();
    desk.asks(&mut win, MachinePair { target: line("abcéhost"), name: None });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::BadArguments)));
    desk.asks(&mut win, MachinePair { target: line("abcdeéhost"), name: None });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::BadArguments)));

    // Explicit ports are refused with guidance to use ~/.ssh/config.
    for port in ["ssh://me@nuc:2222/", "me@nuc:2222", "nuc:22"] {
        let err = validate_target(&clean_target(port)).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments);
        assert!(err.message().contains("~/.ssh/config"), "{port}: {}", err.message());
    }

    // IPv6 addresses (including trailing ::) are accepted, never mistaken for a port.
    for v6 in ["fe80::1", "me@fd00:1234::", "fd00::"] {
        assert!(validate_target(v6).is_ok(), "{v6} must be accepted");
    }

    // Empty halves of @ or a single trailing : are refused.
    for half in ["me@", "@nuc", "me@@nuc", "nuc:", "me@nuc:", "ssh me@"] {
        let err = validate_target(&clean_target(half)).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments);
        assert!(err.message().contains("user@host"), "{half}: {}", err.message());
    }

    // Options, whitespace, empty, shell metacharacters, and >255 bytes are refused.
    assert!(validate_target("me@nuc").is_ok());
    for bad in ["", "me@nuc -p 22", "-oProxyCommand=x", "a;b", "$(id)", "a`b`", "h'q"] {
        let err = validate_target(bad).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments);
        assert!(err.message().contains("me@nuc.local"), "{bad}: {}", err.message());
    }
    assert!(validate_target("me@nuc -p 22").unwrap_err().message().contains("Type only the machine"));
    assert!(validate_target(&"a".repeat(256)).is_err());

    // Default display names (including IPv6 safe neutral default — never exposing SSH username).
    assert_eq!(default_name("me@nuc.home.arpa"), "nuc");
    assert_eq!(default_name("studio-mac-mini.local"), "studio-mac-mini");
    assert_eq!(default_name("nuc"), "nuc");
    assert_eq!(default_name("me@192.168.1.5"), "192.168.1.5");
    assert_eq!(default_name("Lab-Box"), "Lab-Box");
    assert_eq!(default_name("alice@::1"), "machine");
    assert_eq!(default_name("bob@::1"), "machine");
    assert_eq!(default_name("me@fd00:1234::"), "machine");
    assert_eq!(default_name("fd00::"), "machine");

    // End-to-end IPv6 pairing: `alice@::1`, `bob@::1`, `me@fd00:1234::` disambiguate cleanly without leaking usernames!
    let mut ipv6_desk = make_desk("Mac-A", "macos", "arm64", 0x16);
    let mut ipv6_win = ipv6_desk.window();
    let mut ipv6_browser = ipv6_desk.browser();
    watch_machines(&mut ipv6_desk, &mut ipv6_browser);
    for (target, want_name) in [("alice@::1", "machine"), ("bob@::1", "machine (2)"), ("me@fd00:1234::", "machine (3)")] {
        ipv6_desk.asks(&mut ipv6_win, MachinePair { target: line(target), name: None });
        let rep: MachineReply = ipv6_desk.reply::<MachinePair>(&mut ipv6_win);
        let pair_key = crate::machines::PairKey { local: ipv6_desk.model().engine.machine(), peer: rep.machine };
        assert_eq!(pending_pair_of(ipv6_desk.model(), &pair_key).unwrap().name.as_str(), want_name);
    }
    let _ = ipv6_desk.hears(&mut ipv6_browser);
    let ws = ipv6_browser.views.views().workspaces.as_ref().unwrap();
    for row in &ws.machines {
        assert!(!row.name.as_str().contains("alice") && !row.name.as_str().contains("bob") && !row.name.as_str().contains('@'), "IPv6 default name leaked username: {}", row.name);
    }

    // Machine names: single line, stripped bidi/control, <= 64 UTF-8 bytes on whole char boundary.
    assert_eq!(clean_name("  my\tbox\u{202e} "), "my box");
    let long = clean_name(&"é".repeat(50));
    assert!(long.len() <= 64 && long.len() == 64);
    assert!(validate_name("   ").is_err());
}

#[test]
fn self_pairing_is_refused_by_identity_and_by_key_before_storing_anything() {
    let mut desk = make_desk("Mac-A", "macos", "arm64", 0xAA);
    let self_id = desk.model().engine.machine();
    let self_key = PublicKey([0xAA; 32]);
    let other_id = MachineId([0x99; 8]);
    let other_key = PublicKey([0xBB; 32]);

    // Initiator refusing own MachineId (even with another key).
    let err = desk.tries(|cx| begin_pair_with_identity(cx, self_id, other_key, "self", PairedHow::Direct, &[])).unwrap_err();
    assert_eq!(err.code(), ErrorCode::BadArguments);

    // Initiator refusing own PublicKey (even with another MachineId).
    let err = desk.tries(|cx| begin_pair_with_identity(cx, other_id, self_key, "self-key", PairedHow::Direct, &[])).unwrap_err();
    assert_eq!(err.code(), ErrorCode::BadArguments);

    // Responder refusing an offer from its own MachineId or PublicKey.
    let offer_same_id = PairOffer {
        initiator_attempt: 1,
        initiator_machine: self_id,
        initiator_key: other_key,
        initiator_name: line("clone"),
        initiator_addresses: vec![],
        initiator_os: line("macos"),
        initiator_arch: line("arm64"),
        initiator_version: None,
        initiator_managed: false,
        initiator_runs_without_login: None,
    };
    assert_eq!(desk.tries(|cx| accept_pair_offer(cx, offer_same_id, self_key, &[])).unwrap_err().code(), ErrorCode::BadArguments);

    let offer_same_key = PairOffer {
        initiator_attempt: 2,
        initiator_machine: other_id,
        initiator_key: self_key,
        initiator_name: line("clone2"),
        initiator_addresses: vec![],
        initiator_os: line("macos"),
        initiator_arch: line("arm64"),
        initiator_version: None,
        initiator_managed: false,
        initiator_runs_without_login: None,
    };
    assert_eq!(desk.tries(|cx| accept_pair_offer(cx, offer_same_key, self_key, &[])).unwrap_err().code(), ErrorCode::BadArguments);

    // Nothing was stored, allowed, or pending.
    assert!(record_of(desk.model(), self_id).is_none());
    assert!(record_of(desk.model(), other_id).is_none());
    assert!(lets_in(desk.model(), self_id).is_err());
    assert!(lets_in(desk.model(), other_id).is_err());
}

#[test]
fn two_sided_pairing_writes_pending_by_both_identities_before_trust_and_cancel_reconciles() {
    let mut cores = TwoCores::new();
    enable_reachable(&mut cores.b, &mut cores.win_b);

    // Step 1: initiator A starts pairing -> pending on A, NOT trusted yet.
    let (handle_a, offer) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Ssh { target: line("me@linux-b") }, &[])).unwrap();
    assert!(pending_pair_of(cores.a.model(), &handle_a.key).is_some());
    assert!(record_of(cores.a.model(), cores.id_b).is_none());

    // Step 2: responder B accepts offer -> written down by BOTH identities in pending, STILL NOT trusted by `lets_in`!
    let (handle_b, commit) = cores.b.tries(|cx| accept_pair_offer(cx, offer, cores.key_b, &[line("100.64.0.2:7434")])).unwrap();
    assert!(pending_pair_of(cores.b.model(), &handle_b.key).is_some());
    assert_eq!(handle_b.key.local, cores.id_b);
    assert_eq!(handle_b.key.peer, cores.id_a);
    assert!(record_of(cores.b.model(), cores.id_a).is_none());
    assert_eq!(lets_in(cores.b.model(), cores.id_a).unwrap_err().code(), ErrorCode::NotAccepting, "uncommitted peer must never be trusted");
    assert_eq!(crate::machines::machine_for_key(cores.b.model(), cores.key_a), None);

    // Suppose A cancels or local save fails before A commits: neither side trusts the other.
    assert!(cores.a.tries(|cx| Ok(cancel_pair(cx, &handle_a))).unwrap());
    assert!(pending_pair_of(cores.a.model(), &handle_a.key).is_none());
    assert!(lets_in(cores.b.model(), cores.id_a).is_err());

    // On retry, B reconciles the lingering pending entry cleanly by the same `(local, peer)` identity pair
    // with a brand-new monotonic attempt token, then both sides commit and B trusts A.
    let (handle_a2, offer2) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Ssh { target: line("me@linux-b") }, &[])).unwrap();
    let (handle_b2, commit2) = cores.b.tries(|cx| accept_pair_offer(cx, offer2, cores.key_b, &[line("100.64.0.2:7434")])).unwrap();
    assert_eq!(handle_b2.key, handle_b.key);
    assert!(handle_b2.attempt > handle_b.attempt, "retry must allocate a fresh attempt token");
    // Stale cancel and stale commit from attempt 1 on B MUST NOT affect attempt 2!
    assert!(!cores.b.tries(|cx| Ok(cancel_pair(cx, &handle_b))).unwrap());
    assert_eq!(cores.b.tries(|cx| commit_pair_remote(cx, &handle_b, commit.responder_removal_rev)).unwrap_err().code(), ErrorCode::Gone);
    // Stale commit from attempt 1 on A MUST NOT consume attempt 2!
    assert_eq!(cores.a.tries(|cx| commit_pair_local(cx, &handle_a2, commit)).unwrap_err().code(), ErrorCode::Gone);

    let resp_rev = commit2.responder_removal_rev;
    cores.a.tries(|cx| commit_pair_local(cx, &handle_a2, commit2)).unwrap();
    cores.b.tries(|cx| commit_pair_remote(cx, &handle_b2, resp_rev)).unwrap();

    assert!(pending_pair_of(cores.a.model(), &handle_a2.key).is_none());
    assert!(pending_pair_of(cores.b.model(), &handle_b2.key).is_none());
    assert!(lets_in(cores.b.model(), cores.id_a).is_ok(), "trusted only after both commits");
    assert_eq!(crate::machines::machine_for_key(cores.b.model(), cores.key_a), Some(cores.id_a));
    assert!(crate::machines::outbound_peer(cores.b.model(), cores.id_a).is_none(), "no dial addresses");
}

/// P0 #2 & P0 #3: pairing commits are strictly bound to identity, key, side/stage, unique attempt token, and responder_removal_rev.
#[test]
fn pairing_commit_binds_identity_key_side_stage_attempt_and_removal_rev() {
    let mut cores = TwoCores::new();
    let (handle_a, offer) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Direct, &[])).unwrap();
    let (handle_b, commit) = cores.b.tries(|cx| accept_pair_offer(cx, offer, cores.key_b, &[])).unwrap();

    // P0 #2: commit_pair_remote on initiator's pending exchange is refused (wrong side/stage)!
    assert_eq!(cores.a.tries(|cx| commit_pair_remote(cx, &handle_a, 0)).unwrap_err().code(), ErrorCode::BadArguments);
    assert!(record_of(cores.a.model(), cores.id_b).is_none());

    // P0 #2: commit_pair_local on responder's pending exchange is refused (wrong side/stage)!
    let bogus_local = PairCommit { responder_machine: cores.id_a, responder_key: cores.key_a, initiator_attempt: handle_b.attempt, ..commit.clone() };
    assert_eq!(cores.b.tries(|cx| commit_pair_local(cx, &handle_b, bogus_local)).unwrap_err().code(), ErrorCode::BadArguments);
    assert!(record_of(cores.b.model(), cores.id_a).is_none());

    // P0 #2: wrong key K2 for B is refused!
    let wrong_key = PairCommit { responder_key: PublicKey([0x99; 32]), ..commit.clone() };
    assert_eq!(cores.a.tries(|cx| commit_pair_local(cx, &handle_a, wrong_key)).unwrap_err().code(), ErrorCode::NotDeckhand);

    // P0 #2: different machine identity C with matching removal_rev is refused!
    let wrong_machine = PairCommit { responder_machine: MachineId([0xCC; 8]), ..commit.clone() };
    assert_eq!(cores.a.tries(|cx| commit_pair_local(cx, &handle_a, wrong_machine)).unwrap_err().code(), ErrorCode::NotDeckhand);

    // P0 #3: responder commit with mismatched expected_removal_rev is refused!
    assert_eq!(cores.b.tries(|cx| commit_pair_remote(cx, &handle_b, commit.responder_removal_rev + 1)).unwrap_err().code(), ErrorCode::Gone);

    // P0 #3: initiate attempt 1, remove B, start attempt 2 -> stale attempt 1 commit AND delayed cancel MUST NOT consume or delete attempt 2!
    let stale_commit = commit.clone();
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    let (handle_a2, offer2) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Direct, &[])).unwrap();
    assert!(handle_a2.attempt > handle_a.attempt);
    assert_eq!(cores.a.tries(|cx| commit_pair_local(cx, &handle_a, stale_commit.clone())).unwrap_err().code(), ErrorCode::Gone);
    assert_eq!(cores.a.tries(|cx| commit_pair_local(cx, &handle_a2, stale_commit)).unwrap_err().code(), ErrorCode::Gone);
    assert!(!cores.a.tries(|cx| Ok(cancel_pair(cx, &handle_a))).unwrap(), "delayed cancel from attempt 1 must not delete attempt 2");
    assert!(pending_pair_of(cores.a.model(), &handle_a2.key).is_some(), "attempt 2 must survive stale cancel");

    // Legitimate attempt 2 succeeds cleanly!
    let (handle_b2, commit2) = cores.b.tries(|cx| accept_pair_offer(cx, offer2, cores.key_b, &[])).unwrap();
    let resp_rev = commit2.responder_removal_rev;
    cores.a.tries(|cx| commit_pair_local(cx, &handle_a2, commit2)).unwrap();
    cores.b.tries(|cx| commit_pair_remote(cx, &handle_b2, resp_rev)).unwrap();

    // P0 #2: replacing an already-paired machine's key is refused (must remove first)!
    let err = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, PublicKey([0x77; 32]), "Linux-B-NewKey", PairedHow::Direct, &[])).unwrap_err();
    assert_eq!(err.code(), ErrorCode::AlreadyExists);

    // Finding 3: concurrent identity-bound pending `C/K1` vs `MachinePair` placeholder committing `C/K2` (or `D/K1`)!
    let mut excl = make_desk("Mac-Excl", "macos", "arm64", 0x11);
    let mut excl_win = excl.window();
    let id_c = MachineId([0xC1; 8]);
    let id_d = MachineId([0xD1; 8]);
    let k1 = PublicKey([0x51; 32]);
    let k2 = PublicKey([0x52; 32]);

    // Identity-bound pending exchange reserves `(id_c, k1)`.
    let (h_bound, _) = excl.tries(|cx| begin_pair_with_identity(cx, id_c, k1, "Peer-C", PairedHow::Direct, &[])).unwrap();
    // Concurrent `MachinePair` placeholder has no bound identity yet.
    excl.asks(&mut excl_win, MachinePair { target: line("me@peer-c.local"), name: Some(line("Placeholder")) });
    let r_ph: MachineReply = excl.reply::<MachinePair>(&mut excl_win);
    let h_ph = pending_handle_of(excl.model(), r_ph.machine).unwrap();

    // Placeholder committing `(id_c, k2)` MUST be refused (contradicts bound pending `C/K1`)!
    let bad_commit_same_id = PairCommit {
        initiator_attempt: h_ph.attempt,
        responder_attempt: 1,
        responder_machine: id_c,
        responder_key: k2,
        responder_name: line("Peer-C"),
        responder_addresses: vec![],
        responder_os: line("linux"),
        responder_arch: line("x86_64"),
        responder_version: None,
        responder_managed: false,
        responder_runs_without_login: None,
        responder_removal_rev: 0,
    };
    assert_eq!(excl.tries(|cx| commit_pair_local(cx, &h_ph, bad_commit_same_id)).unwrap_err().code(), ErrorCode::AlreadyExists);

    // Placeholder committing `(id_d, k1)` MUST also be refused (reuses key reserved by `C/K1`)!
    let bad_commit_same_key = PairCommit {
        initiator_attempt: h_ph.attempt,
        responder_attempt: 1,
        responder_machine: id_d,
        responder_key: k1,
        responder_name: line("Peer-D"),
        responder_addresses: vec![],
        responder_os: line("linux"),
        responder_arch: line("x86_64"),
        responder_version: None,
        responder_managed: false,
        responder_runs_without_login: None,
        responder_removal_rev: 0,
    };
    assert_eq!(excl.tries(|cx| commit_pair_local(cx, &h_ph, bad_commit_same_key)).unwrap_err().code(), ErrorCode::AlreadyExists);

    // A second identity-bound begin claiming `k1` for `id_d` is ALSO refused by the shared reservation check!
    assert_eq!(excl.tries(|cx| begin_pair_with_identity(cx, id_d, k1, "Peer-D", PairedHow::Direct, &[])).unwrap_err().code(), ErrorCode::AlreadyExists);
    excl.core.check();

    // Once the conflicting bound pending is cancelled, placeholder can commit `(id_c, k2)` cleanly!
    assert!(excl.tries(|cx| Ok(cancel_pair(cx, &h_bound))).unwrap());
    let ok_commit = PairCommit {
        initiator_attempt: h_ph.attempt,
        responder_attempt: 1,
        responder_machine: id_c,
        responder_key: k2,
        responder_name: line("Peer-C"),
        responder_addresses: vec![],
        responder_os: line("linux"),
        responder_arch: line("x86_64"),
        responder_version: None,
        responder_managed: false,
        responder_runs_without_login: None,
        responder_removal_rev: 0,
    };
    assert_eq!(excl.tries(|cx| commit_pair_local(cx, &h_ph, ok_commit)).unwrap(), id_c);
    excl.core.check();
}

#[test]
fn late_login_and_late_commit_never_undo_a_later_removal_even_across_restart() {
    let mut cores = TwoCores::new();
    let (handle_a, offer) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Ssh { target: line("me@linux-b") }, &[])).unwrap();
    let (_, commit) = cores.b.tries(|cx| accept_pair_offer(cx, offer, cores.key_b, &[])).unwrap();

    // User removes the pending machine before the commit arrives!
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    assert_eq!(removal_rev_of(cores.a.model(), cores.id_b), 1);

    // Late commit MUST fail and never resurrect the machine.
    assert_eq!(cores.a.tries(|cx| commit_pair_local(cx, &handle_a, commit)).unwrap_err().code(), ErrorCode::Gone);
    assert!(record_of(cores.a.model(), cores.id_b).is_none());

    // Now pair normally, start an interactive login attempt at rev 1, then remove and restart core A!
    cores.pair_both();
    let login_rev = removal_rev_of(cores.a.model(), cores.id_b);
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    assert_eq!(removal_rev_of(cores.a.model(), cores.id_b), login_rev + 1);

    // Even after core A restarts, the durable removal tombstone blocks the late login!
    cores.a.restart(Ends::Killed);
    cores.win_a = cores.a.window();
    assert_eq!(removal_rev_of(cores.a.model(), cores.id_b), login_rev + 1);
    assert_eq!(cores.a.tries(|cx| complete_login(cx, cores.id_b, login_rev)).unwrap_err().code(), ErrorCode::Gone);
    assert!(record_of(cores.a.model(), cores.id_b).is_none());

    // Even if the user later RE-PAIRS B (so B's Record exists again!), the stale pre-removal login
    // from `login_rev` is STILL blocked by the durable removal revision tombstone!
    cores.b.asks(&mut cores.win_b, MachineRemove { machine: cores.id_a });
    confirm_ok(&mut cores.b, &mut cores.win_b);
    cores.pair_both();
    assert!(record_of(cores.a.model(), cores.id_b).is_some());
    assert_eq!(cores.a.tries(|cx| complete_login(cx, cores.id_b, login_rev)).unwrap_err().code(), ErrorCode::Gone);
}

/// P1 #7: public `MachinePair` command can cleanly re-pair a previously removed machine,
/// while still refusing if the real machine is removed *after* `MachinePair` started.
#[test]
fn public_machine_pair_repairs_previously_removed_machine() {
    let mut desk = make_desk("Mac-A", "macos", "arm64", 0x10);
    let mut win = desk.window();
    let id_b = MachineId([0x42; 8]);
    let mk_commit = |initiator_attempt: u64| PairCommit {
        initiator_attempt,
        responder_attempt: 1,
        responder_machine: id_b,
        responder_key: PublicKey([0x42; 32]),
        responder_name: line("Box-B"),
        responder_addresses: vec![line("100.64.0.10:7434")],
        responder_os: line("linux"),
        responder_arch: line("x86_64"),
        responder_version: Some(line("0.33.0")),
        responder_managed: true,
        responder_runs_without_login: Some(true),
        responder_removal_rev: 0,
    };

    // 1. Pair B via public `MachinePair` and commit.
    desk.asks(&mut win, MachinePair { target: line("me@box-b.local"), name: None });
    let r1: MachineReply = desk.reply::<MachinePair>(&mut win);
    let h1 = pending_handle_of(desk.model(), r1.machine).expect("pending handle");
    desk.tries(|cx| commit_pair_local(cx, &h1, mk_commit(h1.attempt))).unwrap();
    assert!(record_of(desk.model(), id_b).is_some());

    // 2. Remove B (removal_rev becomes 1).
    desk.asks(&mut win, MachineRemove { machine: id_b });
    confirm_ok(&mut desk, &mut win);
    assert_eq!(removal_rev_of(desk.model(), id_b), 1);

    // 3. Re-pair B via public `MachinePair` -> MUST succeed even though removal_rev(id_b) == 1!
    desk.asks(&mut win, MachinePair { target: line("me@box-b.local"), name: None });
    let r2: MachineReply = desk.reply::<MachinePair>(&mut win);
    let h2 = pending_handle_of(desk.model(), r2.machine).expect("pending handle 2");
    desk.tries(|cx| commit_pair_local(cx, &h2, mk_commit(h2.attempt))).expect("public MachinePair re-pair after prior removal must succeed");
    assert!(record_of(desk.model(), id_b).is_some());

    // 4. Start another public `MachinePair` (on a different target), THEN remove id_b while pairing is in flight -> MUST be refused with Gone!
    desk.asks(&mut win, MachinePair { target: line("me@box-b-alt.local"), name: Some(line("Alt")) });
    let r3: MachineReply = desk.reply::<MachinePair>(&mut win);
    let h3 = pending_handle_of(desk.model(), r3.machine).expect("pending handle 3");
    desk.asks(&mut win, MachineRemove { machine: id_b });
    confirm_ok(&mut desk, &mut win);
    assert_eq!(desk.tries(|cx| commit_pair_local(cx, &h3, mk_commit(h3.attempt))).unwrap_err().code(), ErrorCode::Gone);
}

#[test]
fn pair_rename_case_insensitive_and_remove_preserves_addresses() {
    let mut desk = make_desk("Mac-A", "macos", "arm64", 0x10);
    let mut win = desk.window();
    let mut browser = desk.browser();
    watch_machines(&mut desk, &mut win);
    watch_machines(&mut desk, &mut browser);

    // Pair first machine via SSH target string.
    desk.asks(&mut win, MachinePair { target: line("ssh me@nuc.home.arpa"), name: None });
    let first: MachineReply = desk.reply::<MachinePair>(&mut win);

    // P1 #13: Pair second machine with same host label -> disambiguates safely ("nuc (2)"), NEVER exposing "me2@nuc.lan"!
    desk.asks(&mut win, MachinePair { target: line("ssh://me2@nuc.lan/"), name: None });
    let second: MachineReply = desk.reply::<MachinePair>(&mut win);
    assert_ne!(first.machine, second.machine);

    desk.asks(&mut win, MachinePair { target: line("me@nuc.home.arpa"), name: None });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));

    // Commit both pending pairs into stored records so rename/remove operate on full records.
    let h1 = pending_handle_of(desk.model(), first.machine).unwrap();
    let h2 = pending_handle_of(desk.model(), second.machine).unwrap();
    let commit = |initiator_attempt: u64, peer_id: MachineId, key_byte: u8| PairCommit {
        initiator_attempt,
        responder_attempt: 1,
        responder_machine: peer_id,
        responder_key: PublicKey([key_byte; 32]),
        responder_name: line("remote"),
        responder_addresses: vec![line("100.64.0.10:7434")],
        responder_os: line("linux"),
        responder_arch: line("x86_64"),
        responder_version: Some(line("0.33.0")),
        responder_managed: true,
        responder_runs_without_login: Some(true),
        responder_removal_rev: 0,
    };
    let id1 = MachineId([1; 8]);
    let id2 = MachineId([2; 8]);
    desk.tries(|cx| commit_pair_local(cx, &h1, commit(h1.attempt, id1, 0x31))).unwrap();
    desk.tries(|cx| commit_pair_local(cx, &h2, commit(h2.attempt, id2, 0x32))).unwrap();

    assert_eq!(record_of(desk.model(), id1).unwrap().name.as_str(), "nuc");
    assert_eq!(record_of(desk.model(), id2).unwrap().name.as_str(), "nuc (2)");

    // P1 #13: Browser workspaces view NEVER sees SSH username or address in either `name` or `address`!
    let _ = desk.hears(&mut browser);
    let br_ws = browser.views.views().workspaces.as_ref().unwrap();
    for row in &br_ws.machines {
        assert!(row.address.is_none());
        assert!(!row.name.as_str().contains('@') && !row.name.as_str().contains("me2") && !row.name.as_str().contains("nuc.lan"), "name leaked target: {}", row.name);
    }

    // Rename changes ONLY the name (cleaned), NEVER the target/addresses.
    desk.asks(&mut win, MachineRename { machine: id1, name: line("  Lab box ") });
    assert_eq!(desk.answer(&mut win), Heard::Done);
    let rec1 = record_of(desk.model(), id1).unwrap();
    assert_eq!(rec1.name.as_str(), "Lab box");
    assert_eq!(rec1.how.target().unwrap().as_str(), "me@nuc.home.arpa");
    assert_eq!(rec1.addresses, vec![line("100.64.0.10:7434")]);

    // Case-insensitive collision with another machine is refused.
    desk.asks(&mut win, MachineRename { machine: id1, name: line("NUC (2)") });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));

    // Changing only own casing is allowed.
    desk.asks(&mut win, MachineRename { machine: id1, name: line("lab BOX") });
    assert_eq!(desk.answer(&mut win), Heard::Done);
    assert_eq!(record_of(desk.model(), id1).unwrap().name.as_str(), "lab BOX");

    // Survives core restart (`machines_registry_round_trip`).
    desk.restart(Ends::Killed);
    let mut win = desk.window();
    let rec1_after = record_of(desk.model(), id1).unwrap();
    assert_eq!(rec1_after.name.as_str(), "lab BOX");
    assert_eq!(rec1_after.how.target().unwrap().as_str(), "me@nuc.home.arpa");
    assert_eq!(record_of(desk.model(), id2).unwrap().name.as_str(), "nuc (2)");

    // Remove asks first; cancelling leaves it intact; accepting removes it completely.
    desk.asks(&mut win, MachineRemove { machine: id1 });
    let (ask, summary, _) = desk.question(&mut win).expect("remove asks first");
    assert!(summary.contains("Remove lab BOX from Deckhand? Nothing on it is deleted"), "{summary}");
    assert!(record_of(desk.model(), id1).is_some(), "still present before yes");
    desk.asks(&mut win, ConfirmCancel { ask });
    let _ = desk.heard(&mut win);
    assert!(record_of(desk.model(), id1).is_some(), "still present after cancel");

    desk.asks(&mut win, MachineRemove { machine: id1 });
    confirm_ok(&mut desk, &mut win);
    assert!(record_of(desk.model(), id1).is_none());
}

/// Full default non-Turkic Unicode case-folding uniqueness (`ı != i`, `I == i`, `Σ == ς == σ`, `ß == SS == ẞ`,
/// `İ == i\u{0307}`, `K == k`, ligatures) verified via `MachinePair` and `MachineRename`, plus responder fallback uniqueness.
#[test]
fn unicode_case_folding_and_responder_fallback_uniqueness() {
    assert_ne!(name_key("ı"), name_key("i"), "non-Turkic folding must keep dotless ı distinct from i");
    assert_eq!(name_key("I"), name_key("i"));
    assert_eq!(name_key("Σ"), name_key("ς"));
    assert_eq!(name_key("Σ"), name_key("σ"));
    assert_eq!(name_key("ΟΔΥΣΣΕΥΣ"), name_key("οδυσσευς"));
    assert_eq!(name_key("ß"), name_key("SS"));
    assert_eq!(name_key("ẞ"), name_key("ss"));
    assert_eq!(name_key("İ"), name_key("i\u{0307}"));
    assert_eq!(name_key("K"), name_key("k"));
    assert_eq!(name_key("ﬁ"), name_key("FI"));

    let mut desk = make_desk("Mac-A", "macos", "arm64", 0x10);
    let mut win = desk.window();
    desk.asks(&mut win, MachinePair { target: line("me@alpha"), name: Some(line("Σ")) });
    let r1: MachineReply = desk.reply::<MachinePair>(&mut win);
    // Pairing a second machine with `ς` (case-folding equivalent to `Σ`) MUST be refused!
    desk.asks(&mut win, MachinePair { target: line("me@beta"), name: Some(line("ς")) });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));

    // Non-Turkic `ı` vs `i`: pairing BOTH `"ı"` and `"i"` MUST succeed, while `"I"` collides with `"i"`,
    // and `"İ"` collides with `"i\u{0307}"`!
    desk.asks(&mut win, MachinePair { target: line("me@dotless"), name: Some(line("ı")) });
    let r_dotless: MachineReply = desk.reply::<MachinePair>(&mut win);
    desk.asks(&mut win, MachinePair { target: line("me@dotted"), name: Some(line("i")) });
    let r_dotted: MachineReply = desk.reply::<MachinePair>(&mut win);
    desk.asks(&mut win, MachinePair { target: line("me@upper-i"), name: Some(line("I")) });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));

    desk.asks(&mut win, MachinePair { target: line("me@turk-cap"), name: Some(line("İ")) });
    let _: MachineReply = desk.reply::<MachinePair>(&mut win);
    desk.asks(&mut win, MachinePair { target: line("me@i-dot"), name: Some(line("i\u{0307}")) });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));

    // Commit `Σ`, `ı`, and `i` so we also verify Unicode case folding through `MachineRename`!
    let commit_one = |desk: &mut Desk, ph: MachineId, id: MachineId, kb: u8| {
        let h = pending_handle_of(desk.model(), ph).unwrap();
        let c = PairCommit {
            initiator_attempt: h.attempt,
            responder_attempt: 1,
            responder_machine: id,
            responder_key: PublicKey([kb; 32]),
            responder_name: line("remote"),
            responder_addresses: vec![],
            responder_os: line("linux"),
            responder_arch: line("x86_64"),
            responder_version: None,
            responder_managed: false,
            responder_runs_without_login: None,
            responder_removal_rev: 0,
        };
        desk.tries(|cx| commit_pair_local(cx, &h, c)).unwrap();
    };
    let id_sigma = MachineId([0xA1; 8]);
    let id_dotless = MachineId([0xA2; 8]);
    let id_dotted = MachineId([0xA3; 8]);
    commit_one(&mut desk, r1.machine, id_sigma, 0xA1);
    commit_one(&mut desk, r_dotless.machine, id_dotless, 0xA2);
    commit_one(&mut desk, r_dotted.machine, id_dotted, 0xA3);

    // Renaming `ı` to `I` collides with `i` -> refused!
    desk.asks(&mut win, MachineRename { machine: id_dotless, name: line("I") });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));
    // Renaming `ı` to `σ` collides with `Σ` -> refused!
    desk.asks(&mut win, MachineRename { machine: id_dotless, name: line("σ") });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));
    // Renaming `ı` to `ß` succeeds, then renaming `i` to `SS` collides -> refused!
    desk.asks(&mut win, MachineRename { machine: id_dotless, name: line("ß") });
    assert_eq!(desk.answer(&mut win), Heard::Done);
    desk.asks(&mut win, MachineRename { machine: id_dotted, name: line("SS") });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));

    // Responder fallback collision test: pre-occupy preferred name, suffixed name, AND raw machine-ID string!
    let peer_id = MachineId([0xB2; 8]);
    let peer_str = peer_id.to_string();
    let suffixed = format!("dup-{}", &peer_str[..6]);
    for (idx, taken_name) in ["dup", suffixed.as_str(), peer_str.as_str()].into_iter().enumerate() {
        let id = MachineId([0xD0 + idx as u8; 8]);
        let key = PublicKey([0xD0 + idx as u8; 32]);
        let (h, _) = desk.tries(|cx| begin_pair_with_identity(cx, id, key, taken_name, PairedHow::Direct, &[])).unwrap();
        let c = PairCommit {
            initiator_attempt: h.attempt,
            responder_attempt: 1,
            responder_machine: id,
            responder_key: key,
            responder_name: line(taken_name),
            responder_addresses: vec![],
            responder_os: line("linux"),
            responder_arch: line("x86_64"),
            responder_version: None,
            responder_managed: false,
            responder_runs_without_login: None,
            responder_removal_rev: 0,
        };
        desk.tries(|cx| commit_pair_local(cx, &h, c)).unwrap();
    }

    // Responder receives offer from `peer_id` preferring "dup" -> ALL three first candidates are taken,
    // yet responder MUST still pick a guaranteed-unique name and commit without violating `Machines::check`!
    let offer = PairOffer {
        initiator_attempt: 1,
        initiator_machine: peer_id,
        initiator_key: PublicKey([0xB2; 32]),
        initiator_name: line("dup"),
        initiator_addresses: vec![],
        initiator_os: line("linux"),
        initiator_arch: line("x86_64"),
        initiator_version: None,
        initiator_managed: false,
        initiator_runs_without_login: None,
    };
    let (hb, commit) = desk.tries(|cx| accept_pair_offer(cx, offer, PublicKey([0x10; 32]), &[])).unwrap();
    desk.tries(|cx| commit_pair_remote(cx, &hb, commit.responder_removal_rev)).unwrap();
    let rec = record_of(desk.model(), peer_id).unwrap();
    assert_ne!(name_key(rec.name.as_str()), name_key(&peer_str));
    desk.core.check();
}

#[test]
fn reachable_is_off_by_default_asks_when_turned_on_and_browser_can_only_connect() {
    let mut cores = TwoCores::new();
    cores.pair_both();
    assert!(is_enabled(cores.a.model()), "machines_on defaults to true");
    assert!(!is_reachable(cores.a.model()), "reachable defaults to false");

    // Turning reachable ON asks first; turning OFF does not ask and closes incoming machine links.
    enable_reachable(&mut cores.a, &mut cores.win_a);
    assert!(is_reachable(cores.a.model()));
    let (incoming, msgs) = cores.connect_b_to_a_hello();
    assert!(msgs.iter().any(|m| matches!(m, CoreMessage::Welcome(_))), "accepted once reachable=true: {msgs:?}");

    cores.a.asks(&mut cores.win_a, MachineSetReachable { on: false });
    assert_eq!(cores.a.answer(&mut cores.win_a), Heard::Done, "turning off asks no question");
    assert!(!is_reachable(cores.a.model()));
    assert!(cores.a.reads(incoming).iter().any(|m| matches!(m, CoreMessage::Refused(_))), "active incoming link closed");

    // Browser caller: refused for pair/rename/remove/set_enabled/set_reachable, ALLOWED for connect (`before/W4-G.md` §1).
    let mut browser = cores.a.browser();
    for forbidden in [
        deckhand_protocol::command::Command::from(MachineSetEnabled { on: false }),
        MachineSetReachable { on: true }.into(),
        MachinePair { target: line("me@box"), name: None }.into(),
        MachineRename { machine: cores.id_b, name: line("x") }.into(),
        MachineRemove { machine: cores.id_b }.into(),
    ] {
        cores.a.asks(&mut browser, forbidden);
        assert!(matches!(cores.a.answer(&mut browser), Heard::Refused(ErrorCode::UserOnly)));
    }
    cores.a.asks(&mut browser, MachineConnect { machine: cores.id_b });
    assert_eq!(cores.a.answer(&mut browser), Heard::Done, "paired browser may call machine.connect");
    assert!(pending_effects_of(cores.a.model(), cores.id_b).contains(&LinkEffect::Reconnect(cores.id_b)));
}

#[test]
fn disabling_machines_revokes_established_and_new_engine_clients() {
    let mut t = TwoCores::new();
    t.pair_both_and_reach();
    for global in [true, false] {
        let (live, messages) = t.connect_b_to_a_hello();
        assert!(messages.iter().any(|m| matches!(m, CoreMessage::Welcome(_))));
        let switch = |t: &mut TwoCores, on| {
            if global {
                t.a.asks(&mut t.win_a, MachineSetEnabled { on });
                assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
            } else {
                t.a.commits(|cx| crate::machines::set_machine_enabled(cx, t.id_b, on)).unwrap();
            }
        };
        switch(&mut t, false);
        assert!(t.a.reads(live).iter().any(|m| matches!(m, CoreMessage::Refused(_))));
        assert!(t.connect_b_to_a_hello().1.iter().any(|m| matches!(m, CoreMessage::Refused(r) if r.refusal.code() == ErrorCode::NotAccepting)));
        switch(&mut t, true);
    }
}

#[test]
fn disabled_machine_refusals_only_offer_the_local_global_switch() {
    use deckhand_protocol::command::{Command, desk::MachineRepair};
    let mut t = TwoCores::new();
    t.pair_both();
    let machine = t.id_b;
    let mut browser = t.a.browser();
    t.a.asks(&mut t.win_a, MachineSetEnabled { on: false });
    assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
    for command in [Command::from(MachinePair { target: line("peer.invalid"), name: None }), MachineRepair { machine, cancel: None }.into(), MachineConnect { machine }.into()] {
        t.a.asks(&mut t.win_a, command);
        assert_eq!(t.a.answer(&mut t.win_a), Heard::Refused(ErrorCode::SwitchedOff));
    }
    t.a.asks(&mut browser, MachineConnect { machine });
    assert_eq!(t.a.answer(&mut browser), Heard::Refused(ErrorCode::NotAccepting));
    t.a.asks(&mut t.win_a, MachineSetEnabled { on: true });
    assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
    t.a.commits(|cx| crate::machines::set_machine_enabled(cx, machine, false)).unwrap();
    for command in [Command::from(MachineConnect { machine }), MachineRepair { machine, cancel: None }.into()] {
        t.a.asks(&mut t.win_a, command);
        assert_eq!(t.a.answer(&mut t.win_a), Heard::Refused(ErrorCode::NotAccepting));
    }
    assert_eq!(t.a.commits(|cx| adopt_connection(cx, machine)).unwrap_err().code(), ErrorCode::NotAccepting);
}

fn claim(desk: &mut Desk, machine: MachineId) -> crate::machines::Dial {
    desk.tries(|cx| {
        assert_eq!(crate::machines::take_all_pending_effects(cx), [LinkEffect::Reconnect(machine)]);
        Ok(crate::machines::begin_dial(cx, machine).unwrap())
    })
    .unwrap()
}

#[test]
fn restored_initiator_dials_only_on_driver_start_and_backs_off_before_adoption() {
    use crate::machines::{ConnGen, News, adopt_dial, begin_dial, current_gen, has_pending_effects, machine_for_key, on_dial_failed, outbound_peer, seed_reconnects, take_test_news};
    let mut t = TwoCores::new();
    t.pair_both();
    let machine = t.id_b;
    t.a.restart(Ends::Killed);
    assert!(!has_pending_effects(t.a.model()));
    assert_eq!(machine_for_key(t.a.model(), t.key_b), None, "not listening");
    assert_eq!(outbound_peer(t.a.model(), machine).unwrap().public_key, t.key_b);
    t.a.does(seed_reconnects);
    for delay in [1000, 2000] {
        assert!(has_pending_effects(t.a.model()));
        let attempt = claim(&mut t.a, machine);
        let _ = take_test_news();
        t.a.does(|cx| {
            assert!(begin_dial(cx, machine).is_none());
            assert!(on_dial_failed(cx, attempt));
            assert!(!on_dial_failed(cx, attempt));
            seed_reconnects(cx);
        });
        assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Offline));
        assert_eq!(current_gen(t.a.model(), machine), None);
        assert!(take_test_news().is_empty(), "no fictitious connection or close");
        t.a.there.0.borrow_mut().now += delay - 1;
        t.a.turn(Event::Deadline);
        assert!(!has_pending_effects(t.a.model()));
        t.a.there.0.borrow_mut().now += 1;
        t.a.turn(Event::Deadline);
    }
    let lost = claim(&mut t.a, machine);
    t.a.there.0.borrow_mut().now += 15_000;
    assert!(t.a.commits(|cx| adopt_dial(cx, lost)).is_err(), "even before the deadline event");
    t.a.turn(Event::Deadline);
    assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Offline));
    t.a.there.0.borrow_mut().now += 4000;
    t.a.turn(Event::Deadline);
    let dial = claim(&mut t.a, machine);
    assert!(t.a.commits(|cx| adopt_dial(cx, lost)).is_err());
    let _ = take_test_news();
    assert_eq!(t.a.commits(|cx| adopt_dial(cx, dial)).unwrap().0, ConnGen::FIRST);
    t.a.does(|cx| assert!(!on_dial_failed(cx, dial)));
    assert_eq!(take_test_news(), [News::Connected(machine, ConnGen::FIRST)]);
}

fn repair_direct(t: &mut TwoCores, addresses: &[Line]) {
    let (local, mut offer) = t.a.tries(|cx| begin_pair_with_identity(cx, t.id_b, t.key_b, "peer", PairedHow::Direct, &[])).unwrap();
    offer.initiator_addresses = addresses.to_vec();
    let (remote, commit) = t.b.tries(|cx| accept_pair_offer(cx, offer, t.key_b, &[])).unwrap();
    let rev = commit.responder_removal_rev;
    t.a.commits(|cx| commit_pair_local(cx, &local, commit)).unwrap();
    t.b.commits(|cx| commit_pair_remote(cx, &remote, rev)).unwrap();
}

fn connect_direct(t: &mut TwoCores) -> crate::machines::Dial {
    t.b.asks(&mut t.win_b, MachineConnect { machine: t.id_a });
    assert_eq!(t.b.answer(&mut t.win_b), Heard::Done);
    claim(&mut t.b, t.id_a)
}

#[test]
fn direct_peer_needs_explicit_connect_and_revocation_retires_the_dial() {
    use crate::machines::{adopt_dial, begin_dial, has_pending_effects, on_dial_failed, outbound_peer, seed_reconnects, set_machine_enabled};
    let mut t = TwoCores::new();
    let machine = t.id_a;
    repair_direct(&mut t, &[line("127.0.0.1:7434")]);
    t.b.restart(Ends::Killed);
    t.b.does(seed_reconnects);
    assert!(!has_pending_effects(t.b.model()));
    t.b.does(|cx| assert!(begin_dial(cx, machine).is_none(), "no explicit Connect"));
    t.win_b = t.b.window();
    let old = connect_direct(&mut t);
    t.b.commits(|cx| set_machine_enabled(cx, machine, false)).unwrap();
    assert!(outbound_peer(t.b.model(), machine).is_none());
    t.b.commits(|cx| set_machine_enabled(cx, machine, true)).unwrap();
    let next = connect_direct(&mut t);
    assert!(t.b.commits(|cx| adopt_dial(cx, old)).is_err());
    t.b.does(|cx| assert!(!on_dial_failed(cx, old)));
    t.b.asks(&mut t.win_b, MachineRemove { machine });
    confirm_ok(&mut t.b, &mut t.win_b);
    assert!(t.b.commits(|cx| adopt_dial(cx, next)).is_err());
    assert!(!has_pending_effects(t.b.model()));
}

#[test]
fn repair_retires_old_candidates_without_reviving_a_stale_dial() {
    use crate::machines::{adopt_dial, dial_current, has_pending_effects, on_dial_failed};
    let mut t = TwoCores::new();
    let peer = t.id_a;
    let first = [line("127.0.0.1:7434")];
    repair_direct(&mut t, &first);
    let old = connect_direct(&mut t);
    repair_direct(&mut t, &[line("127.0.0.1:7435")]);
    assert!(!dial_current(t.b.model(), old));
    let changed = claim(&mut t.b, peer);
    repair_direct(&mut t, &[]);
    assert_eq!(link_state(t.b.model(), peer), Some(MachineState::Offline));
    repair_direct(&mut t, &first);
    assert!(t.b.commits(|cx| adopt_dial(cx, changed)).is_err());
    t.b.does(|cx| assert!(!on_dial_failed(cx, old)));
    assert!(!has_pending_effects(t.b.model()));
    let _ = connect_direct(&mut t);
    repair_direct(&mut t, &[line("127.0.0.1:7436")]);
    repair_direct(&mut t, &[]);
    assert!(!has_pending_effects(t.b.model()), "withdraw the queued replacement too");
}

#[test]
fn repair_preserves_valid_backoff_and_stops_retrying_unusable_addresses() {
    use crate::machines::{adopt_dial, current_gen, has_pending_effects, on_dial_failed};
    let mut t = TwoCores::new();
    let peer = t.id_a;
    let first = [line("127.0.0.1:7434")];
    repair_direct(&mut t, &first);
    let dial = connect_direct(&mut t);
    t.b.does(|cx| assert!(on_dial_failed(cx, dial)));
    t.b.there.0.borrow_mut().now += 500;
    repair_direct(&mut t, &[line("127.0.0.1:7435")]);
    assert!(!has_pending_effects(t.b.model()));
    t.b.there.0.borrow_mut().now += 500;
    t.b.turn(Event::Deadline);
    let retry = claim(&mut t.b, peer);
    t.b.does(|cx| assert!(on_dial_failed(cx, retry)));
    repair_direct(&mut t, &[]);
    t.b.there.0.borrow_mut().now += 2000;
    t.b.turn(Event::Deadline);
    assert!(!has_pending_effects(t.b.model()));
    repair_direct(&mut t, &first);
    let dial = connect_direct(&mut t);
    let active = t.b.commits(|cx| adopt_dial(cx, dial)).unwrap().0;
    repair_direct(&mut t, &[]);
    assert_eq!(current_gen(t.b.model(), peer), Some(active));
    t.b.does(|cx| assert!(on_disconnect(cx, peer, active, MachineState::Offline, None, None)));
    t.b.there.0.borrow_mut().now += 1000;
    t.b.turn(Event::Deadline);
    assert!(!has_pending_effects(t.b.model()));
}

#[test]
fn welcome_has_a_fixed_deadline_even_while_heartbeats_arrive() {
    use crate::machines::{current_gen, on_link_health};
    let mut t = TwoCores::new();
    t.pair_both_and_reach();
    let peer = t.id_b;
    for timer_first in [false, true] {
        let old = t.a.commits(|cx| adopt_connection(cx, peer)).unwrap().0;
        let welcome = || CoreMessage::Welcome(super::r3::make_welcome(peer, 1, 1, None));
        t.a.there.0.borrow_mut().now += 4999;
        t.a.does(|cx| on_link_health(cx, peer, old, false, Some(cx.now().mono)));
        t.a.turn(Event::Deadline);
        assert_eq!(current_gen(t.a.model(), peer), Some(old));
        t.a.there.0.borrow_mut().now += 1;
        if timer_first {
            t.a.turn(Event::Deadline);
        } else {
            t.a.does(|cx| assert!(on_core_message(cx, peer, old, welcome(), 128).unwrap().ignored));
        }
        assert_eq!(current_gen(t.a.model(), peer), None);
        let next = t.connect_a_to_b();
        t.a.does(|cx| assert!(on_core_message(cx, peer, old, welcome(), 128).unwrap().ignored));
        assert_eq!(current_gen(t.a.model(), peer), Some(next));
    }
}

#[test]
fn monitor_progress_is_generation_bound_and_cadence_is_not_a_heartbeat() {
    use crate::machines::{current_gen, has_pending_effects, on_link_health};
    let mut t = TwoCores::new();
    t.pair_both();
    enable_reachable(&mut t.b, &mut t.win_b);
    let machine = t.id_b;
    let old = t.connect_a_to_b();
    let active = t.connect_a_to_b();
    t.a.does(|cx| {
        set_running_work(cx, machine, true);
        on_link_health(cx, machine, active, false, None);
    });
    t.a.there.0.borrow_mut().now += 15_250;
    t.a.turn(Event::Deadline);
    assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Online));
    let now = crate::engine::Now { mono: Moment(0), wall: deckhand_protocol::text::Wall::at(0) };
    assert!(crate::machines::Machines::keeps_awake(t.a.model(), now));
    t.a.there.0.borrow_mut().now += 2750;
    t.a.turn(Event::Deadline);
    assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Stale));
    t.a.does(|cx| on_link_health(cx, machine, active, false, Some(cx.now().mono)));
    t.a.there.0.borrow_mut().now += 10_000;
    t.a.turn(Event::Deadline);
    assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Online));
    t.a.does(|cx| on_link_health(cx, machine, active, true, None));
    t.a.turn(Event::Deadline);
    assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Stale));
    assert!(!has_pending_effects(t.a.model()), "only the monitor runs the race");
    t.a.does(|cx| on_link_health(cx, machine, old, false, Some(cx.now().mono)));
    assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Stale));
    t.a.does(|cx| on_link_health(cx, machine, active, true, Some(cx.now().mono)));
    assert_eq!(link_state(t.a.model(), machine), Some(MachineState::Online));
    t.a.there.0.borrow_mut().now += 60_000;
    t.a.turn(Event::Deadline);
    assert_eq!(current_gen(t.a.model(), machine), None, "a lost monitor cannot pin a generation");
    assert!(!has_pending_effects(t.a.model()), "disconnect backs off");
    t.a.there.0.borrow_mut().now += 1000;
    t.a.turn(Event::Deadline);
    assert_eq!(pending_effects_of(t.a.model(), machine), [LinkEffect::Reconnect(machine)]);
}

#[test]
fn backoff_fake_clock_and_waiting_statuses_never_auto_retry() {
    // Pure Backoff timing proof (`machines_backoff_fake_clock`): 1, 2, 4, 8, 16, 32, 60, 60 s.
    let mut b = Backoff::default();
    let mut now = Moment(1_000);
    for want_secs in [1u64, 2, 4, 8, 16, 32, 60, 60] {
        let got = b.down(now);
        assert_eq!(got, Duration::from_secs(want_secs));
        now = now.after(got);
    }
    // Up for 30 s: still backing off at 60 s.
    b.up(now);
    assert_eq!(b.down(now.after(Duration::from_secs(30))), BACKOFF_MAX);
    // Up for 1 minute: resets back to 1 s, then doubles to 2 s.
    b.up(now);
    now = now.after(UP_RESET);
    assert_eq!(b.down(now), BACKOFF_MIN);
    assert_eq!(b.down(now), Duration::from_secs(2));

    // Statuses waiting for the user NEVER auto-retry; Offline does; Connect and Rename wake them up.
    for st in [MachineState::NeedsLogin, MachineState::Refused, MachineState::Unsupported] {
        assert!(waits_for_user(st), "{st:?} must wait for user");
    }
    for st in [MachineState::Offline, MachineState::Reconnecting, MachineState::Stale, MachineState::Online, MachineState::Connecting, MachineState::NeedsUpdate, MachineState::NotInstalled] {
        assert!(!waits_for_user(st), "{st:?} must not wait for user");
    }

    let mut cores = TwoCores::new();
    cores.pair_both();
    let conn_gen = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let zero_now = crate::engine::Now { mono: Moment(0), wall: deckhand_protocol::text::Wall::at(0) };

    // Refused: waits for user (no next deadline!).
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, conn_gen, MachineState::Refused, Some(line("not allowed")), None);
    });
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Refused));
    assert!(crate::machines::Machines::next(cores.a.model(), zero_now).is_none());

    // P0 #6: MachineConnect wakes it up AND immediately queues a concrete `Reconnect` effect!
    cores.a.asks(&mut cores.win_a, MachineConnect { machine: cores.id_b });
    assert_eq!(cores.a.answer(&mut cores.win_a), Heard::Done);
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Reconnecting));
    let mut effs = Vec::new();
    cores.a.does(|cx| effs = take_pending_effects(cx, cores.id_b));
    assert_eq!(effs, vec![LinkEffect::Reconnect(cores.id_b)]);

    // NeedsLogin: waits for user, then MachineRename wakes it up with `Reconnect` effect!
    let gen2 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, gen2, MachineState::NeedsLogin, Some(line("login needed")), None);
    });
    assert!(crate::machines::Machines::next(cores.a.model(), zero_now).is_none());
    cores.a.asks(&mut cores.win_a, MachineRename { machine: cores.id_b, name: line("Linux-B2") });
    assert_eq!(cores.a.answer(&mut cores.win_a), Heard::Done);
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Reconnecting));
    assert_eq!(pending_effects_of(cores.a.model(), cores.id_b), vec![LinkEffect::Reconnect(cores.id_b)]);
}

/// P0 #6: `Machines::due` emits concrete domain effects (`Reconnect` after backoff / heartbeat timeout,
/// and `SubscribeWhole` after 30 s bad-full-view retry) instead of discarding them!
#[test]
fn domain_timers_emit_concrete_reconnect_and_subscribe_whole_effects() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    // 1. Offline backoff timer fires -> emits `LinkEffect::Reconnect(id_b)`!
    let g1 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, g1, MachineState::Offline, Some(line("offline")), None);
    });
    assert!(pending_effects_of(cores.a.model(), cores.id_b).is_empty(), "not due yet");
    cores.a.there.0.borrow_mut().now += BACKOFF_MIN.as_millis() as u64;
    cores.a.turn(Event::Deadline);
    let mut effs = Vec::new();
    cores.a.does(|cx| effs = take_pending_effects(cx, cores.id_b));
    assert_eq!(effs, vec![LinkEffect::Reconnect(cores.id_b)], "backoff due must emit Reconnect");

    // 2. Bad whole view 30 s timer fires -> emits `LinkEffect::SubscribeWhole { machine, conn_gen }`!
    let g2 = cores.connect_a_to_b();
    // Send oversized ViewFull to trigger 30 s retry timer.
    let bad_full = CoreMessage::ViewFull(ViewFull { at: ViewRev { epoch: Serial::new(1).unwrap(), rev: Count::new(99).unwrap() }, views: Views::default() });
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g2, bad_full, (deckhand_protocol::limits::VIEWS_BYTES_MAX as usize) + 1).map_err(|v| v.0)).unwrap();
    // Keep heartbeat alive with Pong right before 30 s expires so link stays Online when 30 s fires.
    for _ in 0..10 {
        cores.a.there.0.borrow_mut().now += 2_000;
        let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g2, CoreMessage::Pong(deckhand_protocol::message::Pong { n: Count::new(1).unwrap() }), 16).map_err(|v| v.0)).unwrap();
        cores.a.turn(Event::Deadline);
    }
    assert!(pending_effects_of(cores.a.model(), cores.id_b).is_empty(), "20 s < 30 s");
    for _ in 0..5 {
        cores.a.there.0.borrow_mut().now += 2_000;
        let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g2, CoreMessage::Pong(deckhand_protocol::message::Pong { n: Count::new(2).unwrap() }), 16).map_err(|v| v.0)).unwrap();
        cores.a.turn(Event::Deadline);
    }
    cores.a.does(|cx| effs = take_pending_effects(cx, cores.id_b));
    assert_eq!(effs, vec![LinkEffect::SubscribeWhole { machine: cores.id_b, conn_gen: g2 }], "30 s bad-full retry must emit SubscribeWhole");
    let _ = FULL_RETRY_WAIT;

    // 3. Heartbeat timeout (5 s with viewer attached) -> disconnects g2 and emits `LinkEffect::Reconnect`!
    cores.a.there.0.borrow_mut().now += RECONNECT_AFTER.as_millis() as u64;
    cores.a.turn(Event::Deadline);
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Reconnecting));
    assert!(!crate::machines::is_current_gen(cores.a.model(), cores.id_b, g2), "timed-out gen must be invalidated");
    cores.a.does(|cx| effs = take_pending_effects(cx, cores.id_b));
    assert_eq!(effs, vec![LinkEffect::Reconnect(cores.id_b)]);
}

#[test]
fn keeps_awake_only_when_online_with_running_work_and_views_redact_secrets_and_addresses() {
    let mut cores = TwoCores::new();
    cores.pair_both();
    enable_reachable(&mut cores.b, &mut cores.win_b);

    let now = crate::engine::Now { mono: Moment(0), wall: deckhand_protocol::text::Wall::at(0) };
    assert!(crate::machines::Machines::keeps_awake(cores.b.model(), now), "a receiver must stay available even while idle");
    // Offline: does not keep awake.
    assert!(!crate::machines::Machines::keeps_awake(cores.a.model(), now));

    // Online but idle: does not keep awake.
    let conn_gen = cores.connect_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Online));
    assert!(!crate::machines::Machines::keeps_awake(cores.a.model(), now));

    // Online with running work: keeps awake!
    cores.a.does(|cx| set_running_work(cx, cores.id_b, true));
    assert!(crate::machines::Machines::keeps_awake(cores.a.model(), now));

    // Disabling machines_on stops links and stops keeping awake while keeping stored records!
    cores.a.asks(&mut cores.win_a, MachineSetEnabled { on: false });
    assert_eq!(cores.a.answer(&mut cores.win_a), Heard::Done);
    assert!(!crate::machines::Machines::keeps_awake(cores.a.model(), now));
    assert!(record_of(cores.a.model(), cores.id_b).is_some(), "list is kept when disabled");

    // Re-enable and verify WorkspacesView, SettingsView, StartView, and See::here redaction!
    cores.a.asks(&mut cores.win_a, MachineSetEnabled { on: true });
    assert_eq!(cores.a.answer(&mut cores.win_a), Heard::Done);
    let _gen2 = cores.connect_a_to_b();
    let _ = conn_gen;

    enable_reachable(&mut cores.a, &mut cores.win_a);
    watch_machines(&mut cores.a, &mut cores.win_a);
    let mut browser = cores.a.browser();
    watch_machines(&mut cores.a, &mut browser);
    // Put a diagnostic `said` line on a disconnect and verify browser NEVER sees `address` or `said`!
    let gen3 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, gen3, MachineState::Offline, Some(line("connection refused")), Some(Text::new("ssh: connect to host me@linux-b.local").unwrap()));
    });

    let _ = cores.a.hears(&mut cores.win_a);
    let _ = cores.a.hears(&mut browser);
    let win_ws = cores.win_a.views.views().workspaces.as_ref().expect("window has workspaces view").clone();
    let br_ws = browser.views.views().workspaces.as_ref().expect("browser has workspaces view").clone();

    assert_eq!(win_ws.here.machine, cores.id_a);
    assert_eq!(win_ws.here.state, MachineState::Here);
    assert_eq!(win_ws.machines.len(), 1);
    assert_eq!(win_ws.machines[0].address.as_ref().map(Line::as_str), Some("me@linux-b.local"));
    assert!(win_ws.machines[0].said.is_some());

    // Browser sees the machine row, NEVER local address or ssh stderr!
    assert_eq!(br_ws.machines.len(), 1);
    assert!(br_ws.machines[0].address.is_none(), "browser must never see local ssh target/address");
    assert!(br_ws.machines[0].said.is_none(), "browser must never see local ssh stderr");

    // SettingsView reflects machines_on and reachable.
    let win_set = cores.win_a.views.views().settings.as_ref().expect("settings view");
    assert!(win_set.machines_on);
    assert!(win_set.reachable);

    // StartView: BEFORE B's mirrored StartView arrives, an online machine defaults to a single `pi` row;
    // AFTER B's real mirrored StartView arrives, StartView reflects B's mirrored rows!
    let _gen4 = cores.connect_a_to_b();
    let _ = cores.a.hears(&mut cores.win_a);
    let start = cores.win_a.views.views().start.as_ref().expect("start view");
    let remote_start = start.machines.as_ref().expect("online machine in start view");
    assert_eq!(remote_start.len(), 1);
    assert_eq!(remote_start[0].machine, cores.id_b);
    assert!(!remote_start[0].rows.is_empty(), "mirrored start rows present");
    // Also verify default `pi` fallback when an online link has no mirrored StartView yet.
    let mut fresh = TwoCores::new();
    fresh.pair_both();
    let fg = fresh.a.tries(|cx| adopt_connection(cx, fresh.id_b)).unwrap().0;
    let w = Welcome {
        protocol: PROTOCOL.speaks,
        core: CoreInfo { machine: fresh.id_b, name: line("Linux-B"), epoch: Serial::new(1).unwrap(), os: line("linux"), arch: line("x86_64"), managed: false, version: None, runs_without_login: None },
        store_epoch: StoreEpoch(1),
        caller: deckhand_protocol::caller::Caller::UserElsewhere { machine: fresh.id_a },
        commands: vec![],
        again: None,
    };
    let _ = fresh.a.tries(|cx| on_core_message(cx, fresh.id_b, fg, CoreMessage::Welcome(w), 128).map_err(|v| v.0)).unwrap();
    watch_machines(&mut fresh.a, &mut fresh.win_a);
    let _ = fresh.a.hears(&mut fresh.win_a);
    let fallback_start = fresh.win_a.views.views().start.as_ref().unwrap().machines.as_ref().unwrap();
    assert_eq!(fallback_start[0].rows[0].harness.as_str(), "pi");

    // PrivateKey Debug redacts completely and never leaks raw bytes into views/errors/Debug.
    let secret_bytes = [0xDEu8; 32];
    let priv_key = PrivateKey::from_bytes(secret_bytes);
    let debug_text = format!("{priv_key:?}");
    assert!(!debug_text.contains("de") && !debug_text.contains("DE") && !debug_text.contains("222"), "PrivateKey Debug leaked bytes: {debug_text}");
    assert_eq!(debug_text, "PrivateKey(<redacted>)");
    let ws_json = serde_json::to_string(&win_ws).unwrap();
    assert!(!ws_json.contains(&"de".repeat(16)));
}

/// P1 #12: allowlist matches real `deckhand_release::Target::HERE` spellings (`macos`/`linux` + `arm64`/`x86_64`)
/// and real `testing::setup()`, while hostile or legacy spellings keep previous validated metadata.
#[test]
fn hostile_hello_os_arch_keeps_previous_validated_values() {
    let old_os = line("macos");
    let old_arch = line("arm64");
    // All real release targets (`linux-x86_64`, `macos-arm64`, `macos-x86_64`) + real `testing::setup()` pass!
    let default_setup = setup();
    assert_eq!(clean_os_arch(default_setup.os.as_str(), default_setup.arch.as_str(), &line(""), &line("")), (default_setup.os.clone(), default_setup.arch.clone()));
    for (os, arch) in [("linux", "x86_64"), ("macos", "arm64"), ("macos", "x86_64")] {
        assert_eq!(clean_os_arch(os, arch, &line(""), &line("")), (line(os), line(arch)));
    }
    // Hostile or legacy spellings keep previous validated values.
    for (bad_os, bad_arch) in [("freebsd", "arm64"), ("linux", "mips64"), ("darwin", "arm64"), ("linux", "amd64"), ("EvilOS", "badarch")] {
        assert_eq!(clean_os_arch(bad_os, bad_arch, &old_os, &old_arch), (old_os.clone(), old_arch.clone()));
    }

    // End-to-end through pairing and `Welcome` with real `Setup` -> stored record keeps `linux` + `x86_64`!
    let mut cores = TwoCores::new();
    cores.pair_both();
    assert_eq!(record_of(cores.a.model(), cores.id_b).unwrap().os.as_str(), "linux");
    assert_eq!(record_of(cores.a.model(), cores.id_b).unwrap().arch.as_str(), "x86_64");
    assert_eq!(record_of(cores.b.model(), cores.id_a).unwrap().os.as_str(), "macos");
    assert_eq!(record_of(cores.b.model(), cores.id_a).unwrap().arch.as_str(), "arm64");

    let conn_gen = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let welcome = Welcome {
        protocol: PROTOCOL.speaks,
        core: CoreInfo {
            machine: cores.id_b,
            name: line("Linux-B"),
            epoch: Serial::new(1).unwrap(),
            os: line("EvilOS"),
            arch: line("badarch"),
            managed: false,
            version: None,
            runs_without_login: None,
        },
        store_epoch: StoreEpoch(1),
        caller: deckhand_protocol::caller::Caller::UserElsewhere { machine: cores.id_a },
        commands: vec![],
        again: None,
    };
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, conn_gen, CoreMessage::Welcome(welcome), 200).map_err(|v| v.0)).unwrap();
    assert_eq!(eff.core_info.unwrap().os.as_str(), "");
    assert_eq!(record_of(cores.a.model(), cores.id_b).unwrap().os.as_str(), "linux", "validated stored os stays intact");
    assert_eq!(record_of(cores.a.model(), cores.id_b).unwrap().arch.as_str(), "x86_64", "validated stored arch stays intact");
}

/// Parity audit: unread rows in `machines`, `machines_settings`, and `machines_removed` stay intact in store
/// and allow LESS (never more).
#[test]
fn unread_machine_rows_allow_less_and_stay_intact_in_store() {
    let mut desk = Desk::of(setup(), &crate::engine::testing::ALL);
    let unread_machine = MachineId([0xEE; 8]);
    let unread_key = format!(r#""{unread_machine}""#);
    {
        let mut w = desk.there.0.borrow_mut();
        w.store.insert(("machines".into(), unread_key.clone()), r#"{"future_v99_field":true}"#.into());
        w.store.insert(("machines_settings".into(), "null".into()), r#"{"enabled":"not-a-bool"}"#.into());
        w.store.insert(("machines_removed".into(), unread_key.clone()), r#""not-a-number""#.into());
        w.on_drive = w.store.clone();
    }
    desk.restart(Ends::Killed);

    // Unread settings row: allows LESS (`enabled == false` and `reachable == false`).
    assert!(!is_enabled(desk.model()), "unread settings must disable rather than enable");
    assert!(!is_reachable(desk.model()), "unread settings must never allow incoming links");

    // Unread machine record: refused by `lets_in`, not silently overwritten.
    assert!(lets_in(desk.model(), unread_machine).is_err());

    // Unread removal tombstone: `complete_login` refuses with `CoreOutdated`, never assuming rev 0!
    assert_eq!(desk.tries(|cx| complete_login(cx, unread_machine, 0)).unwrap_err().code(), ErrorCode::CoreOutdated);

    // Unread rows remain intact in the store!
    let store = &desk.there.0.borrow().store;
    assert_eq!(store.get(&("machines".into(), unread_key.clone())).map(String::as_str), Some(r#"{"future_v99_field":true}"#));
    assert_eq!(store.get(&("machines_settings".into(), "null".into())).map(String::as_str), Some(r#"{"enabled":"not-a-bool"}"#));
    assert_eq!(store.get(&("machines_removed".into(), unread_key)).map(String::as_str), Some(r#""not-a-number""#));
}

#[test]
fn awaiting_pairing_refuses_connect_auth_and_sync_until_genuinely_paired() {
    use crate::machines::{AwaitingPairing, PairStage, add_awaiting_pairing, allowed_peers, awaiting_pairings, begin_dial, bind_ssh, machine_for_key, outbound_peer, seed_reconnects, take_ssh};
    use deckhand_protocol::command::desk::MachineRepair;

    let mut t = TwoCores::new();
    enable_reachable(&mut t.a, &mut t.win_a);
    let mut browser = t.a.browser();
    watch_machines(&mut t.a, &mut t.win_a);
    watch_machines(&mut t.a, &mut browser);

    let row = t.a.commits(|cx| add_awaiting_pairing(cx, AwaitingPairing { name: "Lab Box".into(), target: "alice@lab.local".into(), os: Some(line("linux")), arch: Some(line("x86_64")) })).unwrap();
    let placeholder = row.machine;
    assert_eq!(row.name.as_str(), "Lab Box");
    assert_eq!(row.target.as_str(), "alice@lab.local");
    assert_eq!(row.os.as_ref().map(Line::as_str), Some("linux"));
    assert_eq!(row.arch.as_ref().map(Line::as_str), Some("x86_64"));

    // NO fake public key, NO record, NO outbound/inbound auth, NO reconnect, NO auto-SSH!
    assert!(record_of(t.a.model(), placeholder).is_none());
    assert!(outbound_peer(t.a.model(), placeholder).is_none());
    assert!(lets_in(t.a.model(), placeholder).is_err());
    assert!(machine_for_key(t.a.model(), PublicKey([0u8; 32])).is_none());
    assert!(allowed_peers(t.a.model()).is_empty());
    assert!(link_state(t.a.model(), placeholder).is_none());
    t.a.does(seed_reconnects);
    assert!(pending_effects_of(t.a.model(), placeholder).is_empty());
    assert!(t.a.commits(|cx| Ok(begin_dial(cx, placeholder))).unwrap().is_none());
    assert!(t.a.commits(|cx| Ok(take_ssh(cx))).unwrap().is_none());
    assert!(t.a.tries(|cx| adopt_connection(cx, placeholder)).is_err());

    // MachineConnect refuses with NotAccepting until genuinely paired.
    t.a.asks(&mut t.win_a, MachineConnect { machine: placeholder });
    assert!(matches!(t.a.answer(&mut t.win_a), Heard::Refused(ErrorCode::NotAccepting)));

    // Local view exposes name, SSH target, OS, arch, and "Pair again" prompt; browser never sees SSH target.
    let _ = t.a.hears(&mut t.win_a);
    let _ = t.a.hears(&mut browser);
    let win_row = t.win_a.views.views().workspaces.as_ref().unwrap().machines.iter().find(|m| m.machine == placeholder).unwrap();
    assert_eq!(win_row.name.as_str(), "Lab Box");
    assert_eq!(win_row.state, MachineState::Offline);
    assert_eq!(win_row.os.as_str(), "linux");
    assert_eq!(win_row.arch.as_str(), "x86_64");
    assert_eq!(win_row.address.as_ref().map(Line::as_str), Some("alice@lab.local"));
    assert!(win_row.problem.as_ref().is_some_and(|p| p.as_str().contains("Pair again")));
    let browser_row = browser.views.views().workspaces.as_ref().unwrap().machines.iter().find(|m| m.machine == placeholder).unwrap();
    assert_eq!(browser_row.name.as_str(), "Lab Box");
    assert!(browser_row.address.is_none(), "browser must never see local SSH target");

    // Survives restart without starting SSH or creating a paired record.
    t.a.restart(Ends::Killed);
    t.a.does(|cx| crate::machines::set_local_public_key(cx, t.key_a));
    t.win_a = t.a.window();
    assert_eq!(awaiting_pairings(t.a.model()), vec![row]);
    assert!(record_of(t.a.model(), placeholder).is_none());
    assert!(t.a.commits(|cx| Ok(take_ssh(cx))).unwrap().is_none());
    let key = crate::machines::PairKey { local: t.id_a, peer: placeholder };
    assert_eq!(pending_pair_of(t.a.model(), &key).unwrap().stage, PairStage::NeedsPairing);

    // Explicit Pair again (`MachineRepair`) transitions NeedsPairing -> Started -> genuine two-sided pair.
    t.a.asks(&mut t.win_a, MachineRepair { machine: placeholder, cancel: None });
    assert_eq!(t.a.answer(&mut t.win_a), Heard::Done);
    let job = t.a.commits(|cx| Ok(take_ssh(cx).unwrap())).unwrap();
    assert_eq!(job.stage, PairStage::Started);
    let start_handle = crate::machines::PairHandle { key: job.key, attempt: job.attempt };
    let (handle, offer) = t.a.commits(|cx| bind_ssh(cx, &start_handle, t.id_b, t.key_b)).unwrap();
    let (remote, commit) = t.b.commits(|cx| accept_pair_offer(cx, offer, t.key_b, &[line("100.64.0.9:7434")])).unwrap();
    let rev = commit.responder_removal_rev;
    t.a.commits(|cx| commit_pair_local(cx, &handle, commit)).unwrap();
    t.b.commits(|cx| commit_pair_remote(cx, &remote, rev)).unwrap();

    assert!(awaiting_pairings(t.a.model()).is_empty());
    let paired = record_of(t.a.model(), t.id_b).unwrap();
    assert_eq!(paired.name.as_str(), "Lab Box");
    assert_eq!(paired.public_key, t.key_b);
    assert_eq!(paired.how.target().map(Line::as_str), Some("alice@lab.local"));
    assert!(outbound_peer(t.a.model(), t.id_b).is_some());
}

#[test]
fn responder_pairing_respects_combined_paired_and_awaiting_capacity() {
    use crate::machines::{AwaitingPairing, MACHINES_MAX, PairOffer, add_awaiting_pairing};

    let mut t = TwoCores::new();
    enable_reachable(&mut t.b, &mut t.win_b);

    // Fill 63 awaiting-pairing slots on responder `b`.
    t.b.commits(|cx| {
        for i in 0..(MACHINES_MAX - 1) {
            add_awaiting_pairing(cx, AwaitingPairing { name: format!("Box {i}"), target: format!("u@box-{i}.local"), os: Some(line("linux")), arch: Some(line("x86_64")) })?;
        }
        Ok(())
    })
    .unwrap();

    // Accept an incoming offer at 63 awaiting (allowed), then fill the 64th awaiting slot before remote commit.
    let offer = PairOffer {
        initiator_attempt: 1,
        initiator_machine: t.id_a,
        initiator_key: t.key_a,
        initiator_name: line("Peer A"),
        initiator_addresses: vec![],
        initiator_os: line("linux"),
        initiator_arch: line("x86_64"),
        initiator_version: Some(line("0.33.0")),
        initiator_managed: false,
        initiator_runs_without_login: None,
    };
    let (remote, commit) = t.b.commits(|cx| accept_pair_offer(cx, offer.clone(), t.key_b, &[line("100.64.0.9:7434")])).unwrap();
    t.b.commits(|cx| add_awaiting_pairing(cx, AwaitingPairing { name: "Box 63".into(), target: "u@box-63.local".into(), os: Some(line("linux")), arch: Some(line("x86_64")) })).unwrap();

    // Committing the responder pairing at 64 awaiting must refuse cleanly with TooLarge (never panic with 65 > 64!).
    let err = t.b.tries(|cx| commit_pair_remote(cx, &remote, commit.responder_removal_rev)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::TooLarge);
    assert!(record_of(t.b.model(), t.id_a).is_none());

    // A brand-new incoming offer at 64 awaiting is also refused immediately by accept_pair_offer with TooLarge.
    let other_offer = PairOffer { initiator_machine: MachineId([0xEE; 8]), initiator_key: PublicKey([0x77; 32]), ..offer };
    let err2 = t.b.tries(|cx| accept_pair_offer(cx, other_offer, t.key_b, &[line("100.64.0.9:7434")])).unwrap_err();
    assert_eq!(err2.code(), ErrorCode::TooLarge);
}
