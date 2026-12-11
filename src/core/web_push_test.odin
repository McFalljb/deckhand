package core

import "base:runtime"
import "core:crypto"
import "core:crypto/aes"
import "core:crypto/ecdh"
import "core:crypto/ecdsa"
import "core:crypto/hkdf"
import "core:encoding/endian"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"
import "core:thread"
import "core:time"

// Test-only independent RFC 8291 + RFC 8188 aes128gcm decryptor.
@(private = "file")
test_decrypt_aes128gcm :: proc(
	ua_priv_bytes: [32]u8,
	ua_pub_bytes: [65]u8,
	auth_secret: [16]u8,
	body: []u8,
	allocator := context.temp_allocator,
) -> (plaintext: []u8, ok: bool) {
	ua_priv_bytes := ua_priv_bytes
	ua_pub_bytes := ua_pub_bytes
	auth_secret := auth_secret
	if len(body) < 86 + 1 + 16 do return nil, false
	salt := body[0:16]
	rs := endian.unchecked_get_u32be(body[16:20])
	if rs != WEB_PUSH_RECORD_SIZE do return nil, false
	idlen := body[20]
	if idlen != 65 do return nil, false
	as_pub_bytes := body[21:86]
	if as_pub_bytes[0] != 0x04 do return nil, false
	ct_and_tag := body[86:]
	ct := ct_and_tag[:len(ct_and_tag) - 16]
	tag := ct_and_tag[len(ct_and_tag) - 16:]

	ua_priv: ecdh.Private_Key
	defer ecdh.private_key_clear(&ua_priv)
	if !ecdh.private_key_set_bytes(&ua_priv, .SECP256R1, ua_priv_bytes[:]) do return nil, false
	as_pub: ecdh.Public_Key
	defer ecdh.public_key_clear(&as_pub)
	if !ecdh.public_key_set_bytes(&as_pub, .SECP256R1, as_pub_bytes) do return nil, false

	ecdh_secret: [32]u8
	if !ecdh.ecdh(&ua_priv, &as_pub, ecdh_secret[:]) do return nil, false

	key_info: [144]u8
	copy(key_info[0:14], "WebPush: info\x00")
	copy(key_info[14:79], ua_pub_bytes[:])
	copy(key_info[79:144], as_pub_bytes)

	ikm: [32]u8
	hkdf.extract_and_expand(.SHA256, auth_secret[:], ecdh_secret[:], key_info[:], ikm[:])

	prk: [32]u8
	hkdf.extract(.SHA256, salt, ikm[:], prk[:])

	cek: [16]u8
	hkdf.expand(.SHA256, prk[:], transmute([]u8)string("Content-Encoding: aes128gcm\x00"), cek[:])

	nonce: [12]u8
	hkdf.expand(.SHA256, prk[:], transmute([]u8)string("Content-Encoding: nonce\x00"), nonce[:])

	padded := make([]u8, len(ct), context.temp_allocator)
	gcm: aes.Context_GCM
	aes.init_gcm(&gcm, cek[:])
	defer aes.reset_gcm(&gcm)
	if !aes.open_gcm(&gcm, padded, nonce[:], nil, ct, tag) do return nil, false

	// Strip trailing zero padding and verify 0x02 final-record delimiter (RFC 8188 §2).
	end := len(padded) - 1
	for end >= 0 && padded[end] == 0x00 do end -= 1
	if end < 0 || padded[end] != 0x02 do return nil, false
	out := make([]u8, end, allocator)
	copy(out, padded[:end])
	return out, true
}

@(private = "file")
test_make_ua_keys :: proc() -> (priv: [32]u8, pub: [65]u8, auth: [16]u8, pub_b64, auth_b64: string) {
	pk: ecdh.Private_Key
	defer ecdh.private_key_clear(&pk)
	_ = ecdh.private_key_generate(&pk, .SECP256R1)
	ecdh.private_key_bytes(&pk, priv[:])
	ecdh.private_key_public_bytes(&pk, pub[:])
	crypto.rand_bytes(auth[:])
	pub_b64 = web_push_b64url_encode(pub[:], context.temp_allocator)
	auth_b64 = web_push_b64url_encode(auth[:], context.temp_allocator)
	return
}

