//! Proofs for Web access settings, pairing codes, two-secret auth, revoke/unpair,
//! failed-commit rollback, last-seen throttling, hourly expiry, and SettingsView redaction.

use std::time::Duration;

use deckhand_protocol::{
    command::desk::{Done, ListenAt, WebDevices, WebDevicesReply, WebPair, WebRevoke, WebSetAccess, WebSetListen},
    error::ErrorCode,
    id::ClientId,
    message::CoreMessage,
    policy::Level,
    text::{Line, Secret, SocketAddress, Wall},
    view::ViewName,
    which::Yes,
};
use proptest::prelude::*;

use super::*;
use crate::{
    engine::testing::Ends,
    model::place::Words,
    web::{
        AuthError, CODE_ALPHABET, CODE_LEN, CODE_LIFE, CODE_TRIES_MAX, DEVICE_IDLE_SECS, DEVICES_MAX, LAST_SEEN_MIN_MS, NAME_BYTES_MAX, PairOutcome, SWEEP_EVERY, UnpairOutcome, Web,
        authenticate_both, authenticate_cookie, effective_listen_address, format_code, is_on, lets_in, lets_in_at, normalize_code, pair_redeem, paired_at, report_listener, touch_last_seen, unpair,
        whoami,
    },
};

#[test]
fn web_access_confirmation_and_off_preserves_devices_while_voiding_code_and_closing_links() {
    let mut w = WebDesk::new();

    // Off by default, Web does not keep core awake, WebPair refused with SwitchedOff lift.
    assert!(!is_on(w.desk.model()));
    assert!(!<Web as crate::model::Domain>::keeps_awake(w.desk.model(), w.now()));
    let err = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap_err();
    assert_eq!(err.code(), ErrorCode::SwitchedOff);
    assert!(err.lift().is_some());

    // Turning ON asks for confirmation; once confirmed, keeps core awake and allows pairing.
    w.enable_web();
    assert!(is_on(w.desk.model()));
    assert!(<Web as crate::model::Domain>::keeps_awake(w.desk.model(), w.now()));
    assert!(w.desk.model().keeps_awake(w.now()));

    let creds = w.pair_browser("Phone");
    let mut browser = w.connect_browser(&creds.device, &creds.key).expect("paired browser connects");

    // Open another pairing code, then turn Web access OFF.
    let pending = w.run_cmd_window::<WebPairReply>(WebPair {}).expect("code opened");
    assert!(w.window_settings().web.pairing.is_some());

    let _: Done = w.run_cmd_window(WebSetAccess { on: false }).expect("turn off without prompt");
    assert!(!is_on(w.desk.model()));
    assert!(!<Web as crate::model::Domain>::keeps_awake(w.desk.model(), w.now()));

    // Turning OFF invalidated the active pairing code, closed live browser links with SwitchedOff
    // (so the browser preserves its pairing key), and preserved paired devices!
    assert!(w.window_settings().web.pairing.is_none());
    let last = w.desk.last_words(browser.link);
    assert!(last.iter().any(|m| matches!(m, CoreMessage::Refused(r) if r.refusal.code() == ErrorCode::SwitchedOff)));
    assert_eq!(w.desk.caller(&browser), None);

    let devices: WebDevicesReply = w.run_cmd_window(WebDevices {}).expect("list devices");
    assert_eq!(devices.devices.len(), 1);
    assert_eq!(devices.devices[0].device, creds.device);

    // Neither old code redemption nor browser reconnect works while off; a paired browser racing hello
    // while off also gets SwitchedOff so it keeps its key, while an unknown browser gets NotAccepting.
    let outcome = w.desk.commits(|cx| pair_redeem(cx, pending.code.reveal(), "Late")).unwrap();
    assert_eq!(outcome, PairOutcome::NoCode);
    assert_eq!(w.connect_browser(&creds.device, &creds.key).err().expect("refused while off").code(), ErrorCode::SwitchedOff);
    assert_eq!(w.connect_browser(&"dev_unknown01".parse().unwrap(), &creds.key).err().expect("unknown device refused").code(), ErrorCode::NotAccepting);

    // Turning back ON restores access for the preserved paired device (still no old pairing code).
    w.enable_web();
    let outcome = w.desk.commits(|cx| pair_redeem(cx, pending.code.reveal(), "StillVoid")).unwrap();
    assert_eq!(outcome, PairOutcome::NoCode);
    browser = w.connect_browser(&creds.device, &creds.key).expect("preserved device reconnects");
    assert!(w.desk.caller(&browser).is_some());
}

