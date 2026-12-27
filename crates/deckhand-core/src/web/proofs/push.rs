//! Proofs for Web Push: SSRF endpoint validation, subscriber key validation, RFC 8292 VAPID JWT,
//! RFC 8291 Appendix A + aes128gcm round-trip, atomic VAPID+sub restart survival, partial
//! device-store recovery, revision-matched dispatch & 410 pruning, bounded 64-item queue,
//! and notification preference filtering & target routing.

use aes_gcm::{Aes128Gcm, KeyInit as _, aead::AeadInOut as _};
use deckhand_protocol::{
    command::desk::{Done, NoticeKind, SettingSet},
    error::ErrorCode,
    id::{JobId, MachineId, SessionId},
    settings::{NoticeSound, NotificationSettings, NotifyBy, NotifyWhen, Setting},
    text::Wall,
    view::{JobEnd, ViewName},
};
use hkdf::Hkdf;
use p256::{
    ProjectivePoint, PublicKey, SecretKey,
    ecdsa::{Signature, VerifyingKey, signature::Verifier as _},
    elliptic_curve::sec1::ToSec1Point as _,
};
use proptest::prelude::*;
use sha2::Sha256 as Hasher;

use super::*;
use crate::{
    activity::{self, Notice},
    engine::testing::Ends,
    model::place::Words,
    web::{
        DEVICE_IDLE_SECS, PUSH_ENDPOINT_MAX, PUSH_JWT_TTL_SECS, PUSH_PER_DEVICE_MAX, PUSH_QUEUE_MAX, PUSH_RECORD_SIZE, PUSH_SUBS_MAX, PUSH_VAPID_SUBJECT, SubscribeOutcome, TestPushOutcome, Web,
        b64url_decode, b64url_encode, encrypt_aes128gcm, notify_push, push_config_for, push_delivery_result, push_queue_len, push_subscribe, push_take_dispatch, push_target, push_test,
        push_unsubscribe, touch_last_seen, validate_endpoint_origin, validate_subscriber_keys, vapid_auth_header,
    },
};

/// Independent RFC 8291 + RFC 8188 aes128gcm decryptor used as oracle in tests.
fn decrypt_aes128gcm(ua_priv_bytes: &[u8; 32], ua_pub_bytes: &[u8; 65], auth_secret: &[u8; 16], body: &[u8]) -> Option<Vec<u8>> {
    if body.len() < 86 + 1 + 16 {
        return None;
    }
    let salt = &body[0..16];
    let rs = u32::from_be_bytes(body[16..20].try_into().ok()?);
    if rs != PUSH_RECORD_SIZE || body[20] != 65 || body[21] != 0x04 {
        return None;
    }
    let as_pub_bytes = &body[21..86];
    let ct_and_tag = &body[86..];
    let (ct, tag) = ct_and_tag.split_at(ct_and_tag.len() - 16);

    let ua_priv = SecretKey::from_slice(ua_priv_bytes).ok()?;
    let as_pub = PublicKey::from_sec1_bytes(as_pub_bytes).ok()?;
    let shared_proj = ProjectivePoint::from(*as_pub.as_affine()) * ua_priv.to_nonzero_scalar().as_ref();
    let shared_pub = PublicKey::from_affine(shared_proj.to_affine()).ok()?;
    let shared_sec1 = shared_pub.to_sec1_point(true);
    let shared_x = &shared_sec1.as_bytes()[1..33];

    let mut key_info = [0u8; 144];
    key_info[0..14].copy_from_slice(b"WebPush: info\x00");
    key_info[14..79].copy_from_slice(ua_pub_bytes);
    key_info[79..144].copy_from_slice(as_pub_bytes);
    let hk_ikm = Hkdf::<Hasher>::new(Some(auth_secret), shared_x);
    let mut ikm = [0u8; 32];
    hk_ikm.expand(&key_info, &mut ikm).ok()?;

    let hk_prk = Hkdf::<Hasher>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    let mut nonce = [0u8; 12];
    hk_prk.expand(b"Content-Encoding: aes128gcm\x00", &mut cek).ok()?;
    hk_prk.expand(b"Content-Encoding: nonce\x00", &mut nonce).ok()?;

    let mut buf = ct.to_vec();
    let tag_arr: [u8; 16] = tag.try_into().ok()?;
    let cipher = Aes128Gcm::new_from_slice(&cek).ok()?;
    cipher.decrypt_inout_detached((&nonce).into(), b"", buf.as_mut_slice().into(), (&tag_arr).into()).ok()?;

    while buf.last() == Some(&0x00) {
        buf.pop();
    }
    if buf.pop() != Some(0x02) {
        return None;
    }
    Some(buf)
}