// Verify VAPID keypair generation and ES256 JWT (RFC 8292) verifies with ecdsa.verify_raw.
@(test)
web_push_vapid_jwt_sign_and_verify :: proc(t: ^testing.T) {
	priv, pub, gok := web_push_vapid_generate()
	testing.expect(t, gok && pub[0] == 0x04, "generated uncompressed P-256 VAPID keypair")

	now: i64 = 1_800_000_000
	hdr, aok := web_push_vapid_auth("https://fcm.googleapis.com/fcm/send/abc123", now, priv, pub, context.temp_allocator)
	testing.expect(t, aok, "vapid auth built")
	testing.expect(t, strings.has_prefix(hdr, "vapid t="), hdr)

	rest := hdr[len("vapid t="):]
	sep := strings.index(rest, ", k=")
	testing.expect(t, sep > 0, "contains , k=")
	if sep <= 0 do return
	jwt := rest[:sep]
	k_b64 := rest[sep + len(", k="):]
	testing.expect_value(t, k_b64, web_push_b64url_encode(pub[:], context.temp_allocator))

	parts := strings.split(jwt, ".", context.temp_allocator)
	testing.expect_value(t, len(parts), 3)
	if len(parts) != 3 do return

	hdr_raw, hok := web_push_b64url_decode(parts[0], context.temp_allocator)
	pay_raw, pok := web_push_b64url_decode(parts[1], context.temp_allocator)
	sig_raw, sok := web_push_b64url_decode(parts[2], context.temp_allocator)
	testing.expect(t, hok && pok && sok && len(sig_raw) == 64, "base64url parts decoded, raw 64-byte sig")

	hv, herr := json.parse(hdr_raw, .JSON, true, context.temp_allocator)
	testing.expect(t, herr == nil, "header JSON")
	ho := hv.(json.Object)
	testing.expect_value(t, ho["typ"].(json.String), "JWT")
	testing.expect_value(t, ho["alg"].(json.String), "ES256")

	pv, perr := json.parse(pay_raw, .JSON, true, context.temp_allocator)
	testing.expect(t, perr == nil, "payload JSON")
	po := pv.(json.Object)
	testing.expect_value(t, po["aud"].(json.String), "https://fcm.googleapis.com")
	testing.expect_value(t, po["exp"].(json.Integer), now + WEB_PUSH_JWT_TTL_S)
	testing.expect_value(t, po["sub"].(json.String), WEB_PUSH_VAPID_SUBJECT)

	pub_key: ecdsa.Public_Key
	defer ecdsa.public_key_clear(&pub_key)
	testing.expect(t, ecdsa.public_key_set_bytes(&pub_key, .SECP256R1, pub[:]), "load public key")
	signing_input := fmt.tprintf("%s.%s", parts[0], parts[1])
	testing.expect(t, ecdsa.verify_raw(&pub_key, .SHA256, transmute([]u8)signing_input, sig_raw), "ES256 raw signature verifies")

	// Tampering payload invalidates signature.
	tampered := fmt.tprintf("%s.%sX", parts[0], parts[1])
	testing.expect(t, !ecdsa.verify_raw(&pub_key, .SHA256, transmute([]u8)tampered, sig_raw), "tampered payload fails verify")
}

// Verify RFC 8291 + RFC 8188 aes128gcm encrypt/decrypt round-trip and tamper resistance.
@(test)
web_push_aes128gcm_round_trip :: proc(t: ^testing.T) {
	ua_priv, ua_pub, auth, _, _ := test_make_ua_keys()
	msg := `{"title":"Deckhand · api","body":"Waiting for you: Approve deploy? 🚀","tag":"deckhand-s-42","url":"/#s/42"}`

	body, ok := web_push_encrypt_aes128gcm(ua_pub, auth, transmute([]u8)msg, context.temp_allocator)
	testing.expect(t, ok, "encrypt succeeded")
	testing.expect_value(t, len(body), 86 + len(msg) + 1 + 16)
	testing.expect_value(t, endian.unchecked_get_u32be(body[16:20]), u32(4096))
	testing.expect_value(t, body[20], u8(65))
	testing.expect_value(t, body[21], u8(0x04))
	// Plaintext must not leak into ciphertext.
	testing.expect(t, !strings.contains(string(body), "Approve deploy"), "plaintext is encrypted")

	plain, dok := test_decrypt_aes128gcm(ua_priv, ua_pub, auth, body, context.temp_allocator)
	testing.expect(t, dok, "decrypt succeeded")
	testing.expect_value(t, string(plain), msg)

	// Two encryptions of the same message produce distinct ciphertexts (ephemeral key + random salt).
	body2, ok2 := web_push_encrypt_aes128gcm(ua_pub, auth, transmute([]u8)msg, context.temp_allocator)
	testing.expect(t, ok2 && string(body) != string(body2), "fresh ephemeral key & salt")

	// Flipping a bit in tag or ciphertext fails authentication.
	tampered := make([]u8, len(body), context.temp_allocator)
	copy(tampered, body)
	tampered[len(tampered) - 1] ~= 0x01
	_, tok := test_decrypt_aes128gcm(ua_priv, ua_pub, auth, tampered, context.temp_allocator)
	testing.expect(t, !tok, "tampered GCM tag rejected")

	// Wrong auth secret fails authentication.
	bad_auth := auth
	bad_auth[0] ~= 0xff
	_, aok := test_decrypt_aes128gcm(ua_priv, ua_pub, bad_auth, body, context.temp_allocator)
	testing.expect(t, !aok, "wrong auth secret rejected")
}