#[test]
fn pairing_code_normalization_alphabet_replacement_single_use_and_expiry() {
    let mut w = WebDesk::new();
    w.enable_web();

    // No code open yet.
    assert_eq!(w.desk.commits(|cx| pair_redeem(cx, "ABCDEFGH", "Phone")).unwrap(), PairOutcome::NoCode);

    // Normalization unit checks.
    assert_eq!(normalize_code("abcd-efgh"), Some(*b"ABCDEFGH"));
    assert_eq!(normalize_code("  a b - c d  e f - g h "), Some(*b"ABCDEFGH"));
    assert_eq!(normalize_code("ABCD-EFG"), None); // too short
    assert_eq!(normalize_code("ABCD-EFGHK"), None); // too long
    for bad_char in ['I', 'L', 'O', '0', '1', 'i', 'l', 'o', '!'] {
        let s = format!("ABCDEFG{bad_char}");
        assert_eq!(normalize_code(&s), None, "ambiguous/invalid char {bad_char} must be rejected");
    }

    // Issue code 1, then replace with code 2; code 1 must no longer work.
    let first = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    let second = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    assert_ne!(first.code.reveal(), second.code.reveal());
    for ch in second.code.reveal().replace('-', "").bytes() {
        assert!(CODE_ALPHABET.contains(&ch), "generated code char outside alphabet");
    }
    assert_eq!(w.desk.commits(|cx| pair_redeem(cx, first.code.reveal(), "Old")).unwrap(), PairOutcome::Wrong);

    // Redeem code 2 with lowercase + spaces + dashes -> Paired, single-use.
    let messy = format!("  {}  ", second.code.reveal().to_ascii_lowercase().replace('-', " - "));
    let paired = w.desk.commits(|cx| pair_redeem(cx, &messy, "  My phone \x1b[31m ")).unwrap();
    let PairOutcome::Paired(creds) = paired else { panic!("expected Paired") };
    assert!(!creds.name.as_str().contains('\x1b'));
    assert_eq!(creds.cookie.reveal().len(), 64);
    assert_eq!(creds.key.reveal().len(), 64);
    assert_ne!(creds.cookie.reveal(), creds.key.reveal());
    assert!(paired_at(w.desk.model(), &creds.device).is_some());

    // Second use of the same code -> NoCode.
    assert_eq!(w.desk.commits(|cx| pair_redeem(cx, second.code.reveal(), "Replay")).unwrap(), PairOutcome::NoCode);

    // Expiry after 2 minutes -> NoCode.
    let expiring = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    w.later(CODE_LIFE + Duration::from_secs(1));
    assert_eq!(w.desk.commits(|cx| pair_redeem(cx, expiring.code.reveal(), "Late")).unwrap(), PairOutcome::NoCode);
}

#[test]
fn five_wrong_tries_void_active_code() {
    let mut w = WebDesk::new();
    w.enable_web();
    let reply = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    let code = reply.code.reveal().to_string();
    let wrong = if code.starts_with('A') { "BBBB-BBBB" } else { "AAAA-AAAA" };

    for i in 0..CODE_TRIES_MAX {
        let out = w.desk.commits(|cx| pair_redeem(cx, wrong, "Attacker")).unwrap();
        assert_eq!(out, PairOutcome::Wrong, "wrong attempt {i}");
    }
    // 6th attempt with the RIGHT code must now fail with NoCode because the 5th strike voided it.
    let after = w.desk.commits(|cx| pair_redeem(cx, &code, "Legit")).unwrap();
    assert_eq!(after, PairOutcome::NoCode);
    assert!(w.window_settings().web.pairing.is_none());
}