#[test]
fn push_endpoint_ssrf_validation_rejects_hostile_urls() {
    for (url, want) in [
        ("https://fcm.googleapis.com/fcm/send/abc-123", "https://fcm.googleapis.com"),
        ("https://web.push.apple.com/QAbcDef", "https://web.push.apple.com"),
        ("https://updates.push.services.mozilla.com/wpush/v2/tok", "https://updates.push.services.mozilla.com"),
        ("https://Push.Example.Com:443/send", "https://push.example.com"),
        ("https://push.example.com:8443/send?k=1", "https://push.example.com:8443"),
    ] {
        assert_eq!(validate_endpoint_origin(url).as_deref(), Ok(want), "{url}");
    }

    let too_long = format!("https://fcm.googleapis.com/{}", "a".repeat(PUSH_ENDPOINT_MAX));
    let bad = [
        "",
        "http://fcm.googleapis.com/fcm/send/abc",
        "HTTPS://fcm.googleapis.com/fcm/send/abc",
        "file:///etc/passwd",
        "https://",
        "https://localhost/push",
        "https://sub.localhost/push",
        "https://127.0.0.1/push",
        "https://10.0.0.1/push",
        "https://169.254.169.254/latest/meta-data/",
        "https://192.168.1.1/push",
        "https://[::1]/push",
        "https://[fd7a:115c::1]/push",
        "https://2130706433/push",
        "https://0x7f.0.0.1/push",
        "https://metadata/computeMetadata/v1/",
        "https://my-mac.local/push",
        "https://service.internal/push",
        "https://box.home.arpa/push",
        "https://router.lan/push",
        "https://box.localdomain/push",
        "https://host.home/push",
        "https://app.corp/push",
        "https://app.intranet/push",
        "https://user:pass@fcm.googleapis.com/push",
        "https://user@fcm.googleapis.com/push",
        "https://fcm.googleapis.com/push\r\nX-Inject: 1",
        "https://fcm.googleapis.com/push with space",
        "https://fcm.googleapis.com/push\"quote",
        "https://fcm.googleapis.com/push/{a,b}",
        "https://fcm.googleapis.com/push/[1-9]",
        "https://fcm.googleapis.com:0/push",
        "https://fcm.googleapis.com:99999/push",
        "https://.fcm.googleapis.com/push",
        "https://fcm..googleapis.com/push",
        "https://-bad.example.com/push",
        &too_long,
    ];
    for url in bad {
        assert!(validate_endpoint_origin(url).is_err(), "SSRF endpoint must be rejected: {url:?}");
    }
}

#[test]
fn push_subscriber_key_validation_and_base64url() {
    let (_, _, _, good_p256, good_auth) = make_ua_keys(5);
    assert!(validate_subscriber_keys(&good_p256, &good_auth).is_ok());

    // Wrong length, wrong prefix (compressed 0x02), invalid curve point, bad auth length.
    let mut off_curve = [0u8; 65];
    off_curve[0] = 0x04;
    off_curve[64] = 1; // (0, 1) is NOT on P-256 (0^3 - 3*0 + b != 1)
    assert!(validate_subscriber_keys(&b64url_encode(&off_curve), &good_auth).is_err());
    assert!(validate_subscriber_keys(&b64url_encode(&[0x02; 65]), &good_auth).is_err());
    assert!(validate_subscriber_keys("AAAA", &good_auth).is_err());
    assert!(validate_subscriber_keys(&good_p256, &b64url_encode(&[1u8; 15])).is_err());
    assert!(b64url_decode("!!!").is_none());
    assert!(b64url_decode("a").is_none());
}

#[test]
fn push_vapid_jwt_sign_and_verify_es256() {
    let mut w = WebDesk::new();
    w.enable_web();
    let creds = w.pair_browser("Phone");
    let cfg = w.desk.commits(|cx| push_config_for(cx, &creds.device)).unwrap();
    let vapid = w.desk.model()[Web].push_vapid.get(&()).unwrap().clone();
    assert_eq!(cfg.vapid_public_key, vapid.public_key);

    let now = Wall::at(1_800_000_000_000);
    let hdr = vapid_auth_header("https://fcm.googleapis.com/fcm/send/abc123", now, &vapid).expect("vapid auth");
    let hdr_str = hdr.reveal();
    let rest = hdr_str.strip_prefix("vapid t=").expect("vapid prefix");
    let (jwt, k_b64) = rest.split_once(", k=").expect(", k=");
    assert_eq!(k_b64, vapid.public_key);

    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);
    let hdr_json: serde_json::Value = serde_json::from_slice(&b64url_decode(parts[0]).unwrap()).unwrap();
    let pay_json: serde_json::Value = serde_json::from_slice(&b64url_decode(parts[1]).unwrap()).unwrap();
    let sig_raw = b64url_decode(parts[2]).unwrap();
    assert_eq!(hdr_json, serde_json::json!({ "typ": "JWT", "alg": "ES256" }));
    assert_eq!(pay_json["aud"], "https://fcm.googleapis.com");
    assert_eq!(pay_json["exp"], 1_800_000_000 + PUSH_JWT_TTL_SECS);
    assert_eq!(pay_json["sub"], PUSH_VAPID_SUBJECT);
    assert_eq!(sig_raw.len(), 64);

    let pub_raw = b64url_decode(&vapid.public_key).unwrap();
    let verifying = VerifyingKey::from_sec1_bytes(&pub_raw).expect("valid verifying key");
    let sig = Signature::from_slice(&sig_raw).expect("valid raw sig");
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    assert!(verifying.verify(signing_input.as_bytes(), &sig).is_ok());
    assert!(verifying.verify(format!("{signing_input}X").as_bytes(), &sig).is_err());
}

