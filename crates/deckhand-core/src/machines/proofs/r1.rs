//! R1 contract proofs: paired identity records, two-sided pairing commit, self-pairing refusal,
//! targets & names, case-insensitive uniqueness, backoff, waiting statuses, keeps_awake, views, and secret redaction.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::{ConfirmCancel, MachineConnect, MachinePair, MachineRemove, MachineRename, MachineReply, MachineSetEnabled, MachineSetReachable},
    error::ErrorCode,
    hello::{CoreInfo, Welcome},
    id::{MachineId, StoreEpoch},
    message::CoreMessage,
    number::Serial,
    text::{Line, Text},
    version::PROTOCOL,
    view::MachineState,
};

use super::{TwoCores, confirm_ok, enable_reachable, line, make_desk, watch_machines};
use crate::{
    engine::testing::{Ends, Heard},
    machines::{
        BACKOFF_MAX, BACKOFF_MIN, Backoff, PairCommit, PairOffer, PairedHow, PrivateKey, PublicKey, UP_RESET, accept_pair_offer, adopt_connection, begin_pair_with_identity, cancel_pair, clean_name,
        clean_os_arch, clean_target, commit_pair_local, commit_pair_remote, complete_login, default_name, is_enabled, is_reachable, lets_in, link_state, on_core_message, on_disconnect,
        pending_pair_of, record_of, removal_rev_of, set_running_work, validate_name, validate_target, waits_for_user,
    },
    model::Domain,
};

#[test]
fn target_cleaning_validation_and_default_names() {
    assert_eq!(clean_target("  ssh me@nuc.home.arpa "), "me@nuc.home.arpa");
    assert_eq!(clean_target("ssh://me@nuc/"), "me@nuc");
    assert_eq!(clean_target("SSH nuc"), "nuc");
    assert_eq!(clean_target("sshbox"), "sshbox");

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

    // Default display names.
    assert_eq!(default_name("me@nuc.home.arpa"), "nuc");
    assert_eq!(default_name("studio-mac-mini.local"), "studio-mac-mini");
    assert_eq!(default_name("nuc"), "nuc");
    assert_eq!(default_name("me@192.168.1.5"), "192.168.1.5");
    assert_eq!(default_name("Lab-Box"), "Lab-Box");

    // Machine names: single line, stripped bidi/control, <= 64 UTF-8 bytes on whole char boundary.
    assert_eq!(clean_name("  my\tbox\u{202e} "), "my box");
    let long = clean_name(&"é".repeat(50));
    assert!(long.len() <= 64 && long.len() == 64);
    assert!(validate_name("   ").is_err());
}