#[test]
fn full_32_device_table_consumes_valid_code_and_returns_distinct_full_refusal() {
    let mut w = WebDesk::new();
    w.enable_web();
    let mut ids = Vec::new();
    for i in 0..DEVICES_MAX {
        let creds = w.pair_browser(&format!("Device {i}"));
        ids.push(creds.device);
    }
    assert_eq!(w.desk.model()[Web].devices.len(), DEVICES_MAX);

    let reply = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    let code = reply.code.reveal().to_string();
    let full = w.desk.commits(|cx| pair_redeem(cx, &code, "Device 33")).unwrap();
    assert_eq!(full, PairOutcome::Full);
    // Code was consumed even though table was full!
    assert_eq!(w.desk.commits(|cx| pair_redeem(cx, &code, "Retry")).unwrap(), PairOutcome::NoCode);

    // Revoking one frees a slot.
    let _: Done = w.run_cmd_window(WebRevoke { device: ids[0].clone() }).unwrap();
    let creds33 = w.pair_browser("Device 33");
    assert_eq!(w.desk.model()[Web].devices.len(), DEVICES_MAX);
    assert!(paired_at(w.desk.model(), &creds33.device).is_some());
}

#[test]
fn device_name_cleaning_64_byte_truncation_and_browser_default() {
    let mut w = WebDesk::new();
    w.enable_web();

    let empty = w.pair_browser("   \t\n\u{200b}  ");
    assert_eq!(empty.name.as_str(), "Browser");

    let long_utf8 = "é".repeat(50); // 100 UTF-8 bytes
    let truncated = w.pair_browser(&long_utf8);
    assert!(truncated.name.as_str().len() <= NAME_BYTES_MAX);
    assert!(!truncated.name.as_str().is_empty());
}

#[test]
fn two_independent_secrets_cookie_key_separation_whoami_and_unpair() {
    let mut w = WebDesk::new();
    w.enable_web();
    let c1 = w.pair_browser("Phone");
    let c2 = w.pair_browser("Laptop");
    let now = w.now().wall;

    // Neither raw secret appears in stored JSON!
    let stored_json = serde_json::to_string(&w.desk.model()[Web].devices.get(&c1.device).unwrap()).unwrap();
    assert!(!stored_json.contains(c1.cookie.reveal()), "cookie secret leaked into stored record");
    assert!(!stored_json.contains(c1.key.reveal()), "page key leaked into stored record");

    // Cookie auth alone works for whoami (returns device, name, core name, version, max_age).
    assert_eq!(authenticate_cookie(w.desk.model(), &c1.cookie, now).unwrap().device, c1.device);
    assert!(authenticate_cookie(w.desk.model(), &c1.key, now).is_none(), "page key must not work as cookie");
    let info = w.desk.commits(|cx| Ok(whoami(cx, &c1.cookie))).unwrap().expect("whoami succeeds");
    assert_eq!(info.device, c1.device);
    assert_eq!(info.name, c1.name);
    assert_eq!(info.max_age_secs, DEVICE_IDLE_SECS);
    assert_eq!(info.core, w.desk.model().engine.setup().name);

    // Both cookie + page key required for push/config & unpair.
    assert_eq!(authenticate_both(w.desk.model(), &c1.cookie, &c1.key, now).unwrap().device, c1.device);
    assert_eq!(authenticate_both(w.desk.model(), &c1.cookie, &c1.cookie, now), Err(AuthError::WrongKey));
    assert_eq!(authenticate_both(w.desk.model(), &c1.cookie, &c2.key, now), Err(AuthError::WrongKey));
    assert_eq!(authenticate_both(w.desk.model(), &Secret::new("0".repeat(64)), &c1.key, now), Err(AuthError::NotPaired));
    assert_eq!(authenticate_both(w.desk.model(), &Secret::new("not-hex"), &c1.key, now), Err(AuthError::NotPaired));

    // lets_in checks exact key hash (rejecting cookie, other device's key, malformed key).
    assert!(lets_in(w.desk.model(), &c1.device, &c1.key).is_ok());
    assert!(lets_in(w.desk.model(), &c1.device, &c1.cookie).is_err());
    assert!(lets_in(w.desk.model(), &c1.device, &c2.key).is_err());
    assert!(lets_in(w.desk.model(), &c1.device, &Secret::new("short")).is_err());

    // Unpair with absent or unknown cookie succeeds cleanly (Cleared { revoked: None }).
    assert_eq!(w.desk.commits(|cx| unpair(cx, None, None)).unwrap(), UnpairOutcome::Cleared { revoked: None });
    assert_eq!(w.desk.commits(|cx| unpair(cx, Some(&Secret::new("f".repeat(64))), None)).unwrap(), UnpairOutcome::Cleared { revoked: None });

    // Unpair with valid cookie + wrong key -> distinct WrongKey refusal (HTTP 403), device stays paired!
    assert_eq!(w.desk.commits(|cx| unpair(cx, Some(&c1.cookie), Some(&c2.key))).unwrap(), UnpairOutcome::WrongKey);
    assert_eq!(w.desk.commits(|cx| unpair(cx, Some(&c1.cookie), None)).unwrap(), UnpairOutcome::WrongKey);
    assert!(w.desk.model()[Web].devices.get(&c1.device).is_some());

    // Unpair with valid cookie + matching key revokes ONLY c1.
    assert_eq!(w.desk.commits(|cx| unpair(cx, Some(&c1.cookie), Some(&c1.key))).unwrap(), UnpairOutcome::Cleared { revoked: Some(c1.device.clone()) });
    assert!(w.desk.model()[Web].devices.get(&c1.device).is_none());
    assert!(w.desk.model()[Web].devices.get(&c2.device).is_some());
}