#[test]
fn push_rfc8291_appendix_a_exact_vector_and_aes128gcm_round_trip() {
    let ua_priv: [u8; 32] = b64url_decode("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94").unwrap().try_into().unwrap();
    let ua_pub: [u8; 65] = b64url_decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4").unwrap().try_into().unwrap();
    let as_priv: [u8; 32] = b64url_decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap().try_into().unwrap();
    let auth: [u8; 16] = b64url_decode("BTBZMqHH6r4Tts7J_aSIgg").unwrap().try_into().unwrap();
    let salt: [u8; 16] = b64url_decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap().try_into().unwrap();

    let plaintext = b"When I grow up, I want to be a watermelon";
    let body = encrypt_aes128gcm(&ua_pub, &auth, plaintext, &as_priv, &salt).expect("encrypt vector");
    let want_b64 = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";
    assert_eq!(b64url_encode(&body), want_b64);

    let recovered = decrypt_aes128gcm(&ua_priv, &ua_pub, &auth, &body).expect("decrypt vector");
    assert_eq!(recovered, plaintext);

    // Tampered tag rejected.
    let mut tampered = body.clone();
    *tampered.last_mut().unwrap() ^= 0x01;
    assert!(decrypt_aes128gcm(&ua_priv, &ua_pub, &auth, &tampered).is_none());

    // Wrong auth secret rejected.
    let mut wrong_auth = auth;
    wrong_auth[0] ^= 0xff;
    assert!(decrypt_aes128gcm(&ua_priv, &ua_pub, &wrong_auth, &body).is_none());
}

#[test]
fn push_first_vapid_key_and_first_subscription_survive_restart_together() {
    let mut w = WebDesk::new();
    w.enable_web();
    let creds = w.pair_browser("iPhone");
    assert!(w.desk.model()[Web].push_vapid.get(&()).is_none());

    // First subscribe creates VAPID keypair + subscription in ONE durable commit.
    let (ua_priv, ua_pub, auth, p256_b64, auth_b64) = make_ua_keys(9);
    let ep = "https://web.push.apple.com/first-sub";
    let out = w.desk.commits(|cx| push_subscribe(cx, &creds.device, ep, &p256_b64, &auth_b64)).unwrap();
    assert!(matches!(out, SubscribeOutcome::Subscribed { id: 1, rev: 1, count: 1 }));
    let pub_before = w.desk.model()[Web].push_vapid.get(&()).unwrap().public_key.clone();

    // Cold restart (power cut): BOTH VAPID key and subscription survive together!
    w.restart(Ends::PowerCut);
    assert_eq!(w.desk.model()[Web].push_vapid.get(&()).unwrap().public_key, pub_before);
    assert_eq!(w.desk.model()[Web].push_subs.len(), 1);
    // Drain any post-recovery notice (e.g. plugins paused after recovery) before testing `push_test`.
    let _ = w.desk.commits(|cx| {
        while push_take_dispatch(cx).is_some() {}
        Ok(())
    });

    // Test push after restart dispatches and decrypts with the same subscriber keys.
    assert_eq!(w.desk.commits(|cx| push_test(cx, &creds.device)).unwrap(), TestPushOutcome::Queued(1));
    let dispatch = w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().expect("dispatch ready");
    assert_eq!(dispatch.endpoint, ep);
    let plain = decrypt_aes128gcm(&ua_priv, &ua_pub, &auth, &dispatch.encrypted_body).expect("decrypt");
    let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(json["title"], "Deckhand");
    assert_eq!(json["url"], "/#deck");
}