#[test]
fn self_pairing_is_refused_by_identity_and_by_key_before_storing_anything() {
    let mut desk = make_desk("Mac-A", "darwin", "arm64", 0xAA);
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
        initiator_machine: self_id,
        initiator_key: other_key,
        initiator_name: line("clone"),
        initiator_addresses: vec![],
        initiator_os: line("darwin"),
        initiator_arch: line("arm64"),
        initiator_version: None,
        initiator_managed: false,
        initiator_runs_without_login: None,
    };
    assert_eq!(desk.tries(|cx| accept_pair_offer(cx, offer_same_id, self_key, &[])).unwrap_err().code(), ErrorCode::BadArguments);

    let offer_same_key = PairOffer {
        initiator_machine: other_id,
        initiator_key: self_key,
        ..PairOffer {
            initiator_machine: other_id,
            initiator_key: self_key,
            initiator_name: line("clone2"),
            initiator_addresses: vec![],
            initiator_os: line("darwin"),
            initiator_arch: line("arm64"),
            initiator_version: None,
            initiator_managed: false,
            initiator_runs_without_login: None,
        }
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
    let (key_a, offer) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Ssh { target: line("me@linux-b") }, &[])).unwrap();
    assert!(pending_pair_of(cores.a.model(), &key_a).is_some());
    assert!(record_of(cores.a.model(), cores.id_b).is_none());

    // Step 2: responder B accepts offer -> written down by BOTH identities in pending, STILL NOT trusted by `lets_in`!
    let (key_b, commit) = cores.b.tries(|cx| accept_pair_offer(cx, offer.clone(), cores.key_b, &[line("100.64.0.2:7434")])).unwrap();
    assert!(pending_pair_of(cores.b.model(), &key_b).is_some());
    assert_eq!(key_b.local, cores.id_b);
    assert_eq!(key_b.peer, cores.id_a);
    assert!(record_of(cores.b.model(), cores.id_a).is_none());
    assert_eq!(lets_in(cores.b.model(), cores.id_a).unwrap_err().code(), ErrorCode::NotAccepting, "uncommitted peer must never be trusted");

    // Suppose A cancels or local save fails before A commits: neither side trusts the other.
    assert!(cores.a.tries(|cx| Ok(cancel_pair(cx, &key_a))).unwrap());
    assert!(pending_pair_of(cores.a.model(), &key_a).is_none());
    assert!(lets_in(cores.b.model(), cores.id_a).is_err());

    // On retry, B reconciles the lingering pending entry cleanly by the same `(local, peer)` identity pair,
    // then both sides commit and B trusts A.
    let (key_a2, offer2) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Ssh { target: line("me@linux-b") }, &[])).unwrap();
    let (key_b2, commit2) = cores.b.tries(|cx| accept_pair_offer(cx, offer2, cores.key_b, &[line("100.64.0.2:7434")])).unwrap();
    assert_eq!(key_b2, key_b);
    let _ = commit; // first commit discarded after cancel
    cores.a.tries(|cx| commit_pair_local(cx, &key_a2, commit2)).unwrap();
    cores.b.tries(|cx| commit_pair_remote(cx, &key_b2)).unwrap();

    assert!(pending_pair_of(cores.a.model(), &key_a2).is_none());
    assert!(pending_pair_of(cores.b.model(), &key_b2).is_none());
    assert!(lets_in(cores.b.model(), cores.id_a).is_ok(), "trusted only after both commits");
}