// Verify RFC 8291 Appendix A deterministic test vector.
@(test)
web_push_rfc8291_appendix_a_vector :: proc(t: ^testing.T) {
	ua_priv_b, ok1 := web_push_b64url_decode("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94", context.temp_allocator)
	ua_pub_b, ok2 := web_push_b64url_decode("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4", context.temp_allocator)
	as_priv_b, ok3 := web_push_b64url_decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw", context.temp_allocator)
	auth_b, ok4 := web_push_b64url_decode("BTBZMqHH6r4Tts7J_aSIgg", context.temp_allocator)
	salt_b, ok5 := web_push_b64url_decode("DGv6ra1nlYgDCS1FRnbzlw", context.temp_allocator)
	testing.expect(t, ok1 && ok2 && ok3 && ok4 && ok5, "decoded RFC 8291 Appendix A inputs")

	ua_priv: [32]u8
	ua_pub: [65]u8
	auth: [16]u8
	copy(ua_priv[:], ua_priv_b)
	copy(ua_pub[:], ua_pub_b)
	copy(auth[:], auth_b)

	plaintext := "When I grow up, I want to be a watermelon"
	body, eok := web_push_encrypt_aes128gcm(ua_pub, auth, transmute([]u8)plaintext, context.temp_allocator, as_priv_override = as_priv_b, salt_override = salt_b)
	testing.expect(t, eok, "encrypted RFC 8291 vector")

	// RFC 8291 Appendix A expected aes128gcm output (144 bytes).
	want_b64 := "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
	want, wok := web_push_b64url_decode(want_b64, context.temp_allocator)
	testing.expect(t, wok, "decoded expected RFC 8291 vector")
	testing.expect_value(t, len(body), len(want))
	testing.expect_value(t, web_push_b64url_encode(body, context.temp_allocator), want_b64)

	// Independent decryptor also recovers exact plaintext.
	plain, dok := test_decrypt_aes128gcm(ua_priv, ua_pub, auth, body, context.temp_allocator)
	testing.expect(t, dok && string(plain) == plaintext, "RFC 8291 vector decrypts to original text")
}

// Verify strict endpoint SSRF validation.
@(test)
web_push_endpoint_ssrf_validation :: proc(t: ^testing.T) {
	good := []struct{url, origin: string}{
		{"https://fcm.googleapis.com/fcm/send/abc-123", "https://fcm.googleapis.com"},
		{"https://web.push.apple.com/QAbcDef", "https://web.push.apple.com"},
		{"https://updates.push.services.mozilla.com/wpush/v2/tok", "https://updates.push.services.mozilla.com"},
		{"https://Push.Example.Com:443/send", "https://push.example.com"},
		{"https://push.example.com:8443/send?k=1", "https://push.example.com:8443"},
	}
	for g in good {
		orig, ok := web_push_endpoint_origin(g.url, context.temp_allocator)
		testing.expectf(t, ok && orig == g.origin, "%s -> got (%v, %q), want %q", g.url, ok, orig, g.origin)
	}

	too_long := strings.concatenate({"https://fcm.googleapis.com/", strings.repeat("a", WEB_PUSH_ENDPOINT_MAX, context.temp_allocator)}, context.temp_allocator)
	bad := []string{
		"",
		"http://fcm.googleapis.com/fcm/send/abc", // not https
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
		"https://user:pass@fcm.googleapis.com/push",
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
		too_long,
	}
	for b in bad {
		_, ok := web_push_endpoint_origin(b, context.temp_allocator)
		testing.expectf(t, !ok, "SSRF endpoint must be rejected: %q", b)
	}

	// Verify hardened curl argv flags (including --globoff, https-only, no redirects, stdin config).
	argv := web_push_curl_argv("/tmp/body.bin", context.temp_allocator)
	has_flag :: proc(args: []string, flag: string) -> bool {
		for a in args do if a == flag do return true
		return false
	}
	testing.expect(t, has_flag(argv, "--globoff"), "curl uses --globoff")
	testing.expect(t, has_flag(argv, "--config") && has_flag(argv, "-"), "curl reads config from stdin")
	testing.expect(t, has_flag(argv, "--max-redirs") && has_flag(argv, "0"), "curl forbids redirects")
	testing.expect(t, has_flag(argv, "=https"), "curl restricts proto to https")
}

when TEST_HOOKS {
@(private = "file")
test_push_req :: proc(method, target, cookie, key, host, origin: string) -> Http_Request {
	return Http_Request{
		method = method,
		target = target,
		http11 = true,
		host   = host,
		origin = origin,
		cookie = cookie != "" ? fmt.tprintf("%s=%s", WEB_COOKIE, cookie) : "",
		key    = key,
	}
}

@(private = "file")
test_pair_browser :: proc(name: string, now: i64) -> (id, tok, key: string) {
	code, _ := web_code_open(now)
	_, tok, key = web_pair_try(code, name, now)
	id, _, _ = web_token_device(tok, now)
	return
}

// Verify VAPID & subscription persistence (0600 perms) and credential-guard protection.
@(test)
web_push_persistence_and_credential_guard :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home := home_root
	tmp_dir := fmt.tprintf("%s/dk-push-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(tmp_dir)
	home_root = tmp_dir
	web_reset_for_test()
	web_push_reload_for_test()
	defer {
		web_push_reset_for_test()
		web_reset_for_test()
		home_root = saved_home
		remove_tree(tmp_dir)
	}

	now: i64 = 1_800_000_000
	dev_id, _, _ := test_pair_browser("iPhone", now)
	pub1, sub1, cnt1, ok1 := web_push_config_for(dev_id)
	testing.expect(t, ok1 && !sub1 && cnt1 == 0 && len(pub1) > 80, "generated VAPID key")

	vpath := web_push_vapid_path()
	vst: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(vpath, context.temp_allocator), &vst) == .OK, "vapid file exists")
	perm_mask := posix.mode_t{.IRUSR, .IWUSR, .IXUSR, .IRGRP, .IWGRP, .IXGRP, .IROTH, .IWOTH, .IXOTH}
	testing.expect_value(t, vst.st_mode & perm_mask, posix.mode_t{.IRUSR, .IWUSR})
	testing.expect(t, settings_credential(vpath), "vapid file protected by credential guard")

	_, _, _, p256_b64, auth_b64 := test_make_ua_keys()
	sub_body := fmt.tprintf(`{{"endpoint":"https://web.push.apple.com/test-persist","keys":{{"p256dh":"%s","auth":"%s"}}}}`, p256_b64, auth_b64)
	st, err, cnt := web_push_subscribe(dev_id, sub_body, now)
	testing.expect(t, st == 200 && err == "" && cnt == 1, "subscribed")

	spath := web_push_subs_path()
	sst: posix.stat_t
	testing.expect(t, posix.lstat(strings.clone_to_cstring(spath, context.temp_allocator), &sst) == .OK, "subs file exists")
	testing.expect_value(t, sst.st_mode & perm_mask, posix.mode_t{.IRUSR, .IWUSR})
	testing.expect(t, settings_credential(spath), "subs file protected by credential guard")

	// Reload from disk: same VAPID key and subscription survive restart.
	web_push_reload_for_test()
	pub2, sub2, cnt2, ok2 := web_push_config_for(dev_id)
	testing.expect(t, ok2 && pub2 == pub1 && sub2 && cnt2 == 1, "reloaded VAPID key and subscription from disk")
}