#[test]
fn push_failed_commit_rolls_back_first_subscription_and_vapid_cleanly() {
    let mut w = WebDesk::new();
    w.enable_web();
    let creds = w.pair_browser("iPhone");
    assert!(w.desk.model()[Web].push_vapid.get(&()).is_none());
    assert!(w.desk.model()[Web].push_subs.is_empty());
    assert!(w.desk.model()[Web].push_seq.get(&()).is_none());

    let (_, _, _, p256_b64, auth_b64) = make_ua_keys(10);
    let ep = "https://web.push.apple.com/rollback-first-sub";

    // Commit failure during first push subscription creation must roll back cleanly:
    // no half-created subscription, VAPID key, or sequence counter!
    w.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    let err = w.desk.commits(|cx| push_subscribe(cx, &creds.device, ep, &p256_b64, &auth_b64)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::DiskFull);
    assert!(w.desk.model()[Web].push_vapid.get(&()).is_none(), "VAPID key rolled back");
    assert!(w.desk.model()[Web].push_subs.is_empty(), "subscription rolled back");
    assert!(w.desk.model()[Web].push_seq.get(&()).is_none(), "push_seq rolled back");

    // Once disk recovers, first subscribe succeeds cleanly and persists across restart.
    w.desk.there.0.borrow_mut().trouble = None;
    let out = w.desk.commits(|cx| push_subscribe(cx, &creds.device, ep, &p256_b64, &auth_b64)).unwrap();
    assert!(matches!(out, SubscribeOutcome::Subscribed { id: 1, rev: 1, count: 1 }));
    let pub_key = w.desk.model()[Web].push_vapid.get(&()).unwrap().public_key.clone();
    w.restart(Ends::PowerCut);
    assert_eq!(w.desk.model()[Web].push_vapid.get(&()).unwrap().public_key, pub_key);
    assert_eq!(w.desk.model()[Web].push_subs.len(), 1);
}

#[test]
fn push_startup_clean_store_prunes_orphaned_subscriptions_and_expired_devices() {
    let mut w = WebDesk::new();
    w.enable_web();
    let live = w.pair_browser("Live Phone");
    let orphan = w.pair_browser("Orphan Phone");
    let expired_dev = w.pair_browser("Expired Phone");
    let (_, _, _, p256, auth) = make_ua_keys(12);
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &live.device, "https://fcm.googleapis.com/fcm/send/live-clean", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &orphan.device, "https://fcm.googleapis.com/fcm/send/orphan-clean", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &expired_dev.device, "https://fcm.googleapis.com/fcm/send/expired-clean", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));
    assert_eq!(w.desk.model()[Web].push_subs.len(), 3);

    // Advance wall clock past 60 days while keeping `live` fresh so `expired_dev` expires on startup,
    // and cleanly remove `orphan` from `web_devices` (no unread rows) so its subscription is orphaned.
    w.desk.there.0.borrow_mut().wall += (DEVICE_IDLE_SECS - 60) * 1000;
    assert!(w.desk.commits(|cx| Ok(touch_last_seen(cx, &live.device))).unwrap());
    w.desk.there.0.borrow_mut().wall += 120 * 1000;
    {
        let mut world = w.desk.there.0.borrow_mut();
        let orphan_key = serde_json::to_string(&orphan.device).unwrap();
        world.store.remove(&("web_devices".into(), orphan_key.clone()));
        world.on_drive.remove(&("web_devices".into(), orphan_key));
    }

    w.restart(Ends::Killed);
    assert!(!w.desk.model()[Web].devices.has_unread(), "device store loaded cleanly");
    assert_eq!(w.desk.model()[Web].devices.len(), 1, "expired device pruned on startup");
    assert!(w.desk.model()[Web].devices.get(&live.device).is_some());
    assert_eq!(w.desk.model()[Web].push_subs.len(), 1, "clean startup prunes orphaned and expired subscriptions");
    assert_eq!(w.desk.model()[Web].push_subs.iter().next().unwrap().1.device, live.device);

    // Pruning persists across a second restart.
    w.restart(Ends::Killed);
    assert_eq!(w.desk.model()[Web].push_subs.len(), 1);
    assert_eq!(w.desk.model()[Web].push_subs.iter().next().unwrap().1.device, live.device);
}

#[test]
fn push_unreadable_vapid_row_does_not_roll_back_eligible_notices_and_fails_closed() {
    let mut w = WebDesk::new();
    w.enable_web();
    let live = w.pair_browser("Phone");
    let (_, _, _, p256, auth) = make_ua_keys(13);
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &live.device, "https://fcm.googleapis.com/fcm/send/unread-vapid", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));

    // Replace the persisted VAPID row with a future/unreadable payload so it lands in `Kept::unread`.
    {
        let mut world = w.desk.there.0.borrow_mut();
        let bad = r#"{"future_vapid_v2":true}"#.to_string();
        world.store.insert(("web_push_vapid".into(), "null".into()), bad.clone());
        world.on_drive.insert(("web_push_vapid".into(), "null".into()), bad);
    }
    w.restart(Ends::PowerCut);
    w.desk.watch(&mut w.window, &[ViewName::Settings, ViewName::Confirmations, ViewName::Notifications]);
    assert!(w.desk.model()[Web].push_vapid.has_unread());
    assert_eq!(w.desk.model()[Web].push_subs.len(), 1);

    // An eligible notice MUST commit cleanly (NOT roll back with CoreOutdated) while push fails closed!
    w.set_window_front(false, false);
    w.desk
        .commits(|cx| {
            activity::post(cx, NoticeKind::Waiting, "Build needs input", Some(SessionId::here(9)));
            Ok(())
        })
        .expect("eligible notice commits cleanly despite unread VAPID row");

    let _ = w.desk.hears(&mut w.window);
    let bell = w.window.views.views().notifications.as_ref().expect("notifications view");
    assert!(bell.rows.iter().any(|row| row.title.as_str() == "Build needs input"), "notice committed to bell");
    assert_eq!(push_queue_len(w.desk.model()), 0, "push fails closed while VAPID row is unread");
    assert!(w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().is_none());
    assert!(w.desk.model()[Web].push_vapid.has_unread(), "unread VAPID row left untouched");

    // Push setup endpoints also fail closed with CoreOutdated rather than trying to overwrite unread VAPID.
    let cfg_err = w.desk.commits(|cx| push_config_for(cx, &live.device)).unwrap_err();
    assert_eq!(cfg_err.code(), ErrorCode::CoreOutdated);
    let sub_err = w.desk.commits(|cx| push_subscribe(cx, &live.device, "https://fcm.googleapis.com/fcm/send/new", &p256, &auth)).unwrap_err();
    assert_eq!(sub_err.code(), ErrorCode::CoreOutdated);
}