#[test]
fn revoke_and_unpair_end_every_link_of_target_device_and_never_another_device() {
    let mut w = WebDesk::new();
    w.enable_web();
    let c1 = w.pair_browser("Phone");
    let c2 = w.pair_browser("Tablet");

    // Two concurrent tabs/links on c1 (watching views), one already-disconnected watched client on c1,
    // and one live watched link on c2.
    let mut link_c1_a = w.connect_browser(&c1.device, &c1.key).expect("c1 tab A");
    let mut link_c1_b = w.connect_browser(&c1.device, &c1.key).expect("c1 tab B");
    let mut link_c1_away = w.connect_browser(&c1.device, &c1.key).expect("c1 away tab");
    let mut link_c2 = w.connect_browser(&c2.device, &c2.key).expect("c2 tab");
    for client in [&mut link_c1_a, &mut link_c1_b, &mut link_c1_away, &mut link_c2] {
        w.desk.watch(client, &[ViewName::Desk, ViewName::Navigation]);
    }
    w.desk.leaves(&link_c1_away);
    for run in [link_c1_a.run, link_c1_b.run, link_c1_away.run, link_c2.run] {
        assert!(w.desk.model().keeps_for(ClientId(run)), "watched browser keeps viewer state before revoke");
        assert!(w.desk.has_client(run), "engine tracks watched client before revoke");
    }

    // Also add push subscriptions for both devices.
    let (_, _, _, p256, auth) = make_ua_keys(1);
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &c1.device, "https://fcm.googleapis.com/fcm/send/c1", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &c2.device, "https://web.push.apple.com/c2", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));

    // Revoking c1 ends BOTH c1 links, immediately disposes retained viewer state & engine watched-client
    // state for every c1 client (live or away), and clears c1's push sub, while c2 stays untouched!
    let _: Done = w.run_cmd_window(WebRevoke { device: c1.device.clone() }).expect("revoke c1");
    assert_eq!(w.desk.caller(&link_c1_a), None);
    assert_eq!(w.desk.caller(&link_c1_b), None);
    for run in [link_c1_a.run, link_c1_b.run, link_c1_away.run] {
        assert!(!w.desk.model().keeps_for(ClientId(run)), "revoked browser viewer state must be disposed immediately");
        assert!(!w.desk.has_client(run), "revoked browser watched client must not linger for an hour");
    }
    // Subsequent transport close events for the ended links must remain clean and idempotent.
    w.desk.leaves(&link_c1_a);
    w.desk.leaves(&link_c1_b);
    assert!(w.desk.caller(&link_c2).is_some(), "other device's link must stay alive");
    assert!(w.desk.model().keeps_for(ClientId(link_c2.run)), "other device's viewer state must stay alive");
    assert!(w.desk.has_client(link_c2.run), "other device's client must stay tracked");
    assert_eq!(w.desk.model()[Web].push_subs.len(), 1);
    assert_eq!(w.desk.model()[Web].push_subs.iter().next().unwrap().1.device, c2.device);

    // Delayed hello after revoke must be rejected.
    assert!(w.connect_browser(&c1.device, &c1.key).is_err());

    // Revoking unknown device fails with NotFound.
    let err = w.run_cmd_window::<Done>(WebRevoke { device: c1.device.clone() }).unwrap_err();
    assert_eq!(err.code(), ErrorCode::NotFound);

    // Unpairing c2 via HTTP ends c2's link, immediately disposes its viewer & client state, and removes its push sub.
    assert_eq!(w.desk.commits(|cx| unpair(cx, Some(&c2.cookie), Some(&c2.key))).unwrap(), UnpairOutcome::Cleared { revoked: Some(c2.device.clone()) });
    assert_eq!(w.desk.caller(&link_c2), None);
    assert!(!w.desk.model().keeps_for(ClientId(link_c2.run)), "unpaired browser viewer state must be disposed immediately");
    assert!(!w.desk.has_client(link_c2.run), "unpaired browser watched client must not linger");
    assert!(w.desk.model()[Web].push_subs.is_empty());
}