// Verify HTTP /api/push/* auth, CSRF, subscribe dedupe/cap, unsubscribe isolation, and revocation.
@(test)
web_push_http_routes_and_revocation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home := home_root
	home_root = ""
	web_reset_for_test()
	web_push_reset_for_test()
	defer {
		web_push_reset_for_test()
		web_reset_for_test()
		home_root = saved_home
	}

	now: i64 = 1_800_000_000
	host := "mac.tailnet.ts.net"
	origin := "https://mac.tailnet.ts.net"
	id1, tok1, key1 := test_pair_browser("Phone 1", now)
	id2, tok2, key2 := test_pair_browser("Phone 2", now)

	// Unpaired -> 401
	st, _, handled := web_push_http_handle(test_push_req("GET", "/api/push/config", "", "", host, ""), "", now)
	testing.expect(t, handled && st == 401, "unpaired config returns 401")

	// Wrong key -> 403
	st, _, _ = web_push_http_handle(test_push_req("GET", "/api/push/config", tok1, key2, host, ""), "", now)
	testing.expect_value(t, st, 403)

	// Wrong origin on POST -> 403
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok1, key1, host, "https://evil.example"), "{}", now)
	testing.expect_value(t, st, 403)

	// Wrong method -> 405
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/config", tok1, key1, host, origin), "", now)
	testing.expect_value(t, st, 405)

	// GET /api/push/config -> 200
	reply: string
	st, reply, _ = web_push_http_handle(test_push_req("GET", "/api/push/config", tok1, key1, host, ""), "", now)
	testing.expect_value(t, st, 200)
	testing.expect(t, strings.contains(reply, `"vapid_public_key":"`) && strings.contains(reply, `"subscribed":false`), reply)

	// POST /api/push/subscribe rejects SSRF endpoint and bad keys
	_, _, _, p256_b64, auth_b64 := test_make_ua_keys()
	bad_ep := fmt.tprintf(`{{"endpoint":"http://127.0.0.1:8080/push","keys":{{"p256dh":"%s","auth":"%s"}}}}`, p256_b64, auth_b64)
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok1, key1, host, origin), bad_ep, now)
	testing.expect_value(t, st, 400)

	bad_key := `{"endpoint":"https://fcm.googleapis.com/fcm/send/badkey","keys":{"p256dh":"AAAA","auth":"BBBB"}}`
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok1, key1, host, origin), bad_key, now)
	testing.expect_value(t, st, 400)

	// Valid subscribe + dedupe by endpoint
	ep1 := "https://fcm.googleapis.com/fcm/send/dev1"
	sub1 := fmt.tprintf(`{{"endpoint":"%s","keys":{{"p256dh":"%s","auth":"%s"}}}}`, ep1, p256_b64, auth_b64)
	st, reply, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok1, key1, host, origin), sub1, now)
	testing.expect(t, st == 200 && strings.contains(reply, `"count":1`), reply)
	st, reply, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok1, key1, host, origin), sub1, now + 5)
	testing.expect(t, st == 200 && strings.contains(reply, `"count":1`) && web_push_sub_count_for_test() == 1, "deduped by endpoint")

	// Device 2 subscribes with its own endpoint; device 1 cannot unsubscribe device 2's endpoint.
	ep2 := "https://web.push.apple.com/dev2"
	sub2 := fmt.tprintf(`{{"endpoint":"%s","keys":{{"p256dh":"%s","auth":"%s"}}}}`, ep2, p256_b64, auth_b64)
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok2, key2, host, origin), sub2, now)
	testing.expect(t, st == 200 && web_push_sub_count_for_test() == 2, "second browser subscribed")

	unsub_other := fmt.tprintf(`{{"endpoint":"%s"}}`, ep2)
	st, reply, _ = web_push_http_handle(test_push_req("POST", "/api/push/unsubscribe", tok1, key1, host, origin), unsub_other, now)
	testing.expect(t, st == 200 && strings.contains(reply, `"removed":0`) && web_push_sub_count_for_test() == 2, "cannot unsubscribe another browser")

	// Unpairing device 1 (web_token_forget) deletes only device 1's push subscriptions.
	testing.expect(t, web_token_forget(tok1), "unpaired device 1")
	testing.expect_value(t, web_push_sub_count_for_test(), 1)
	_ = id1

	// Revoking device 2 via Web_Revoke command deletes device 2's push subscriptions.
	res := run_command(Web_Revoke{id = id2}, {kind = .UI})
	testing.expect(t, res.ok, "revoked device 2")
	testing.expect_value(t, web_push_sub_count_for_test(), 0)

	// Per-device cap at WEB_PUSH_PER_DEVICE_MAX (4), and global cap at WEB_PUSH_SUBS_MAX (16).
	_, tok3, key3 := test_pair_browser("Cap 1", now)
	for i in 0 ..< WEB_PUSH_PER_DEVICE_MAX {
		body := fmt.tprintf(`{{"endpoint":"https://fcm.googleapis.com/fcm/send/dev3-%d","keys":{{"p256dh":"%s","auth":"%s"}}}}`, i, p256_b64, auth_b64)
		st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok3, key3, host, origin), body, now)
		testing.expectf(t, st == 200, "dev3 sub %d accepted", i)
	}
	over_dev := fmt.tprintf(`{{"endpoint":"https://fcm.googleapis.com/fcm/send/dev3-over","keys":{{"p256dh":"%s","auth":"%s"}}}}`, p256_b64, auth_b64)
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok3, key3, host, origin), over_dev, now)
	testing.expect_value(t, st, 400)

	// Fill remaining 12 slots across 3 more paired browsers to hit global cap 16.
	for d in 0 ..< 3 {
		_, dtok, dkey := test_pair_browser(fmt.tprintf("Cap %d", d + 2), now)
		for i in 0 ..< WEB_PUSH_PER_DEVICE_MAX {
			body := fmt.tprintf(`{{"endpoint":"https://fcm.googleapis.com/fcm/send/glob-%d-%d","keys":{{"p256dh":"%s","auth":"%s"}}}}`, d, i, p256_b64, auth_b64)
			st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", dtok, dkey, host, origin), body, now)
			testing.expectf(t, st == 200, "glob sub %d-%d accepted", d, i)
		}
	}
	testing.expect_value(t, web_push_sub_count_for_test(), WEB_PUSH_SUBS_MAX)

	// A 5th browser cannot exceed the global cap of 16.
	_, tok5, key5 := test_pair_browser("Cap 5", now)
	over_glob := fmt.tprintf(`{{"endpoint":"https://fcm.googleapis.com/fcm/send/cap-over","keys":{{"p256dh":"%s","auth":"%s"}}}}`, p256_b64, auth_b64)
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok5, key5, host, origin), over_glob, now)
	testing.expect_value(t, st, 400)
	testing.expect_value(t, web_push_sub_count_for_test(), WEB_PUSH_SUBS_MAX)

	// Direct subscribe for a non-paired device id is refused with 401.
	st, _, _ = web_push_subscribe("deadbeef0000", sub1, now)
	testing.expect_value(t, st, 401)
}