#[test]
fn push_partial_device_store_recovery_retains_uncertain_subscriptions_without_sending() {
    let mut w = WebDesk::new();
    w.enable_web();
    let live = w.pair_browser("Live Phone");
    let uncertain = w.pair_browser("Corrupted Phone");
    let (_, _, _, p256, auth) = make_ua_keys(11);
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &live.device, "https://fcm.googleapis.com/fcm/send/live", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &uncertain.device, "https://fcm.googleapis.com/fcm/send/uncertain", &p256, &auth)).unwrap(), SubscribeOutcome::Subscribed { .. }));

    // Corrupt `uncertain`'s stored device row in the backing store so it becomes `unread` on restart.
    {
        let mut world = w.desk.there.0.borrow_mut();
        let key = serde_json::to_string(&uncertain.device).unwrap();
        let bad = r#"{"future_schema":true}"#.to_string();
        world.store.insert(("web_devices".into(), key.clone()), bad.clone());
        world.on_drive.insert(("web_devices".into(), key), bad);
    }
    w.restart(Ends::PowerCut);

    // Uncertain subscription MUST be retained in push_subs (NOT pruned!), while live device still works.
    assert!(w.desk.model()[Web].devices.has_unread());
    assert_eq!(w.desk.model()[Web].push_subs.len(), 2, "partial recovery retains uncertain subscription");
    // Drain any post-recovery notice (e.g. plugins paused after recovery) before firing the waiting notice.
    let _ = w.desk.commits(|cx| {
        while push_take_dispatch(cx).is_some() {}
        Ok(())
    });

    // Firing a notice sends ONLY to `live` and NEVER sends to `uncertain`!
    w.set_window_front(false, false);
    w.desk.does(|cx| {
        activity::post(cx, NoticeKind::Waiting, "Build waiting", Some(SessionId::here(7)));
    });
    assert_eq!(push_queue_len(w.desk.model()), 1);
    let dispatch = w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().expect("dispatch for live");
    assert_eq!(dispatch.device, live.device);
    assert!(w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().is_none());
}