#[test]
fn late_login_and_late_commit_never_undo_a_later_removal_even_across_restart() {
    let mut cores = TwoCores::new();
    let (key_a, offer) = cores.a.tries(|cx| begin_pair_with_identity(cx, cores.id_b, cores.key_b, "Linux-B", PairedHow::Ssh { target: line("me@linux-b") }, &[])).unwrap();
    let (_, commit) = cores.b.tries(|cx| accept_pair_offer(cx, offer, cores.key_b, &[])).unwrap();

    // User removes the pending machine before the commit arrives!
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    assert_eq!(removal_rev_of(cores.a.model(), cores.id_b), 1);

    // Late commit MUST fail and never resurrect the machine.
    assert_eq!(cores.a.tries(|cx| commit_pair_local(cx, &key_a, commit)).unwrap_err().code(), ErrorCode::Gone);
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

#[test]
fn pair_rename_case_insensitive_and_remove_preserves_addresses() {
    let mut desk = make_desk("Mac-A", "darwin", "arm64", 0x10);
    let mut win = desk.window();

    // Pair first machine via SSH target string.
    desk.asks(&mut win, MachinePair { target: line("ssh me@nuc.home.arpa"), name: None });
    let first: MachineReply = desk.reply::<MachinePair>(&mut win);

    // Pair second machine with same host label -> falls back to full target; duplicate target refused.
    desk.asks(&mut win, MachinePair { target: line("ssh://me2@nuc.lan/"), name: None });
    let second: MachineReply = desk.reply::<MachinePair>(&mut win);
    assert_ne!(first.machine, second.machine);

    desk.asks(&mut win, MachinePair { target: line("me@nuc.home.arpa"), name: None });
    assert!(matches!(desk.answer(&mut win), Heard::Refused(ErrorCode::AlreadyExists)));

    // Commit both pending pairs into stored records so rename/remove operate on full records.
    let self_id = desk.model().engine.machine();
    let commit = |peer_id: MachineId, key_byte: u8| PairCommit {
        responder_machine: peer_id,
        responder_key: PublicKey([key_byte; 32]),
        responder_name: line("remote"),
        responder_addresses: vec![line("100.64.0.10:7434")],
        responder_os: line("linux"),
        responder_arch: line("amd64"),
        responder_version: Some(line("0.33.0")),
        responder_managed: true,
        responder_runs_without_login: Some(true),
        responder_removal_rev: 0,
    };
    let id1 = MachineId([1; 8]);
    let id2 = MachineId([2; 8]);
    desk.tries(|cx| commit_pair_local(cx, &crate::machines::PairKey { local: self_id, peer: first.machine }, commit(id1, 0x31))).unwrap();
    desk.tries(|cx| commit_pair_local(cx, &crate::machines::PairKey { local: self_id, peer: second.machine }, commit(id2, 0x32))).unwrap();

    assert_eq!(record_of(desk.model(), id1).unwrap().name.as_str(), "nuc");
    assert_eq!(record_of(desk.model(), id2).unwrap().name.as_str(), "me2@nuc.lan");

    // Rename changes ONLY the name (cleaned), NEVER the target/addresses.
    desk.asks(&mut win, MachineRename { machine: id1, name: line("  Lab box ") });
    assert_eq!(desk.answer(&mut win), Heard::Done);
    let rec1 = record_of(desk.model(), id1).unwrap();
    assert_eq!(rec1.name.as_str(), "Lab box");
    assert_eq!(rec1.how.target().unwrap().as_str(), "me@nuc.home.arpa");
    assert_eq!(rec1.addresses, vec![line("100.64.0.10:7434")]);

    // Case-insensitive collision with another machine is refused.
    desk.asks(&mut win, MachineRename { machine: id1, name: line("ME2@NUC.LAN") });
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
    assert_eq!(record_of(desk.model(), id2).unwrap().name.as_str(), "me2@nuc.lan");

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

    // MachineConnect wakes it up.
    cores.a.asks(&mut cores.win_a, MachineConnect { machine: cores.id_b });
    assert_eq!(cores.a.answer(&mut cores.win_a), Heard::Done);
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Reconnecting));

    // NeedsLogin: waits for user, then MachineRename wakes it up!
    let gen2 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, gen2, MachineState::NeedsLogin, Some(line("login needed")), None);
    });
    assert!(crate::machines::Machines::next(cores.a.model(), zero_now).is_none());
    cores.a.asks(&mut cores.win_a, MachineRename { machine: cores.id_b, name: line("Linux-B2") });
    assert_eq!(cores.a.answer(&mut cores.win_a), Heard::Done);
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Reconnecting));
}

#[test]
fn keeps_awake_only_when_online_with_running_work_and_views_redact_secrets_and_addresses() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    watch_machines(&mut cores.a, &mut cores.win_a);
    let mut browser = cores.a.browser();
    watch_machines(&mut cores.a, &mut browser);

    let now = crate::engine::Now { mono: Moment(0), wall: deckhand_protocol::text::Wall::at(0) };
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
        core: CoreInfo { machine: fresh.id_b, name: line("Linux-B"), epoch: Serial::new(1).unwrap(), os: line("linux"), arch: line("amd64"), managed: false, version: None, runs_without_login: None },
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

#[test]
fn hostile_hello_os_arch_keeps_previous_validated_values() {
    let old_os = line("darwin");
    let old_arch = line("arm64");
    assert_eq!(clean_os_arch("freebsd", "arm64", &old_os, &old_arch), (old_os.clone(), old_arch.clone()));
    assert_eq!(clean_os_arch("linux", "mips64", &old_os, &old_arch), (old_os.clone(), old_arch.clone()));
    assert_eq!(clean_os_arch("linux", "amd64", &old_os, &old_arch), (line("linux"), line("amd64")));

    // End-to-end through `on_core_message` Welcome with hostile os/arch.
    let mut cores = TwoCores::new();
    cores.pair_both();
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
}