@(private = "file")
Push_Capture :: struct {
	mu:       sync.Mutex,
	status:   int,
	calls:    int,
	endpoint: string,
	auth_hdr: string,
	body:     []u8,
}

@(private = "file")
push_cap: Push_Capture

@(private = "file")
push_capture_reset :: proc(status := 201) {
	sync.guard(&push_cap.mu)
	heap := runtime.heap_allocator()
	delete(push_cap.endpoint, heap)
	delete(push_cap.auth_hdr, heap)
	delete(push_cap.body, heap)
	push_cap.endpoint = ""
	push_cap.auth_hdr = ""
	push_cap.body = nil
	push_cap.calls = 0
	push_cap.status = status
}

@(private = "file")
push_capture_sender :: proc(endpoint, auth_header: string, encrypted_body: []u8) -> (status: int, ok: bool) {
	sync.guard(&push_cap.mu)
	heap := runtime.heap_allocator()
	delete(push_cap.endpoint, heap)
	delete(push_cap.auth_hdr, heap)
	delete(push_cap.body, heap)
	push_cap.endpoint = strings.clone(endpoint, heap)
	push_cap.auth_hdr = strings.clone(auth_header, heap)
	push_cap.body = make([]u8, len(encrypted_body), heap)
	copy(push_cap.body, encrypted_body)
	push_cap.calls += 1
	st := push_cap.status
	return st, st >= 200 && st < 300
}