#[test]
fn push_caps_dedupe_transfer_unsubscribe_isolation_and_test_push_target() {
    let mut w = WebDesk::new();
    w.enable_web();
    let d1 = w.pair_browser("Phone 1");
    let d2 = w.pair_browser("Phone 2");
    let (_, _, _, p256_a, auth_a) = make_ua_keys(1);
    let (_, _, _, p256_b, auth_b) = make_ua_keys(2);

    // Subscribe + dedupe bumps rev without creating a second row.
    let ep = "https://fcm.googleapis.com/fcm/send/shared";
    let s1 = w.desk.commits(|cx| push_subscribe(cx, &d1.device, ep, &p256_a, &auth_a)).unwrap();
    let SubscribeOutcome::Subscribed { id: id1, rev: rev1, count: 1 } = s1 else { panic!("{s1:?}") };
    let s2 = w.desk.commits(|cx| push_subscribe(cx, &d1.device, ep, &p256_b, &auth_b)).unwrap();
    let SubscribeOutcome::Subscribed { id: id2, rev: rev2, count: 1 } = s2 else { panic!("{s2:?}") };
    assert_eq!(id1, id2);
    assert!(rev2 > rev1);

    // Device 2 subscribes its own endpoint; device 1 cannot unsubscribe device 2's endpoint.
    let ep2 = "https://web.push.apple.com/d2";
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &d2.device, ep2, &p256_a, &auth_a)).unwrap(), SubscribeOutcome::Subscribed { count: 1, .. }));
    let unsub_other = w.desk.commits(|cx| push_unsubscribe(cx, &d1.device, Some(ep2))).unwrap();
    assert_eq!((unsub_other.removed, unsub_other.remaining), (0, 1));

    // Test push targets ONLY the requesting device!
    assert_eq!(w.desk.commits(|cx| push_test(cx, &d1.device)).unwrap(), TestPushOutcome::Queued(1));
    let disp = w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().expect("d1 test push");
    assert_eq!(disp.device, d1.device);
    assert!(w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().is_none());

    // Empty unsubscribe removes ONLY d1's subscriptions, leaving d2 intact!
    let unsub_all_d1 = w.desk.commits(|cx| push_unsubscribe(cx, &d1.device, None)).unwrap();
    assert_eq!((unsub_all_d1.removed, unsub_all_d1.remaining), (1, 0));
    assert_eq!(w.desk.model()[Web].push_subs.len(), 1);
    assert_eq!(w.desk.commits(|cx| push_test(cx, &d1.device)).unwrap(), TestPushOutcome::NoSubscription);

    // Per-device cap (4) and global cap (16); revoked device cannot subscribe and leaves zero subs.
    let _: Done = w.run_cmd_window(WebRevoke { device: d2.device.clone() }).unwrap();
    assert_eq!(w.desk.commits(|cx| push_subscribe(cx, &d2.device, "https://fcm.googleapis.com/fcm/send/revoked-d2", &p256_a, &auth_a)).unwrap(), SubscribeOutcome::NotPaired);
    assert!(w.desk.model()[Web].push_subs.iter().all(|(_, s)| s.device != d2.device));
    for i in 0..PUSH_PER_DEVICE_MAX {
        let ep = format!("https://fcm.googleapis.com/fcm/send/d1-{i}");
        assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &d1.device, &ep, &p256_a, &auth_a)).unwrap(), SubscribeOutcome::Subscribed { .. }));
    }
    assert_eq!(w.desk.commits(|cx| push_subscribe(cx, &d1.device, "https://fcm.googleapis.com/fcm/send/d1-over", &p256_a, &auth_a)).unwrap(), SubscribeOutcome::TooManyForDevice);

    // Fill remaining 12 slots across 3 more browsers to reach global cap 16.
    for b in 0..3 {
        let dev = w.pair_browser(&format!("Cap {b}"));
        for i in 0..PUSH_PER_DEVICE_MAX {
            let ep = format!("https://fcm.googleapis.com/fcm/send/cap-{b}-{i}");
            assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &dev.device, &ep, &p256_a, &auth_a)).unwrap(), SubscribeOutcome::Subscribed { .. }));
        }
    }
    assert_eq!(w.desk.model()[Web].push_subs.len(), PUSH_SUBS_MAX);
    let dev5 = w.pair_browser("Cap 5");
    assert_eq!(w.desk.commits(|cx| push_subscribe(cx, &dev5.device, "https://fcm.googleapis.com/fcm/send/over-global", &p256_a, &auth_a)).unwrap(), SubscribeOutcome::TooManyTotal);

    // Transferring an existing endpoint to a device already at its 4-sub cap is refused.
    assert_eq!(w.desk.commits(|cx| push_subscribe(cx, &d1.device, "https://fcm.googleapis.com/fcm/send/cap-0-0", &p256_a, &auth_a)).unwrap(), SubscribeOutcome::TooManyForDevice);
}

#[test]
fn push_revision_matched_dispatch_and_stale_410_does_not_prune_renewed_or_transferred_sub() {
    let mut w = WebDesk::new();
    w.enable_web();
    let d1 = w.pair_browser("Phone 1");
    let d2 = w.pair_browser("Phone 2");
    let (_, _, _, p256_a, auth_a) = make_ua_keys(21);
    let (_, _, _, p256_b, auth_b) = make_ua_keys(22);
    let ep = "https://fcm.googleapis.com/fcm/send/race";

    // Subscribe on d1 (rev1) and enqueue a push.
    let SubscribeOutcome::Subscribed { id, rev: rev1, .. } = w.desk.commits(|cx| push_subscribe(cx, &d1.device, ep, &p256_a, &auth_a)).unwrap() else {
        panic!();
    };
    assert_eq!(w.desk.commits(|cx| push_test(cx, &d1.device)).unwrap(), TestPushOutcome::Queued(1));

    // Before dispatch, subscription is renewed with new keys (rev2).
    let SubscribeOutcome::Subscribed { id: id2, rev: rev2, .. } = w.desk.commits(|cx| push_subscribe(cx, &d1.device, ep, &p256_b, &auth_b)).unwrap() else {
        panic!();
    };
    assert_eq!(id, id2);
    assert!(rev2 > rev1);

    // Stale queued job carrying rev1 MUST be skipped at dispatch time!
    assert!(w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().is_none());

    // Now enqueue & dispatch at rev2, then transfer endpoint to d2 (rev3) while rev2 is in flight.
    assert_eq!(w.desk.commits(|cx| push_test(cx, &d1.device)).unwrap(), TestPushOutcome::Queued(1));
    let in_flight = w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().expect("dispatched rev2");
    assert_eq!((in_flight.sub_id, in_flight.rev), (id, rev2));

    let SubscribeOutcome::Subscribed { id: id3, rev: rev3, .. } = w.desk.commits(|cx| push_subscribe(cx, &d2.device, ep, &p256_a, &auth_a)).unwrap() else {
        panic!();
    };
    assert_eq!(id, id3);
    assert!(rev3 > rev2);

    // Old 410 Gone for rev2 MUST NOT prune d2's transferred rev3 subscription!
    assert!(!w.desk.commits(|cx| Ok(push_delivery_result(cx, in_flight.sub_id, in_flight.rev, 410))).unwrap());
    assert_eq!(w.desk.model()[Web].push_subs.get(&id).unwrap().device, d2.device);
    assert_eq!(w.desk.model()[Web].push_subs.get(&id).unwrap().rev, rev3);

    // 201 for rev3 does not prune; 410 for matching rev3 DOES prune!
    assert!(!w.desk.commits(|cx| Ok(push_delivery_result(cx, id, rev3, 201))).unwrap());
    assert!(w.desk.model()[Web].push_subs.get(&id).is_some());
    assert!(w.desk.commits(|cx| Ok(push_delivery_result(cx, id, rev3, 410))).unwrap());
    assert!(w.desk.model()[Web].push_subs.is_empty());
}