#[test]
fn failed_store_commit_rolls_back_pairing_and_revoke_without_leaking_credentials_or_false_ack() {
    let mut w = WebDesk::new();
    w.enable_web();
    let existing = w.pair_browser("Existing");
    let mut link = w.connect_browser(&existing.device, &existing.key).expect("existing connects");
    w.desk.watch(&mut link, &[ViewName::Desk, ViewName::Navigation]);
    assert!(w.desk.model().keeps_for(ClientId(link.run)));
    let pending = w.run_cmd_window::<WebPairReply>(WebPair {}).expect("code opened");

    // Inject disk failure: pair_redeem MUST NOT return credentials, MUST NOT store the device,
    // and MUST NOT consume the pairing code.
    w.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    let pair_err = w.desk.commits(|cx| pair_redeem(cx, pending.code.reveal(), "NewPhone")).unwrap_err();
    assert_eq!(pair_err.code(), ErrorCode::DiskFull);
    assert_eq!(w.desk.model()[Web].devices.len(), 1, "failed pairing rolled back");
    assert!(w.window_settings().web.pairing.is_some(), "pairing code preserved after failed commit");

    // WebRevoke on failing disk MUST NOT acknowledge success and MUST NOT drop device, link, or viewer state!
    let revoke_err = w.run_cmd_window::<Done>(WebRevoke { device: existing.device.clone() }).unwrap_err();
    assert_eq!(revoke_err.code(), ErrorCode::DiskFull);
    assert!(w.desk.model()[Web].devices.get(&existing.device).is_some(), "failed revoke rolled back");
    assert!(w.desk.caller(&link).is_some(), "link stays live when durable revoke failed");
    assert!(w.desk.model().keeps_for(ClientId(link.run)), "viewer state stays live when durable revoke failed");
    assert!(w.desk.has_client(link.run), "watched client stays tracked when durable revoke failed");

    // HTTP unpair on failing disk also refuses and rolls back!
    let unpair_err = w.desk.commits(|cx| unpair(cx, Some(&existing.cookie), Some(&existing.key))).unwrap_err();
    assert_eq!(unpair_err.code(), ErrorCode::DiskFull);
    assert!(w.desk.model()[Web].devices.get(&existing.device).is_some());
    assert!(w.desk.model().keeps_for(ClientId(link.run)));

    // Once disk recovers, retrying the SAME pairing code succeeds (proving it was not consumed),
    // and durable revoke succeeds and persists across restart!
    w.desk.there.0.borrow_mut().trouble = None;
    let retried = w.desk.commits(|cx| pair_redeem(cx, pending.code.reveal(), "NewPhone")).expect("retry same code succeeds");
    let PairOutcome::Paired(new_creds) = retried else { panic!("expected Paired on retry, got {retried:?}") };
    assert_eq!(w.desk.model()[Web].devices.len(), 2);
    assert!(lets_in(w.desk.model(), &new_creds.device, &new_creds.key).is_ok());
    assert_eq!(w.desk.commits(|cx| pair_redeem(cx, pending.code.reveal(), "Replay")).unwrap(), PairOutcome::NoCode);

    let _: Done = w.run_cmd_window(WebRevoke { device: existing.device.clone() }).expect("revoke succeeds");
    assert!(w.desk.model()[Web].devices.get(&existing.device).is_none());
    assert!(!w.desk.model().keeps_for(ClientId(link.run)));
    assert!(!w.desk.has_client(link.run));
    w.restart(Ends::PowerCut);
    assert!(w.desk.model()[Web].devices.get(&existing.device).is_none());
    assert!(w.desk.model()[Web].devices.get(&new_creds.device).is_some());
}