// Verify 410 Gone prunes dead subscription and notification hook delivers encrypted push without blocking.
@(test)
web_push_delivery_410_prune_and_notify_hook :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home := home_root
	home_root = ""
	inbox_drain()
	state = State{}
	core_detach_window()
	web_reset_for_test()
	web_push_reset_for_test()
	push_capture_reset(201)
	defer {
		web_push_reset_for_test()
		push_capture_reset(201)
		web_reset_for_test()
		core_detach_window()
		state = State{}
		home_root = saved_home
	}

	web_push_test_sender = push_capture_sender

	now := time.to_unix_seconds(time.now())
	state.settings.web_access = true
	dev_id, tok, key := test_pair_browser("Pixel", now)
	ua_priv, ua_pub, auth, p256_b64, auth_b64 := test_make_ua_keys()
	ep := "https://fcm.googleapis.com/fcm/send/live-sub"
	sub_json := fmt.tprintf(`{{"endpoint":"%s","keys":{{"p256dh":"%s","auth":"%s"}}}}`, ep, p256_b64, auth_b64)
	st, _, _ := web_push_http_handle(test_push_req("POST", "/api/push/subscribe", tok, key, "mac.ts.net", "https://mac.ts.net"), sub_json, now)
	testing.expect_value(t, st, 200)

	// 1. POST /api/push/test delivers valid encrypted test payload.
	reply: string
	st, reply, _ = web_push_http_handle(test_push_req("POST", "/api/push/test", tok, key, "mac.ts.net", "https://mac.ts.net"), "{}", now)
	testing.expect(t, st == 200 && strings.contains(reply, `"queued":1`), reply)
	testing.expect(t, web_push_wait_idle_for_test(), "worker drained")
	{
		sync.guard(&push_cap.mu)
		testing.expect_value(t, push_cap.calls, 1)
		testing.expect_value(t, push_cap.endpoint, ep)
		testing.expect(t, strings.has_prefix(push_cap.auth_hdr, "vapid t="), "vapid header present")
		plain, dok := test_decrypt_aes128gcm(ua_priv, ua_pub, auth, push_cap.body, context.temp_allocator)
		testing.expect(t, dok, "decrypted test push")
		testing.expect(t, strings.contains(string(plain), `"title":"Deckhand"`) && strings.contains(string(plain), `"url":"/#deck"`), string(plain))
	}

	// 2. Notification hook fires for a waiting session when no window is active, deep-linking to /#s/<id>.
	push_capture_reset(201)
	s := Open_Session{id = 77, pi_session_id = "pi-77", cwd = "/tmp/proj", title = "Deploy API"}
	append(&s.tabs, Tab{id = 88, kind = Pi_Tab{}, title = "pi", status = .Running, agent = .Working})
	s.active_tab = 88
	append(&state.open_sessions, s)
	fw_attach()
	fw_facts({active = false})

	notify_pi_status(&state.open_sessions[0], &state.open_sessions[0].tabs[0], .Working, waiting = true, question = false)
	testing.expect(t, web_push_wait_idle_for_test(), "waiting notice push drained")
	{
		sync.guard(&push_cap.mu)
		testing.expect_value(t, push_cap.calls, 1)
		plain, dok := test_decrypt_aes128gcm(ua_priv, ua_pub, auth, push_cap.body, context.temp_allocator)
		testing.expect(t, dok, "decrypted waiting notice")
		testing.expect(t, strings.contains(string(plain), `"tag":"deckhand-s-77"`) && strings.contains(string(plain), `"url":"/#s/77"`), string(plain))
		testing.expect(t, strings.contains(string(plain), "Waiting for you"), string(plain))
	}

	// 3. Respects notification prefs: when Waiting is .Never, no push is sent.
	push_capture_reset(201)
	state.settings.bell_os[.Waiting] = .Never
	notice_test_now = time.unix(now + 60, 0)
	defer { notice_test_now = {} }
	notify_session(&state.open_sessions[0], &state.open_sessions[0].tabs[0], .Waiting)
	testing.expect(t, web_push_wait_idle_for_test(), "drained")
	{
		sync.guard(&push_cap.mu)
		testing.expect_value(t, push_cap.calls, 0)
	}
	state.settings.bell_os[.Waiting] = .Default

	// 3b. When web_access is disabled, no push notifications are queued.
	push_capture_reset(201)
	state.settings.web_access = false
	notice_test_now = time.unix(now + 120, 0)
	notify_session(&state.open_sessions[0], &state.open_sessions[0].tabs[0], .Waiting)
	testing.expect(t, web_push_wait_idle_for_test(), "drained")
	{
		sync.guard(&push_cap.mu)
		testing.expect_value(t, push_cap.calls, 0)
	}
	state.settings.web_access = true

	// 4. HTTP 410 Gone prunes the dead subscription automatically.
	push_capture_reset(410)
	st, _, _ = web_push_http_handle(test_push_req("POST", "/api/push/test", tok, key, "mac.ts.net", "https://mac.ts.net"), "{}", now)
	testing.expect_value(t, st, 200)
	testing.expect(t, web_push_wait_idle_for_test(), "410 delivery drained")
	testing.expect_value(t, web_push_sub_count_for_test(), 0)
	_ = dev_id
}