#[test]
fn push_queue_64_bound_drops_oldest() {
    let mut w = WebDesk::new();
    w.enable_web();
    let d1 = w.pair_browser("Phone");
    let (ua_priv, ua_pub, auth, p256_b64, auth_b64) = make_ua_keys(30);
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &d1.device, "https://fcm.googleapis.com/fcm/send/q", &p256_b64, &auth_b64)).unwrap(), SubscribeOutcome::Subscribed { .. }));
    w.set_window_front(false, false);

    // Push 70 distinct notices -> queue caps at 64, dropping oldest 6 (indices 0..6).
    for i in 0..(PUSH_QUEUE_MAX + 6) {
        let notice = Notice { session: Some(SessionId::here((i + 1) as u64)), ..Notice::new(NoticeKind::Waiting, &format!("Task {i}")) };
        w.desk.does(|cx| {
            let n = notify_push(cx, &notice, false);
            assert_eq!(n, 1);
        });
    }
    assert_eq!(push_queue_len(w.desk.model()), PUSH_QUEUE_MAX);

    let first = w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().expect("first kept");
    let plain = decrypt_aes128gcm(&ua_priv, &ua_pub, &auth, &first.encrypted_body).expect("decrypt");
    let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(json["title"], "Task 6", "oldest 6 were dropped");
    assert_eq!(json["url"], "/#s/ses_7");
}