#[test]
fn last_seen_throttle_once_per_minute_and_hourly_expiry_sweep() {
    let mut w = WebDesk::new();
    w.enable_web();
    let creds = w.pair_browser("Phone");
    let t0 = w.desk.model()[Web].devices.get(&creds.device).unwrap().last_seen;

    // Within 1 minute: throttled (no write).
    w.later(Duration::from_millis((LAST_SEEN_MIN_MS - 5000) as u64));
    assert!(!w.desk.commits(|cx| Ok(touch_last_seen(cx, &creds.device))).unwrap());
    assert_eq!(w.desk.model()[Web].devices.get(&creds.device).unwrap().last_seen, t0);

    // At/past 1 minute: writes new last_seen.
    w.later(Duration::from_secs(10));
    assert!(w.desk.commits(|cx| Ok(touch_last_seen(cx, &creds.device))).unwrap());
    let t1 = w.desk.model()[Web].devices.get(&creds.device).unwrap().last_seen;
    assert!(t1 > t0);

    // Immediately after: throttled again.
    assert!(!w.desk.commits(|cx| Ok(touch_last_seen(cx, &creds.device))).unwrap());

    // Explicit expiry check at 60 days + 1s rejects cookie and lets_in_at.
    let expired_wall = Wall::at(t1.ms() + (DEVICE_IDLE_SECS + 1) * 1000);
    assert!(authenticate_cookie(w.desk.model(), &creds.cookie, expired_wall).is_none());
    assert!(lets_in_at(w.desk.model(), &creds.device, &creds.key, expired_wall).is_err());

    // Connect a browser link + add a push sub, then jump wall clock past 60 days and let the hourly sweep run!
    let link = w.connect_browser(&creds.device, &creds.key).expect("connect");
    let (_, _, _, p256, auth) = make_ua_keys(2);
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &creds.device, "https://fcm.googleapis.com/fcm/send/exp", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));

    // Advance wall offset past 60-day idle window and advance monotonic clock by SWEEP_EVERY (1 hour).
    w.desk.there.0.borrow_mut().wall += (DEVICE_IDLE_SECS + 10) * 1000;
    w.later(SWEEP_EVERY);

    assert!(w.desk.model()[Web].devices.is_empty(), "hourly sweep expired idle device");
    assert!(w.desk.model()[Web].push_subs.is_empty(), "hourly sweep pruned expired device push subs");
    assert_eq!(w.desk.caller(&link), None, "hourly sweep closed expired device link");
}

#[test]
fn settings_view_redacts_listen_address_pairing_and_browsers_from_non_local_callers() {
    let mut w = WebDesk::new();
    w.enable_web();
    let listen = ListenAt::Address(SocketAddress::new("100.64.0.1:7433").unwrap());
    let _: Done = w.run_cmd_window(WebSetListen { at: listen.clone() }).unwrap();
    assert_eq!(effective_listen_address(w.desk.model()), "100.64.0.1:7433");

    w.desk.does(|cx| {
        report_listener(cx, true, Some(Line::cleaned("100.64.0.1:7433")), Some(Words::new("failed on /Users/secret/path")));
    });
    let creds = w.pair_browser("Phone");
    let mut browser = w.connect_browser(&creds.device, &creds.key).expect("connect browser");
    w.desk.watch(&mut browser, &[ViewName::Settings]);
    let _pair = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();

    // Local window sees everything (except the pairing code itself, which is never in SettingsView!).
    let local = w.window_settings().web;
    assert!(local.on && local.listening);
    assert_eq!(local.listen, Some(listen));
    assert_eq!(local.address.as_ref().map(Line::as_str), Some("100.64.0.1:7433"));
    assert!(local.pairing.is_some());
    assert_eq!(local.browsers.len(), 1);
    assert_eq!(local.browsers[0].connected, Some(true));
    assert!(local.problem.as_ref().unwrap().as_str().contains("/Users/secret/path"));

    // Paired browser (non-local caller) MUST NOT see listen, address, pairing, or browser device list,
    // and paths in problem are redacted!
    let _ = w.desk.hears(&mut browser);
    let remote = browser.views.views().settings.clone().expect("browser settings").web;
    assert!(remote.on && remote.listening);
    assert_eq!(remote.listen, None);
    assert_eq!(remote.address, None);
    assert_eq!(remote.pairing, None);
    assert!(remote.browsers.is_empty());
    assert!(!remote.problem.as_ref().unwrap().as_str().contains("/Users/secret/"));

    // An agent is not even shown the Settings view (authority table restricts Settings to users).
    let mut agent = w.desk.agent(1, Level::Free);
    w.desk.watch(&mut agent, &[ViewName::Settings]);
    let _ = w.desk.hears(&mut agent);
    assert!(agent.views.views().settings.is_none());

    // Non-local callers are refused all 5 web admin commands by authority table.
    let err = w.run_cmd::<Done>(&mut browser, WebSetAccess { on: false }).unwrap_err();
    assert_eq!(err.code(), ErrorCode::UserOnly);
    let err = w.run_cmd::<WebDevicesReply>(&mut browser, WebDevices {}).unwrap_err();
    assert_eq!(err.code(), ErrorCode::UserOnly);

    // Setting AllInterfaces restores default 0.0.0.0:7433.
    let _: Done = w.run_cmd_window(WebSetListen { at: ListenAt::AllInterfaces(Yes) }).unwrap();
    assert_eq!(effective_listen_address(w.desk.model()), WEB_LISTEN_DEFAULT);
}