// Regression (P1-1): after a cold restart (without hitting /api/push/*), web_push_notify_notice
// loads persisted subscriptions from disk and delivers the push.
@(test)
web_push_cold_restart_loads_and_delivers :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home := home_root
	tmp_dir := fmt.tprintf("%s/dk-push-cold-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(tmp_dir)
	home_root = tmp_dir
	state = State{}
	core_detach_window()
	web_reset_for_test()
	web_push_reload_for_test()
	push_capture_reset(201)
	defer {
		web_push_reset_for_test()
		push_capture_reset(201)
		web_reset_for_test()
		core_detach_window()
		state = State{}
		home_root = saved_home
		remove_tree(tmp_dir)
	}

	now := time.to_unix_seconds(time.now())
	dev_id, _, _ := test_pair_browser("iPhone Cold", now)
	// Persist paired device to disk as core would before restart.
	_ = os.write_entire_file(web_devices_path(), transmute([]u8)web_devices_encode(web_devices_for_test()))
	ua_priv, ua_pub, auth, p256_b64, auth_b64 := test_make_ua_keys()
	ep := "https://web.push.apple.com/cold-restart-sub"
	sub_body := fmt.tprintf(`{{"endpoint":"%s","keys":{{"p256dh":"%s","auth":"%s"}}}}`, ep, p256_b64, auth_b64)
	st, _, _ := web_push_subscribe(dev_id, sub_body, now)
	testing.expect_value(t, st, 200)

	// Simulate cold restart: both web devices and web push memory cleared, loaded = false.
	web_reload_for_test()
	web_push_reload_for_test()
	testing.expect_value(t, web_push_sub_count_for_test(), 0)

	web_push_test_sender = push_capture_sender
	state.settings.web_access = true
	web_push_notify_notice(Notice{kind = .Waiting, session = 55, title = "Restart test"})
	testing.expect(t, web_push_wait_idle_for_test(), "cold-restart push drained")
	testing.expect_value(t, web_push_sub_count_for_test(), 1)
	{
		sync.guard(&push_cap.mu)
		testing.expect_value(t, push_cap.calls, 1)
		testing.expect_value(t, push_cap.endpoint, ep)
		plain, dok := test_decrypt_aes128gcm(ua_priv, ua_pub, auth, push_cap.body, context.temp_allocator)
		testing.expect(t, dok && strings.contains(string(plain), `"url":"/#s/55"`), string(plain))
	}
}

// Regression (P1-2): devices expired during web_load_locked and orphaned device_ids are pruned
// before enqueueing and never receive pushes, even across restart.
@(test)
web_push_startup_expiry_and_orphan_pruning :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home := home_root
	tmp_dir := fmt.tprintf("%s/dk-push-exp-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(tmp_dir)
	home_root = tmp_dir
	state = State{}
	core_detach_window()
	web_reset_for_test()
	web_push_reload_for_test()
	push_capture_reset(201)
	defer {
		web_push_reset_for_test()
		push_capture_reset(201)
		web_reset_for_test()
		core_detach_window()
		state = State{}
		home_root = saved_home
		remove_tree(tmp_dir)
	}

	now := time.to_unix_seconds(time.now())
	live_id, _, _ := test_pair_browser("Live Phone", now)
	exp_id, _, _ := test_pair_browser("Old Phone", now)
	_, _, _, p256_b64, auth_b64 := test_make_ua_keys()
	ep_live := "https://fcm.googleapis.com/fcm/send/live-only"
	ep_exp := "https://fcm.googleapis.com/fcm/send/expired-dev"
	ep_orphan := "https://fcm.googleapis.com/fcm/send/orphan-dev"

	// Persist devices where exp_id is older than WEB_DEVICE_IDLE_S.
	devs := web_devices_for_test()
	for &d in devs {
		if d.id == exp_id {
			d.paired = now - WEB_DEVICE_IDLE_S - 1000
			d.last_seen = d.paired
		}
	}
	_ = os.write_entire_file(web_devices_path(), transmute([]u8)web_devices_encode(devs))

	// Persist subscriptions for live_id, exp_id, and an unknown orphan device id.
	p256, auth, _ := web_push_validate_keys(p256_b64, auth_b64)
	subs := [3]Web_Push_Sub{
		{device_id = live_id, endpoint = ep_live, p256dh = p256, auth = auth, created = now},
		{device_id = exp_id, endpoint = ep_exp, p256dh = p256, auth = auth, created = now},
		{device_id = "000000orphan", endpoint = ep_orphan, p256dh = p256, auth = auth, created = now},
	}
	_ = os.write_entire_file(web_push_subs_path(), transmute([]u8)web_push_subs_encode(subs[:]))
	priv, pub, _ := web_push_vapid_generate()
	_ = os.write_entire_file(web_push_vapid_path(), transmute([]u8)web_push_vapid_encode(priv, pub))

	// Simulate cold restart and fire a notice.
	web_reload_for_test()
	web_push_reload_for_test()
	web_push_test_sender = push_capture_sender
	state.settings.web_access = true
	web_push_notify_notice(Notice{kind = .Waiting, session = 99, title = "Expiry check"})
	testing.expect(t, web_push_wait_idle_for_test(), "drained")

	// Only live_id received the push; expired & orphaned subscriptions were pruned from memory and disk.
	testing.expect_value(t, web_push_sub_count_for_test(), 1)
	{
		sync.guard(&push_cap.mu)
		testing.expect_value(t, push_cap.calls, 1)
		testing.expect_value(t, push_cap.endpoint, ep_live)
	}
	disk_bytes, rerr := os.read_entire_file(web_push_subs_path(), context.temp_allocator)
	testing.expect(t, rerr == nil, "subs file exists on disk")
	disk_subs := web_push_subs_decode(string(disk_bytes), context.temp_allocator)
	testing.expect(t, len(disk_subs) == 1 && disk_subs[0].endpoint == ep_live, "disk pruned to live device only")
}