#[test]
fn push_notification_preference_filtering_and_target_routing() {
    let mut w = WebDesk::new();
    w.enable_web();
    let d1 = w.pair_browser("Phone");
    let (ua_priv, ua_pub, auth, p256_b64, auth_b64) = make_ua_keys(40);
    assert!(matches!(w.desk.commits(|cx| push_subscribe(cx, &d1.device, "https://fcm.googleapis.com/fcm/send/pref", &p256_b64, &auth_b64)).unwrap(), SubscribeOutcome::Subscribed { .. }));

    // Target routing priority: session > job > Deck, matching v2 `web/src/page/app/routes.ts`
    // (`/#s/ses_<n>` for local and `/#s/ses_<n>@<machine16>` for remote sessions).
    assert_eq!(push_target(&Notice { session: Some(SessionId::here(42)), ..Notice::new(NoticeKind::Waiting, "A") }), ("deckhand-s-ses_42".into(), "/#s/ses_42".into()));
    assert_eq!(
        push_target(&Notice { session: Some(SessionId::here(7)), job: Some(JobId::named("nightly").unwrap()), ..Notice::new(NoticeKind::Job, "B") }),
        ("deckhand-s-ses_7".into(), "/#s/ses_7".into())
    );
    let remote = SessionId::on(MachineId([0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]), 7);
    assert_eq!(push_target(&Notice { session: Some(remote), ..Notice::new(NoticeKind::Waiting, "Remote") }), ("deckhand-s-ses_7@0123456789abcdef".into(), "/#s/ses_7@0123456789abcdef".into()));
    assert_eq!(push_target(&Notice { job: Some(JobId::named("nightly").unwrap()), ended: Some(JobEnd::Failed), ..Notice::new(NoticeKind::Job, "C") }), ("deckhand-jobs".into(), "/#".into()));
    assert_eq!(push_target(&Notice::new(NoticeKind::Job, "D")), ("deckhand-jobs".into(), "/#".into()));
    assert_eq!(push_target(&Notice::new(NoticeKind::Waiting, "E")), ("deckhand-deck".into(), "/#deck".into()));

    // 1. Default: Waiting is Background, Finished is Never.
    // While native window is active (front=true), Background is suppressed!
    w.set_window_front(true, false);
    w.desk.does(|cx| {
        assert_eq!(notify_push(cx, &Notice::new(NoticeKind::Waiting, "Active suppress"), false), 0);
        assert_eq!(notify_push(cx, &Notice::new(NoticeKind::Finished, "Never suppress"), false), 0);
    });

    // 2. When window goes to background (front=false):
    //    - Waiting sends
    //    - Repeat (again=true) is suppressed
    //    - Successful job notice (JobEnd::Finished) is suppressed
    //    - Failed / NeedsUser job notice sends with summary and /# target
    w.set_window_front(false, false);
    w.desk.does(|cx| {
        assert_eq!(notify_push(cx, &Notice::new(NoticeKind::Waiting, "Repeated"), true), 0);
        assert_eq!(notify_push(cx, &Notice { ended: Some(JobEnd::Finished), ..Notice::new(NoticeKind::Job, "Nightly OK") }, false), 0);
        assert_eq!(
            notify_push(
                cx,
                &Notice { job: Some(JobId::named("nightly").unwrap()), ended: Some(JobEnd::Failed), summary: Some(Words::new("exit 1")), ..Notice::new(NoticeKind::Job, "Nightly") },
                false
            ),
            1
        );
    });
    let job_disp = w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().expect("failed job push");
    let plain = decrypt_aes128gcm(&ua_priv, &ua_pub, &auth, &job_disp.encrypted_body).expect("decrypt");
    let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(json["tag"], "deckhand-jobs");
    assert_eq!(json["url"], "/#");
    assert!(json["body"].as_str().unwrap().contains("exit 1"));

    // 3. Follows notification preferences, NOT bell contents:
    //    Set Waiting to bell=false, system=Always -> STILL sends even while window is active AND not in bell!
    let _: Done = w
        .run_cmd_window(SettingSet {
            setting: Setting::Notifications(NotificationSettings {
                waiting: Some(NotifyBy { bell: false, system: NotifyWhen::Always, sound: NoticeSound::None }),
                finished: None,
                errors: None,
                jobs: None,
                dock_badge: None,
            }),
        })
        .unwrap();
    w.set_window_front(true, false);
    w.desk.does(|cx| {
        assert_eq!(notify_push(cx, &Notice { session: Some(SessionId::here(12)), ..Notice::new(NoticeKind::Waiting, "Always even when bell=false") }, false), 1);
    });
    let disp = w.desk.commits(|cx| Ok(push_take_dispatch(cx))).unwrap().expect("always push");
    let plain = decrypt_aes128gcm(&ua_priv, &ua_pub, &auth, &disp.encrypted_body).expect("decrypt");
    let json: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(json["url"], "/#s/ses_12");

    // 4. Setting Waiting to Never suppresses push even when window is in background.
    let _: Done = w
        .run_cmd_window(SettingSet {
            setting: Setting::Notifications(NotificationSettings {
                waiting: Some(NotifyBy { bell: true, system: NotifyWhen::Never, sound: NoticeSound::None }),
                finished: None,
                errors: None,
                jobs: None,
                dock_badge: None,
            }),
        })
        .unwrap();
    w.set_window_front(false, false);
    w.desk.does(|cx| {
        activity::post(cx, NoticeKind::Waiting, "Suppressed by Never", Some(SessionId::here(12)));
    });
    assert_eq!(push_queue_len(w.desk.model()), 0);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn proptest_push_endpoint_validation_invariants(
        a in 0u8..=255,
        b in 0u8..=255,
        c in 0u8..=255,
        d in 0u8..=255,
        suffix in prop::sample::select(&[".localhost", ".local", ".internal", ".localdomain", ".arpa", ".lan", ".home", ".corp", ".intranet"]),
        label in "[a-z][a-z0-9]{0,12}",
    ) {
        // Any IPv4 dotted-quad literal is rejected.
        let ipv4 = format!("https://{a}.{b}.{c}.{d}/push");
        prop_assert!(validate_endpoint_origin(&ipv4).is_err());

        // Any private/local suffix is rejected.
        let local = format!("https://{label}{suffix}/push");
        prop_assert!(validate_endpoint_origin(&local).is_err());

        // Any credentialed URL is rejected even with a public host.
        let cred = format!("https://{label}:pw@push.example.com/send");
        prop_assert!(validate_endpoint_origin(&cred).is_err());

        // A valid public HTTPS domain normalizes to lowercase origin.
        let public = format!("https://{}.Example.COM/send/{label}", label.to_ascii_uppercase());
        let expected = format!("https://{label}.example.com");
        let got = validate_endpoint_origin(&public);
        prop_assert_eq!(got.as_deref(), Ok(expected.as_str()));
    }
}