#[test]
fn changing_listen_address_clears_stale_listener_before_web_pair() {
    let mut w = WebDesk::new();
    w.enable_web();
    let addr_a = ListenAt::Address(SocketAddress::new("100.64.0.1:7433").unwrap());
    let addr_b = ListenAt::Address(SocketAddress::new("100.64.0.2:8443").unwrap());

    let _: Done = w.run_cmd_window(WebSetListen { at: addr_a }).unwrap();
    w.desk.does(|cx| {
        report_listener(cx, true, Some(Line::cleaned("100.64.0.1:7433")), Some(Words::new("stale note")));
    });
    let pair_a = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    assert_eq!(pair_a.address.as_str(), "100.64.0.1:7433");
    assert!(w.window_settings().web.listening);

    // Changing listen address to B clears stale listener A immediately so WebPair never returns A.
    let _: Done = w.run_cmd_window(WebSetListen { at: addr_b }).unwrap();
    let view_between = w.window_settings().web;
    assert!(!view_between.listening, "stale listening flag cleared while waiting for B");
    assert_eq!(view_between.address, None, "stale listener address cleared while waiting for B");
    assert_eq!(view_between.problem, None, "stale listener problem cleared while waiting for B");

    let pair_b_pending = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    assert_eq!(pair_b_pending.address.as_str(), "100.64.0.2:8443", "WebPair must use new listen address B, not stale A");

    // Once listener B binds and reports, SettingsView and WebPair reflect B as listening.
    w.desk.does(|cx| {
        report_listener(cx, true, Some(Line::cleaned("100.64.0.2:8443")), None);
    });
    assert!(w.window_settings().web.listening);
    let pair_b_live = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    assert_eq!(pair_b_live.address.as_str(), "100.64.0.2:8443");

    // Switching back to AllInterfaces also clears B immediately so WebPair returns WEB_LISTEN_DEFAULT.
    let _: Done = w.run_cmd_window(WebSetListen { at: ListenAt::AllInterfaces(Yes) }).unwrap();
    assert!(!w.window_settings().web.listening);
    let pair_default = w.run_cmd_window::<WebPairReply>(WebPair {}).unwrap();
    assert_eq!(pair_default.address.as_str(), WEB_LISTEN_DEFAULT);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn proptest_pairing_code_normalization_and_round_trip(indices in prop::collection::vec(0usize..31, CODE_LEN)) {
        let mut raw = [0u8; CODE_LEN];
        for (slot, &i) in raw.iter_mut().zip(&indices) {
            slot.clone_from(&CODE_ALPHABET[i]);
        }
        let shown = format_code(&raw);
        prop_assert_eq!(normalize_code(&shown), Some(raw));
        prop_assert_eq!(normalize_code(&shown.to_ascii_lowercase()), Some(raw));
        prop_assert_eq!(normalize_code(&format!("  {} ", shown.replace('-', " - "))), Some(raw));
    }

    #[test]
    fn proptest_device_name_cleaning_always_valid_and_bounded(name in any::<String>()) {
        let cleaned = super::super::devices::clean_device_name(&name);
        prop_assert!(!cleaned.as_str().is_empty());
        prop_assert!(cleaned.as_str().len() <= NAME_BYTES_MAX);
        prop_assert!(Line::new(cleaned.as_str()).is_ok());
    }
}