// Regression (P1-3): concurrent subscribe/revoke/unsubscribe operations serialize disk writes so
// web_push_subscriptions.json always matches the final in-memory state.
@(test)
web_push_concurrent_saves_serialized :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home := home_root
	tmp_dir := fmt.tprintf("%s/dk-push-race-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(tmp_dir)
	home_root = tmp_dir
	web_reset_for_test()
	web_push_reload_for_test()
	defer {
		web_push_reset_for_test()
		web_reset_for_test()
		home_root = saved_home
		remove_tree(tmp_dir)
	}

	now := time.to_unix_seconds(time.now())
	id_a, _, _ := test_pair_browser("Dev A", now)
	id_b, _, _ := test_pair_browser("Dev B", now)
	_, _, _, p256_b64, auth_b64 := test_make_ua_keys()

	Worker_Ctx :: struct {
		dev_id:   string,
		prefix:   string,
		p256_b64: string,
		auth_b64: string,
		now:      i64,
		revoke:   bool,
	}
	ctx_a := Worker_Ctx{dev_id = id_a, prefix = "a", p256_b64 = p256_b64, auth_b64 = auth_b64, now = now, revoke = true}
	ctx_b := Worker_Ctx{dev_id = id_b, prefix = "b", p256_b64 = p256_b64, auth_b64 = auth_b64, now = now, revoke = false}

	worker_fn :: proc(raw: rawptr) {
		context.allocator = runtime.heap_allocator()
		c := (^Worker_Ctx)(raw)
		for i in 0 ..< 3 {
			body := fmt.tprintf(`{{"endpoint":"https://fcm.googleapis.com/fcm/send/%s-%d","keys":{{"p256dh":"%s","auth":"%s"}}}}`, c.prefix, i, c.p256_b64, c.auth_b64)
			_, _, _ = web_push_subscribe(c.dev_id, body, c.now)
		}
		if c.revoke {
			_ = web_push_revoke_device(c.dev_id)
		} else {
			_, _, _, _ = web_push_unsubscribe(c.dev_id, fmt.tprintf(`{{"endpoint":"https://fcm.googleapis.com/fcm/send/%s-0"}}`, c.prefix))
		}
		free_all(context.temp_allocator)
	}

	t1 := thread.create_and_start_with_data(&ctx_a, worker_fn)
	t2 := thread.create_and_start_with_data(&ctx_b, worker_fn)
	thread.join(t1)
	thread.destroy(t1)
	thread.join(t2)
	thread.destroy(t2)

	// Dev A was revoked (0 remaining); Dev B added 3 and removed 1 (2 remaining).
	testing.expect_value(t, web_push_sub_count_for_test(), 2)
	disk_bytes, rerr := os.read_entire_file(web_push_subs_path(), context.temp_allocator)
	testing.expect(t, rerr == nil, "subs file readable")
	disk_subs := web_push_subs_decode(string(disk_bytes), context.temp_allocator)
	testing.expect_value(t, len(disk_subs), 2)
	for s in disk_subs {
		testing.expect_value(t, s.device_id, id_b)
	}
}

// Regression (P2-7): run_group cancellation via stop flag terminates an in-flight child promptly.
@(test)
web_push_run_group_fast_cancel :: proc(t: ^testing.T) {
	stop_flag := false
	killer := thread.create_and_start_with_data(&stop_flag, proc(p: rawptr) {
		time.sleep(100 * time.Millisecond)
		sync.atomic_store((^bool)(p), true)
	})
	start := time.tick_now()
	_, st := run_group({"/bin/sleep", "30"}, 10 * time.Second, stop = &stop_flag)
	elapsed := time.tick_since(start)
	thread.join(killer)
	thread.destroy(killer)
	testing.expect_value(t, st, Run_Status.Timed_Out)
	testing.expectf(t, elapsed < 2 * time.Second, "cancelled child exited promptly (%v)", elapsed)
}
} // when TEST_HOOKS

// Where a tapped notice leads: a session's own page, else a route the page has (a job's: the
// sidebar home, an empty fragment, as the page has no Jobs view; anything else: the Deck).
@(test)
web_push_target_routes :: proc(t: ^testing.T) {
	cases := []struct {
		n:        Notice,
		tag, url: string,
	}{
		{{kind = .Waiting, session = 42}, "deckhand-s-42", "/#s/42"},
		{{kind = .Job_Needs_You, session = 7, job_id = "j"}, "deckhand-s-7", "/#s/7"},
		{{kind = .Job_Failed, job_id = "j"}, "deckhand-jobs", "/#"},
		{{kind = .Job_Needs_You}, "deckhand-jobs", "/#"},
		{{kind = .Waiting}, "deckhand-deck", "/#deck"},
	}
	for c in cases {
		tag, url := web_push_target(c.n)
		testing.expectf(t, tag == c.tag && url == c.url, "%v: %s %s", c.n.kind, tag, url)
	}
}
