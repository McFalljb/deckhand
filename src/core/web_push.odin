package core

// Opt-in Web Push notifications (RFC 8292 VAPID + RFC 8291 / RFC 8188 aes128gcm):
// pure Odin stdlib crypto (no C/OpenSSL dependencies, builds cleanly on macOS and linux_amd64).
//
// Files in <data> (0600, atomic temp+fsync+rename, protected from agent/editor reads via
// settings_files.odin):
//   - web_push_vapid.json         P-256 VAPID keypair (generated once on first push setup)
//   - web_push_subscriptions.json paired-browser subscriptions (capped at WEB_PUSH_SUBS_MAX)
//
// Delivery runs asynchronously on a single lazily-started background worker consuming a bounded
// queue (WEB_PUSH_QUEUE_MAX). HTTP 404/410 prunes the dead subscription cleanly. Revoking or
// unpairing a browser (web.odin) immediately removes all subscriptions bound to that browser id.

import "base:runtime"
import "core:crypto"
import "core:crypto/aes"
import "core:crypto/ecdh"
import "core:crypto/ecdsa"
import "core:crypto/hash"
import "core:crypto/hkdf"
import "core:encoding/base64"
import "core:encoding/endian"
import "core:encoding/hex"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strconv"
import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:thread"
import "core:time"

import jg "../jsonguard"

WEB_PUSH_VAPID_FILE :: "web_push_vapid.json"
WEB_PUSH_SUBS_FILE :: "web_push_subscriptions.json"
WEB_PUSH_VAPID_SUBJECT :: "https://github.com/McFalljb/deckhand"
WEB_PUSH_JWT_TTL_S :: 12 * 3600
WEB_PUSH_SUBS_MAX :: 16
WEB_PUSH_PER_DEVICE_MAX :: 4
WEB_PUSH_QUEUE_MAX :: 64
WEB_PUSH_ENDPOINT_MAX :: 2048
WEB_PUSH_PLAINTEXT_MAX :: 3000
WEB_PUSH_RECORD_SIZE :: 4096
WEB_PUSH_VAPID_FILE_MAX :: 4 * 1024
WEB_PUSH_SUBS_FILE_MAX :: 64 * 1024
WEB_PUSH_BODY_TRUNC_MAX :: 160

Web_Push_Sub :: struct {
	device_id: string, // heap: paired browser id (Web_Device.id)
	endpoint:  string, // heap: validated HTTPS push service URL
	p256dh:    [65]u8, // uncompressed P-256 point (0x04 || X || Y)
	auth:      [16]u8, // 16-byte authentication secret
	created:   i64, // unix seconds
}

@(private = "file")
Web_Push_Job :: struct {
	endpoint: string, // heap
	p256dh:   [65]u8,
	auth:     [16]u8,
	payload:  string, // heap: UTF-8 JSON notification payload
}

when TEST_HOOKS {
	// Test sender hook: intercepts outbound Web Push delivery before curl.
	// Returns HTTP status code (e.g. 201, 404, 410) and ok flag.
	Web_Push_Test_Sender :: proc(endpoint, auth_header: string, encrypted_body: []u8) -> (status: int, ok: bool)
	web_push_test_sender: Web_Push_Test_Sender
}

@(private = "file")
web_push: struct {
	save_mu:        sync.Mutex, // strict lock order: save_mu BEFORE mu (never nested with web.mu)
	mu:             sync.Mutex,
	cond:           sync.Cond,
	loaded:         bool,
	loaded_atomic:  bool, // atomic mirror of loaded for lock-free fast path in notify.odin
	has_vapid:      bool,
	vapid_priv:     [32]u8,
	vapid_pub:      [65]u8,
	vapid_pub_b64:  string, // heap
	subs:           [dynamic]Web_Push_Sub,
	sub_count:      int, // atomic mirror of len(subs) for lock-free fast path in notify.odin
	queue:          [dynamic]Web_Push_Job,
	worker:         ^thread.Thread,
	worker_running: bool,
	in_flight:      bool,
	stopping:       bool,
	stop_flag:      bool, // atomic: cancels an in-flight curl child via run_group(stop = ...)
}

// ---- base64url helpers (RFC 4648 §5, no padding on encode) ----

web_push_b64url_encode :: proc(data: []u8, allocator := context.temp_allocator) -> string {
	enc, err := base64.encode(data, base64.ENC_URL_TABLE, context.temp_allocator)
	if err != nil do return ""
	trimmed := strings.trim_right(enc, "=")
	return strings.clone(trimmed, allocator)
}

web_push_b64url_decode :: proc(s: string, allocator := context.temp_allocator) -> (out: []u8, ok: bool) {
	if len(s) == 0 do return nil, false
	pad := 0
	for i := len(s) - 1; i >= 0 && s[i] == '='; i -= 1 do pad += 1
	if pad > 2 do return nil, false
	if pad > 0 && len(s) % 4 != 0 do return nil, false
	core_s := s[:len(s) - pad]
	if len(core_s) == 0 || len(core_s) % 4 == 1 do return nil, false
	for ch in transmute([]u8)core_s {
		switch ch {
		case 'A' ..= 'Z', 'a' ..= 'z', '0' ..= '9', '-', '_':
		case: return nil, false
		}
	}
	decoded, err := base64.decode(core_s, base64.DEC_URL_TABLE, allocator = allocator)
	if err != nil do return nil, false
	return decoded, true
}

// ---- endpoint SSRF validation & origin extraction ----

// Validates a Web Push endpoint URL and returns its normalized origin ("https://host" or
// "https://host:port" for non-443 ports) in temp allocator.
// Refuses non-HTTPS, empty/invalid hosts, > 2048 bytes, whitespace/control/quote chars,
// userinfo (@), localhost, raw IPv4/IPv6 literals, single-label hosts, and private/local suffixes.
web_push_endpoint_origin :: proc(endpoint: string, allocator := context.temp_allocator) -> (origin: string, ok: bool) {
	if len(endpoint) <= len("https://") || len(endpoint) > WEB_PUSH_ENDPOINT_MAX do return "", false
	if !strings.has_prefix(endpoint, "https://") do return "", false
	for ch in transmute([]u8)endpoint {
		if ch <= 0x20 || ch >= 0x7f do return "", false
		switch ch {
		case '"', '\\', '\'', '#', '`', '{', '}', '[', ']':
			return "", false
		}
	}
	rest := endpoint[len("https://"):]
	auth_end := len(rest)
	for i in 0 ..< len(rest) {
		if rest[i] == '/' || rest[i] == '?' {
			auth_end = i
			break
		}
	}
	authority := rest[:auth_end]
	if len(authority) == 0 do return "", false
	if strings.index_any(authority, "@[]") >= 0 do return "", false
	host_raw := authority
	port_raw := ""
	if colon := strings.index_byte(authority, ':'); colon >= 0 {
		if strings.index_byte(authority[colon + 1:], ':') >= 0 do return "", false // raw IPv6
		host_raw = authority[:colon]
		port_raw = authority[colon + 1:]
		if len(port_raw) == 0 || len(port_raw) > 5 do return "", false
		for ch in transmute([]u8)port_raw do if ch < '0' || ch > '9' do return "", false
		p, pok := strconv.parse_uint(port_raw, 10)
		if !pok || p == 0 || p > 65535 do return "", false
	}
	if len(host_raw) == 0 || len(host_raw) > 253 do return "", false
	host := strings.to_lower(host_raw, context.temp_allocator)
	if host[0] == '.' || host[len(host) - 1] == '.' || strings.contains(host, "..") do return "", false
	if strings.index_byte(host, '.') < 0 do return "", false // single-label host (localhost, metadata, intranet, ...)

	// Validate DNS labels and require the final TLD label to contain at least one ASCII letter
	// (rejects dotted-quad, integer, octal, and hex IPv4 literals).
	last_label := ""
	iter := host
	for label in strings.split_iterator(&iter, ".") {
		if len(label) == 0 || len(label) > 63 do return "", false
		if label[0] == '-' || label[len(label) - 1] == '-' do return "", false
		for ch in transmute([]u8)label {
			if !((ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') || ch == '-') do return "", false
		}
		last_label = label
	}
	tld_has_alpha := false
	for ch in transmute([]u8)last_label {
		if ch >= 'a' && ch <= 'z' {
			tld_has_alpha = true
			break
		}
	}
	if !tld_has_alpha do return "", false

	// Defense-in-depth against any raw IP literal recognized by inet_pton.
	chost := strings.clone_to_cstring(host, context.temp_allocator)
	ip_buf: [16]u8
	if posix.inet_pton(.INET, chost, &ip_buf[0]) == .SUCCESS do return "", false
	if posix.inet_pton(.INET6, chost, &ip_buf[0]) == .SUCCESS do return "", false

	// Reject localhost and private/local-network DNS suffixes.
	if host == "localhost" do return "", false
	for suffix in ([]string{".localhost", ".local", ".internal", ".localdomain", ".arpa", ".lan", ".home", ".corp", ".intranet"}) {
		if strings.has_suffix(host, suffix) do return "", false
	}

	if port_raw == "" || port_raw == "443" {
		return fmt.aprintf("https://%s", host, allocator = allocator), true
	}
	return fmt.aprintf("https://%s:%s", host, port_raw, allocator = allocator), true
}

// ---- pure-Odin VAPID (RFC 8292) & RFC 8291 / RFC 8188 aes128gcm crypto ----

// Generates a fresh P-256 VAPID keypair (32-byte private scalar, 65-byte uncompressed public point).
web_push_vapid_generate :: proc() -> (priv: [32]u8, pub: [65]u8, ok: bool) {
	pk: ecdsa.Private_Key
	defer ecdsa.private_key_clear(&pk)
	if !ecdsa.private_key_generate(&pk, .SECP256R1) do return {}, {}, false
	ecdsa.private_key_bytes(&pk, priv[:])
	ecdsa.private_key_public_bytes(&pk, pub[:])
	return priv, pub, pub[0] == 0x04
}

// Builds RFC 8292 Authorization header: "vapid t=<es256_jwt>, k=<pub_b64url>".
web_push_vapid_auth :: proc(
	endpoint: string,
	now_unix: i64,
	priv_bytes: [32]u8,
	pub_bytes: [65]u8,
	allocator := context.temp_allocator,
) -> (header: string, ok: bool) {
	priv_bytes := priv_bytes
	pub_bytes := pub_bytes
	origin, ook := web_push_endpoint_origin(endpoint, context.temp_allocator)
	if !ook do return "", false
	pk: ecdsa.Private_Key
	defer ecdsa.private_key_clear(&pk)
	if !ecdsa.private_key_set_bytes(&pk, .SECP256R1, priv_bytes[:]) do return "", false

	hdr_json := `{"typ":"JWT","alg":"ES256"}`
	pb := strings.builder_make(context.temp_allocator)
	strings.write_string(&pb, `{"aud":`)
	json_quote(&pb, origin)
	fmt.sbprintf(&pb, `,"exp":%d,"sub":"%s"}}`, now_unix + WEB_PUSH_JWT_TTL_S, WEB_PUSH_VAPID_SUBJECT)

	hdr_b64 := web_push_b64url_encode(transmute([]u8)hdr_json, context.temp_allocator)
	pay_b64 := web_push_b64url_encode(pb.buf[:], context.temp_allocator)
	signing_input := fmt.tprintf("%s.%s", hdr_b64, pay_b64)

	sig: [64]u8
	if !ecdsa.sign_raw(&pk, .SHA256, transmute([]u8)signing_input, sig[:]) do return "", false
	sig_b64 := web_push_b64url_encode(sig[:], context.temp_allocator)
	pub_b64 := web_push_b64url_encode(pub_bytes[:], context.temp_allocator)
	return fmt.aprintf("vapid t=%s.%s, k=%s", signing_input, sig_b64, pub_b64, allocator = allocator), true
}

// Encrypts plaintext using RFC 8291 + RFC 8188 aes128gcm content coding.
// Optional as_priv_override (32 bytes) and salt_override (16 bytes) allow deterministic
// test-vector verification (RFC 8291 Appendix A).
web_push_encrypt_aes128gcm :: proc(
	ua_pub_bytes: [65]u8,
	auth_secret: [16]u8,
	plaintext: []u8,
	allocator := context.temp_allocator,
	as_priv_override: []u8 = nil,
	salt_override: []u8 = nil,
) -> (body: []u8, ok: bool) {
	ua_pub_bytes := ua_pub_bytes
	auth_secret := auth_secret
	if ua_pub_bytes[0] != 0x04 || len(plaintext) > WEB_PUSH_PLAINTEXT_MAX do return nil, false

	ua_pub: ecdh.Public_Key
	defer ecdh.public_key_clear(&ua_pub)
	if !ecdh.public_key_set_bytes(&ua_pub, .SECP256R1, ua_pub_bytes[:]) do return nil, false

	as_priv: ecdh.Private_Key
	defer ecdh.private_key_clear(&as_priv)
	if len(as_priv_override) == 32 {
		if !ecdh.private_key_set_bytes(&as_priv, .SECP256R1, as_priv_override) do return nil, false
	} else {
		if !ecdh.private_key_generate(&as_priv, .SECP256R1) do return nil, false
	}

	as_pub: [65]u8
	ecdh.private_key_public_bytes(&as_priv, as_pub[:])

	ecdh_secret: [32]u8
	defer crypto.zero_explicit(&ecdh_secret, len(ecdh_secret))
	if !ecdh.ecdh(&as_priv, &ua_pub, ecdh_secret[:]) do return nil, false

	salt: [16]u8
	if len(salt_override) == 16 {
		copy(salt[:], salt_override)
	} else {
		crypto.rand_bytes(salt[:])
	}

	// RFC 8291 §3.3: IKM = HKDF-SHA-256(salt=auth_secret, ikm=ecdh_secret,
	// info="WebPush: info\x00" || ua_pub || as_pub, L=32)
	key_info: [14 + 65 + 65]u8
	copy(key_info[0:14], "WebPush: info\x00")
	copy(key_info[14:79], ua_pub_bytes[:])
	copy(key_info[79:144], as_pub[:])

	ikm: [32]u8
	defer crypto.zero_explicit(&ikm, len(ikm))
	hkdf.extract_and_expand(.SHA256, auth_secret[:], ecdh_secret[:], key_info[:], ikm[:])

	// RFC 8291 §3.4 / RFC 8188 §2.2-2.3: PRK = HKDF-Extract(salt, IKM), then CEK (16) and NONCE (12).
	prk: [32]u8
	defer crypto.zero_explicit(&prk, len(prk))
	hkdf.extract(.SHA256, salt[:], ikm[:], prk[:])

	cek: [16]u8
	defer crypto.zero_explicit(&cek, len(cek))
	hkdf.expand(.SHA256, prk[:], transmute([]u8)string("Content-Encoding: aes128gcm\x00"), cek[:])

	nonce: [12]u8
	defer crypto.zero_explicit(&nonce, len(nonce))
	hkdf.expand(.SHA256, prk[:], transmute([]u8)string("Content-Encoding: nonce\x00"), nonce[:])

	// RFC 8188 §2: plaintext || 0x02 (final record delimiter).
	padded := make([]u8, len(plaintext) + 1, context.temp_allocator)
	copy(padded[:len(plaintext)], plaintext)
	padded[len(plaintext)] = 0x02

	// Header (86 bytes): salt(16) || rs(4 BE = 4096) || idlen(1 = 65) || as_pub(65)
	// Body: header(86) || ciphertext(len(padded)) || tag(16)
	header_len :: 16 + 4 + 1 + 65
	tag_len :: 16
	out := make([]u8, header_len + len(padded) + tag_len, allocator)
	copy(out[0:16], salt[:])
	endian.unchecked_put_u32be(out[16:20], WEB_PUSH_RECORD_SIZE)
	out[20] = 65
	copy(out[21:86], as_pub[:])

	gcm: aes.Context_GCM
	aes.init_gcm(&gcm, cek[:])
	defer aes.reset_gcm(&gcm)
	aes.seal_gcm(&gcm, out[header_len:header_len + len(padded)], out[header_len + len(padded):], nonce[:], nil, padded)
	return out, true
}

// ---- persistence (0600 atomic files in home_root, credential-protected) ----

web_push_vapid_path :: proc() -> string {
	if home_root == "" do return ""
	return fmt.tprintf("%s/%s", strings.trim_right(home_root, "/"), WEB_PUSH_VAPID_FILE)
}

web_push_subs_path :: proc() -> string {
	if home_root == "" do return ""
	return fmt.tprintf("%s/%s", strings.trim_right(home_root, "/"), WEB_PUSH_SUBS_FILE)
}

// Files in home_root that hold Web Push private/auth material (settings_files.odin credential guards).
web_push_credential_files :: proc() -> []string {
	if home_root == "" do return nil
	out := make([dynamic]string, 0, 2, context.temp_allocator)
	append(&out, web_push_vapid_path(), web_push_subs_path())
	return out[:]
}

web_push_credential :: proc(path: string) -> bool {
	if home_root == "" || path == "" do return false
	lp := strings.to_lower(path, context.temp_allocator)
	for f in web_push_credential_files() {
		for cand in ([2]string{f, fs_real(f)}) {
			if cand == "" do continue
			if lp == strings.to_lower(cand, context.temp_allocator) do return true
		}
	}
	return false
}

@(private = "file")
web_push_write_all :: proc(fd: posix.FD, data: []u8) -> bool {
	b := data
	for len(b) > 0 {
		n := posix.write(fd, raw_data(b), uint(len(b)))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return false
		}
		b = b[n:]
	}
	return true
}

// Writes data atomically with 0600 perms (O_EXCL|O_NOFOLLOW temp file beside target, fsync, rename).
@(private = "file")
web_push_write_0600 :: proc(path: string, data: []u8) -> bool {
	if path == "" do return false
	cpath := strings.clone_to_cstring(path, context.temp_allocator)
	st: posix.stat_t
	if posix.lstat(cpath, &st) == .OK && !posix.S_ISREG(st.st_mode) do return false
	rnd: [8]u8
	crypto.rand_bytes(rnd[:])
	tmp := fmt.tprintf("%s.tmp-%s", path, string(hex.encode(rnd[:], context.temp_allocator)))
	ctmp := strings.clone_to_cstring(tmp, context.temp_allocator)
	fd := posix.open(ctmp, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return false
	good := web_push_write_all(fd, data) && posix.fsync(fd) == .OK
	posix.close(fd)
	if good do good = posix.rename(ctmp, cpath) == 0
	if !good {
		posix.unlink(ctmp)
		return false
	}
	return true
}

// Reads a regular file (O_NOFOLLOW) up to max_bytes.
@(private = "file")
web_push_read_capped :: proc(path: string, max_bytes: int, allocator := context.temp_allocator) -> (text: string, ok: bool) {
	if path == "" do return "", false
	fd := posix.open(strings.clone_to_cstring(path, context.temp_allocator), {.NOFOLLOW, .CLOEXEC, .NONBLOCK})
	if fd < 0 do return "", false
	defer posix.close(fd)
	st: posix.stat_t
	if posix.fstat(fd, &st) != .OK || !posix.S_ISREG(st.st_mode) do return "", false
	if st.st_size <= 0 || int(st.st_size) > max_bytes do return "", false
	buf := make([]u8, int(st.st_size) + 1, context.temp_allocator)
	got := 0
	for got < len(buf) {
		room := len(buf) - got
		n := posix.read(fd, &buf[got], uint(room))
		if n < 0 {
			if posix.errno() == .EINTR do continue
			return "", false
		}
		if n == 0 do break
		got += n
	}
	if got > max_bytes do return "", false
	return strings.clone(string(buf[:got]), allocator), true
}

web_push_vapid_encode :: proc(priv: [32]u8, pub: [65]u8) -> string {
	priv := priv
	pub := pub
	priv_b64 := web_push_b64url_encode(priv[:], context.temp_allocator)
	pub_b64 := web_push_b64url_encode(pub[:], context.temp_allocator)
	return fmt.tprintf(`{{"v":1,"private_key":"%s","public_key":"%s"}}` + "\n", priv_b64, pub_b64)
}

web_push_vapid_decode :: proc(text: string) -> (priv: [32]u8, pub: [65]u8, ok: bool) {
	if len(text) == 0 || len(text) > WEB_PUSH_VAPID_FILE_MAX do return {}, {}, false
	v, err := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if err != nil do return {}, {}, false
	o, is_obj := v.(json.Object)
	if !is_obj do return {}, {}, false
	priv_s, _ := o["private_key"].(json.String)
	pub_s, _ := o["public_key"].(json.String)
	priv_raw, pok := web_push_b64url_decode(priv_s, context.temp_allocator)
	pub_raw, uok := web_push_b64url_decode(pub_s, context.temp_allocator)
	if !pok || !uok || len(priv_raw) != 32 || len(pub_raw) != 65 || pub_raw[0] != 0x04 do return {}, {}, false
	pk: ecdsa.Private_Key
	defer ecdsa.private_key_clear(&pk)
	if !ecdsa.private_key_set_bytes(&pk, .SECP256R1, priv_raw) do return {}, {}, false
	derived_pub: [65]u8
	ecdsa.private_key_public_bytes(&pk, derived_pub[:])
	if crypto.compare_constant_time(derived_pub[:], pub_raw) != 1 do return {}, {}, false
	copy(priv[:], priv_raw)
	copy(pub[:], pub_raw)
	return priv, pub, true
}

web_push_subs_encode :: proc(list: []Web_Push_Sub) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"v":1,"subscriptions":[`)
	for &s, i in list {
		if i > 0 do strings.write_byte(&b, ',')
		strings.write_string(&b, `{"device_id":`)
		json_quote(&b, s.device_id)
		strings.write_string(&b, `,"endpoint":`)
		json_quote(&b, s.endpoint)
		p256dh_b64 := web_push_b64url_encode(s.p256dh[:], context.temp_allocator)
		auth_b64 := web_push_b64url_encode(s.auth[:], context.temp_allocator)
		fmt.sbprintf(&b, `,"p256dh":"%s","auth":"%s","created":%d}}`, p256dh_b64, auth_b64, s.created)
	}
	strings.write_string(&b, "]}\n")
	return strings.to_string(b)
}

web_push_subs_decode :: proc(text: string, allocator := context.allocator) -> []Web_Push_Sub {
	out := make([dynamic]Web_Push_Sub, allocator)
	if len(text) == 0 || len(text) > WEB_PUSH_SUBS_FILE_MAX do return out[:]
	v, err := jg.parse_string(text, .JSON, true, context.temp_allocator)
	if err != nil do return out[:]
	root, is_obj := v.(json.Object)
	if !is_obj do return out[:]
	arr, is_arr := root["subscriptions"].(json.Array)
	if !is_arr do return out[:]
	for e in arr {
		if len(out) >= WEB_PUSH_SUBS_MAX do break
		o, ok := e.(json.Object)
		if !ok do continue
		dev_id, _ := o["device_id"].(json.String)
		endpoint, _ := o["endpoint"].(json.String)
		p256_s, _ := o["p256dh"].(json.String)
		auth_s, _ := o["auth"].(json.String)
		created, _ := o["created"].(json.Integer)
		if len(dev_id) == 0 || len(dev_id) > 64 do continue
		if _, eok := web_push_endpoint_origin(endpoint, context.temp_allocator); !eok do continue
		p256, auth, kok := web_push_validate_keys(p256_s, auth_s)
		if !kok do continue
		dup := false
		for existing in out do if existing.endpoint == endpoint {
			dup = true
			break
		}
		if dup do continue
		append(&out, Web_Push_Sub{
			device_id = strings.clone(dev_id, allocator),
			endpoint  = strings.clone(endpoint, allocator),
			p256dh    = p256,
			auth      = auth,
			created   = created,
		})
	}
	return out[:]
}

// Validates subscriber p256dh (65-byte uncompressed valid P-256 point) and auth (16 bytes).
web_push_validate_keys :: proc(p256dh_b64, auth_b64: string) -> (p256dh: [65]u8, auth: [16]u8, ok: bool) {
	p256_raw, pok := web_push_b64url_decode(p256dh_b64, context.temp_allocator)
	auth_raw, aok := web_push_b64url_decode(auth_b64, context.temp_allocator)
	if !pok || !aok || len(p256_raw) != 65 || p256_raw[0] != 0x04 || len(auth_raw) != 16 do return {}, {}, false
	pub: ecdh.Public_Key
	defer ecdh.public_key_clear(&pub)
	if !ecdh.public_key_set_bytes(&pub, .SECP256R1, p256_raw) do return {}, {}, false
	copy(p256dh[:], p256_raw)
	copy(auth[:], auth_raw)
	return p256dh, auth, true
}

@(private = "file")
web_push_sub_free :: proc(s: ^Web_Push_Sub) {
	heap := runtime.heap_allocator()
	delete(s.device_id, heap)
	delete(s.endpoint, heap)
	crypto.zero_explicit(&s.auth, len(s.auth))
	s^ = {}
}

@(private = "file")
web_push_job_free :: proc(j: ^Web_Push_Job) {
	heap := runtime.heap_allocator()
	delete(j.endpoint, heap)
	delete(j.payload, heap)
	crypto.zero_explicit(&j.auth, len(j.auth))
	j^ = {}
}

// Loads VAPID keypair and subscriptions from home_root once (web_push.mu held).
@(private = "file")
web_push_load_locked :: proc() {
	if web_push.loaded do return
	web_push.loaded = true
	heap := runtime.heap_allocator()
	if web_push.subs == nil do web_push.subs = make([dynamic]Web_Push_Sub, heap)
	if text, ok := web_push_read_capped(web_push_vapid_path(), WEB_PUSH_VAPID_FILE_MAX, context.temp_allocator); ok {
		if priv, pub, vok := web_push_vapid_decode(text); vok {
			web_push.vapid_priv = priv
			web_push.vapid_pub = pub
			delete(web_push.vapid_pub_b64, heap)
			web_push.vapid_pub_b64 = web_push_b64url_encode(pub[:], heap)
			web_push.has_vapid = true
		}
	}
	if text, ok := web_push_read_capped(web_push_subs_path(), WEB_PUSH_SUBS_FILE_MAX, context.temp_allocator); ok {
		list := web_push_subs_decode(text, heap)
		for s in list do append(&web_push.subs, s)
		delete(list, heap)
	}
	sync.atomic_store(&web_push.sub_count, len(web_push.subs))
	sync.atomic_store(&web_push.loaded_atomic, true)
}

// Serialized atomic save of web_push_subscriptions.json (strict lock order: save_mu -> mu -> unlock mu -> disk).
// Guarantees concurrent mutations can never overwrite a newer file with an older snapshot.
@(private = "file")
web_push_save_subs :: proc() {
	sync.guard(&web_push.save_mu)
	path := web_push_subs_path()
	if path == "" do return
	text: string
	{
		sync.guard(&web_push.mu)
		text = web_push_subs_encode(web_push.subs[:])
	}
	if !web_push_write_0600(path, transmute([]u8)text) {
		log_ln("Deckhand: cannot write", path)
	}
}

// Serialized atomic save of web_push_vapid.json (strict lock order: save_mu -> mu -> unlock mu -> disk).
@(private = "file")
web_push_save_vapid :: proc() {
	sync.guard(&web_push.save_mu)
	path := web_push_vapid_path()
	if path == "" do return
	text: string
	{
		sync.guard(&web_push.mu)
		if !web_push.has_vapid do return
		text = web_push_vapid_encode(web_push.vapid_priv, web_push.vapid_pub)
	}
	if !web_push_write_0600(path, transmute([]u8)text) {
		log_ln("Deckhand: cannot write", path)
	}
}

@(private = "file")
web_push_id_in :: proc(id: string, list: []string) -> bool {
	for x in list do if x == id do return true
	return false
}

// Removes subscriptions whose device_id is not in paired (web_push.mu held). True if any removed.
@(private = "file")
web_push_prune_unpaired_locked :: proc(paired: []string) -> bool {
	pruned := false
	for i := len(web_push.subs) - 1; i >= 0; i -= 1 {
		if web_push_id_in(web_push.subs[i].device_id, paired) do continue
		web_push_sub_free(&web_push.subs[i])
		ordered_remove(&web_push.subs, i)
		pruned = true
	}
	sync.atomic_store(&web_push.sub_count, len(web_push.subs))
	return pruned
}

// Loads persisted push state at startup (or first notice after restart) and prunes any subscriptions
// belonging to devices that are no longer paired or expired on load. Never nests web.mu and web_push.mu.
web_push_startup_load :: proc(now_unix := i64(0)) {
	now := now_unix > 0 ? now_unix : time.to_unix_seconds(time.now())
	paired := web_paired_device_ids(now, context.temp_allocator)
	pruned := false
	{
		sync.guard(&web_push.mu)
		web_push_load_locked()
		pruned = web_push_prune_unpaired_locked(paired)
	}
	if pruned do web_push_save_subs()
}

// Fast-path one-time load before checking sub_count in notify.odin.
@(private = "file")
web_push_ensure_loaded :: proc() {
	if sync.atomic_load(&web_push.loaded_atomic) do return
	web_push_startup_load()
}

// Ensures VAPID keypair exists (generating on first setup). web_push.mu held.
@(private = "file")
web_push_ensure_vapid_locked :: proc() -> (pub_b64: string, created: bool, ok: bool) {
	web_push_load_locked()
	if web_push.has_vapid {
		return strings.clone(web_push.vapid_pub_b64, context.temp_allocator), false, true
	}
	priv, pub, gok := web_push_vapid_generate()
	if !gok do return "", false, false
	heap := runtime.heap_allocator()
	web_push.vapid_priv = priv
	web_push.vapid_pub = pub
	delete(web_push.vapid_pub_b64, heap)
	web_push.vapid_pub_b64 = web_push_b64url_encode(pub[:], heap)
	web_push.has_vapid = true
	return strings.clone(web_push.vapid_pub_b64, context.temp_allocator), true, true
}

// ---- HTTP API handlers (called from web_http.odin; thread-safe) ----

// GET /api/push/config
web_push_config_for :: proc(device_id: string) -> (pub_b64: string, subscribed: bool, count: int, ok: bool) {
	created := false
	{
		sync.guard(&web_push.mu)
		pub_b64, created, ok = web_push_ensure_vapid_locked()
		if !ok do return "", false, 0, false
		for s in web_push.subs do if s.device_id == device_id do count += 1
		subscribed = count > 0
	}
	if created do web_push_save_vapid()
	return pub_b64, subscribed, count, true
}

// Parses POST /api/push/subscribe body (<= WEB_BODY_MAX).
web_push_subscribe_parse :: proc(body: string) -> (endpoint, p256dh, auth: string, ok: bool) {
	if len(body) == 0 || len(body) > WEB_BODY_MAX do return "", "", "", false
	v, err := jg.parse_string(body, .JSON, true, context.temp_allocator)
	if err != nil do return "", "", "", false
	o, is_obj := v.(json.Object)
	if !is_obj do return "", "", "", false
	endpoint, _ = o["endpoint"].(json.String)
	keys, has_keys := o["keys"].(json.Object)
	if !has_keys do return "", "", "", false
	p256dh, _ = keys["p256dh"].(json.String)
	auth, _ = keys["auth"].(json.String)
	if endpoint == "" || p256dh == "" || auth == "" do return "", "", "", false
	return endpoint, p256dh, auth, true
}

// Parses POST /api/push/unsubscribe body (<= WEB_BODY_MAX; empty body removes all for browser).
web_push_unsubscribe_parse :: proc(body: string) -> (endpoint: string, ok: bool) {
	trimmed := strings.trim_space(body)
	if trimmed == "" do return "", true
	if len(body) > WEB_BODY_MAX do return "", false
	v, err := jg.parse_string(body, .JSON, true, context.temp_allocator)
	if err != nil do return "", false
	o, is_obj := v.(json.Object)
	if !is_obj do return "", false
	if raw, exists := o["endpoint"]; exists {
		ep, is_str := raw.(json.String)
		if !is_str do return "", false
		return ep, true
	}
	return "", true
}

// POST /api/push/subscribe: validates endpoint & keys, stores bound to device_id
// (deduped by endpoint, per-device cap WEB_PUSH_PER_DEVICE_MAX, global cap WEB_PUSH_SUBS_MAX).
// Closes TOCTOU revoke race without nesting locks by verifying web_device_is_paired before and after.
web_push_subscribe :: proc(device_id, body: string, now_unix: i64) -> (status: int, err_msg: string, count: int) {
	if device_id == "" || !web_device_is_paired(device_id, now_unix) do return 401, "not paired", 0
	endpoint, p256_s, auth_s, pok := web_push_subscribe_parse(body)
	if !pok do return 400, "invalid subscription payload", 0
	if _, eok := web_push_endpoint_origin(endpoint, context.temp_allocator); !eok {
		return 400, "push endpoint must be a public HTTPS URL", 0
	}
	p256, auth, kok := web_push_validate_keys(p256_s, auth_s)
	if !kok do return 400, "invalid push encryption keys", 0

	vapid_created := false
	{
		sync.guard(&web_push.mu)
		_, vapid_created, _ = web_push_ensure_vapid_locked()
		heap := runtime.heap_allocator()
		updated := false
		for &s in web_push.subs {
			if s.endpoint == endpoint {
				if s.device_id != device_id {
					dev_n := 0
					for o in web_push.subs do if o.device_id == device_id do dev_n += 1
					if dev_n >= WEB_PUSH_PER_DEVICE_MAX {
						return 400, "too many push subscriptions for this browser (limit 4)", 0
					}
					delete(s.device_id, heap)
					s.device_id = strings.clone(device_id, heap)
				}
				s.p256dh = p256
				s.auth = auth
				s.created = now_unix
				updated = true
				break
			}
		}
		if !updated {
			dev_n := 0
			for s in web_push.subs do if s.device_id == device_id do dev_n += 1
			if dev_n >= WEB_PUSH_PER_DEVICE_MAX {
				return 400, "too many push subscriptions for this browser (limit 4)", 0
			}
			if len(web_push.subs) >= WEB_PUSH_SUBS_MAX {
				return 400, "too many push subscriptions (limit 16)", 0
			}
			append(&web_push.subs, Web_Push_Sub{
				device_id = strings.clone(device_id, heap),
				endpoint  = strings.clone(endpoint, heap),
				p256dh    = p256,
				auth      = auth,
				created   = now_unix,
			})
		}
		sync.atomic_store(&web_push.sub_count, len(web_push.subs))
		for s in web_push.subs do if s.device_id == device_id do count += 1
	}
	if vapid_created do web_push_save_vapid()
	web_push_save_subs()

	// Recheck pairing after storing (without holding web_push.mu) to close the revoke TOCTOU window.
	if !web_device_is_paired(device_id, now_unix) {
		web_push_revoke_device(device_id)
		return 401, "not paired", 0
	}
	return 200, "", count
}

// POST /api/push/unsubscribe: removes matching endpoint (or all if empty) owned by device_id.
web_push_unsubscribe :: proc(device_id, body: string) -> (status: int, err_msg: string, removed, remaining: int) {
	if device_id == "" do return 401, "not paired", 0, 0
	endpoint, ok := web_push_unsubscribe_parse(body)
	if !ok do return 400, "invalid unsubscribe payload", 0, 0

	{
		sync.guard(&web_push.mu)
		web_push_load_locked()
		for i := len(web_push.subs) - 1; i >= 0; i -= 1 {
			s := &web_push.subs[i]
			if s.device_id != device_id do continue
			if endpoint != "" && s.endpoint != endpoint do continue
			web_push_sub_free(s)
			ordered_remove(&web_push.subs, i)
			removed += 1
		}
		sync.atomic_store(&web_push.sub_count, len(web_push.subs))
		for s in web_push.subs do if s.device_id == device_id do remaining += 1
	}
	if removed > 0 do web_push_save_subs()
	return 200, "", removed, remaining
}

// Removes all push subscriptions owned by a revoked/unpaired/expired browser (called from web.odin).
web_push_revoke_device :: proc(device_id: string) -> (removed: int) {
	if device_id == "" do return 0
	{
		sync.guard(&web_push.mu)
		web_push_load_locked()
		for i := len(web_push.subs) - 1; i >= 0; i -= 1 {
			if web_push.subs[i].device_id != device_id do continue
			web_push_sub_free(&web_push.subs[i])
			ordered_remove(&web_push.subs, i)
			removed += 1
		}
		sync.atomic_store(&web_push.sub_count, len(web_push.subs))
	}
	if removed > 0 do web_push_save_subs()
	return removed
}

// Removes a dead subscription endpoint (HTTP 404 or 410 Gone from push service).
@(private = "file")
web_push_prune_endpoint :: proc(endpoint: string) -> bool {
	if endpoint == "" do return false
	removed := false
	{
		sync.guard(&web_push.mu)
		web_push_load_locked()
		for i := len(web_push.subs) - 1; i >= 0; i -= 1 {
			if web_push.subs[i].endpoint != endpoint do continue
			web_push_sub_free(&web_push.subs[i])
			ordered_remove(&web_push.subs, i)
			removed = true
		}
		sync.atomic_store(&web_push.sub_count, len(web_push.subs))
	}
	if removed do web_push_save_subs()
	return removed
}

// ---- payload builder & notification hook ----

web_push_payload_json :: proc(title, body, tag, url: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(context.temp_allocator)
	strings.write_string(&b, `{"title":`)
	json_quote(&b, cut_utf8(one_line(title != "" ? title : "Deckhand", context.temp_allocator), NOTICE_TEXT_MAX))
	strings.write_string(&b, `,"body":`)
	json_quote(&b, cut_utf8(one_line(body, context.temp_allocator), WEB_PUSH_BODY_TRUNC_MAX))
	strings.write_string(&b, `,"tag":`)
	json_quote(&b, tag != "" ? tag : "deckhand")
	strings.write_string(&b, `,"url":`)
	json_quote(&b, strings.has_prefix(url, "/") ? url : "/#deck")
	strings.write_byte(&b, '}')
	return strings.clone(strings.to_string(b), allocator)
}

// HTTP route handler for /api/push/* (reuses paired browser cookie + X-Deckhand-Key + Origin CSRF gate).
web_push_http_handle :: proc(req: Http_Request, body: string, now: i64) -> (status: int, reply: string, handled: bool) {
	path := http_path(req.target)
	switch path {
	case "/api/push/config":
		if req.method != "GET" do return 405, "", true
	case "/api/push/subscribe", "/api/push/unsubscribe", "/api/push/test":
		if req.method != "POST" do return 405, "", true
		if !web_origin_ok(req.origin, req.host) {
			return 403, `{"error":"wrong origin"}`, true
		}
	case:
		return 0, "", false
	}

	tok := web_cookie_value(req.cookie)
	id, _, ok := web_token_device(tok, now)
	if !ok {
		return 401, `{"error":"not paired"}`, true
	}
	if !web_key_ok(id, req.key) {
		return 403, `{"error":"not this browser's key"}`, true
	}

	switch path {
	case "/api/push/config":
		pub_b64, subscribed, count, cok := web_push_config_for(id)
		if !cok do return 500, `{"error":"push keys unavailable"}`, true
		return 200, fmt.tprintf(`{{"vapid_public_key":"%s","subscribed":%v,"count":%d}}`, pub_b64, subscribed, count), true
	case "/api/push/subscribe":
		st, emsg, count := web_push_subscribe(id, body, now)
		if st != 200 {
			b := strings.builder_make(context.temp_allocator)
			strings.write_string(&b, `{"error":`)
			json_quote(&b, emsg)
			strings.write_byte(&b, '}')
			return st, strings.to_string(b), true
		}
		return 200, fmt.tprintf(`{{"ok":true,"subscribed":true,"count":%d}}`, count), true
	case "/api/push/unsubscribe":
		st, emsg, removed, remaining := web_push_unsubscribe(id, body)
		if st != 200 {
			b := strings.builder_make(context.temp_allocator)
			strings.write_string(&b, `{"error":`)
			json_quote(&b, emsg)
			strings.write_byte(&b, '}')
			return st, strings.to_string(b), true
		}
		return 200, fmt.tprintf(`{{"ok":true,"removed":%d,"subscribed":%v,"count":%d}}`, removed, remaining > 0, remaining), true
	case "/api/push/test":
		st, emsg, queued := web_push_send_test(id, now)
		if st != 200 {
			b := strings.builder_make(context.temp_allocator)
			strings.write_string(&b, `{"ok":false,"error":`)
			json_quote(&b, emsg)
			strings.write_byte(&b, '}')
			return st, strings.to_string(b), true
		}
		return 200, fmt.tprintf(`{{"ok":true,"queued":%d,"status":"queued"}}`, queued), true
	}
	return 0, "", false
}

// POST /api/push/test: enqueues a single test push for device_id's subscription(s).
web_push_send_test :: proc(device_id: string, now_unix := i64(0)) -> (status: int, err_msg: string, queued: int) {
	if device_id == "" do return 401, "not paired", 0
	payload := web_push_payload_json("Deckhand", "Push notifications are active", "deckhand-test", "/#deck", context.temp_allocator)
	queued = web_push_enqueue_payload(payload, device_id, now_unix)
	if queued == 0 do return 400, "no push subscription for this browser", 0
	return 200, "", queued
}

// Hook called from notify.odin when a non-repeated notice is emitted.
// Non-blocking: skips when web_access is off, ensures saved subscriptions are loaded once after
// restart, uses a lock-free atomic fast-path when no browser is subscribed, respects notification
// prefs, and enqueues onto the bounded background worker queue.
web_push_notify_notice :: proc(n: Notice) {
	if !state.settings.web_access do return
	web_push_ensure_loaded()
	if sync.atomic_load(&web_push.sub_count) <= 0 do return
	if n.kind == .Job_Finished do return
	g := notice_group(n.kind)
	w := bell_os_when(state.settings, g)
	if w == .Never do return
	if w == .Background && window_attached() && window_is_active() do return

	title := n.place != "" ? fmt.tprintf("%s · %s", n.place, n.title) : n.title
	if title == "" do title = "Deckhand"
	_, item_title := notice_notify_meta(n, w == .Always)
	body: string
	switch {
	case item_title != "":
		body = fmt.tprintf("Waiting for you: %s", item_title)
	case n.summary != "" && (n.job_id != "" || n.kind == .Job_Needs_You || n.kind == .Job_Failed):
		body = fmt.tprintf("%s — %s", notice_label(n), n.summary)
	case:
		body = notice_label(n)
	}

	tag, url: string
	switch {
	case n.session != 0:
		tag = fmt.tprintf("deckhand-s-%d", n.session)
		url = fmt.tprintf("/#s/%d", n.session)
	case n.job_id != "" || n.kind == .Job_Finished || n.kind == .Job_Needs_You || n.kind == .Job_Failed:
		tag = "deckhand-jobs"
		url = "/#jobs"
	case:
		tag = "deckhand-deck"
		url = "/#deck"
	}

	payload := web_push_payload_json(title, body, tag, url, context.temp_allocator)
	web_push_enqueue_payload(payload)
}

// Enqueues payload for all live paired subscriptions (only_device == "") or only one paired browser's
// subscriptions. Snapshots live paired device IDs outside web_push.mu and prunes any unpaired orphans.
@(private = "file")
web_push_enqueue_payload :: proc(payload: string, only_device := "", now_unix := i64(0)) -> (queued: int) {
	now := now_unix > 0 ? now_unix : time.to_unix_seconds(time.now())
	paired := web_paired_device_ids(now, context.temp_allocator)
	vapid_created := false
	pruned := false
	{
		sync.guard(&web_push.mu)
		web_push_load_locked()
		pruned = web_push_prune_unpaired_locked(paired)
		if len(web_push.subs) == 0 || web_push.stopping {
			// Skip enqueueing; still persist any pruned orphans outside lock below.
		} else {
			if !web_push.has_vapid {
				ok: bool
				_, vapid_created, ok = web_push_ensure_vapid_locked()
				if !ok do return 0
			}
			heap := runtime.heap_allocator()
			if web_push.queue == nil do web_push.queue = make([dynamic]Web_Push_Job, heap)
			for s in web_push.subs {
				if only_device != "" && s.device_id != only_device do continue
				if len(web_push.queue) >= WEB_PUSH_QUEUE_MAX {
					web_push_job_free(&web_push.queue[0])
					ordered_remove(&web_push.queue, 0)
				}
				append(&web_push.queue, Web_Push_Job{
					endpoint = strings.clone(s.endpoint, heap),
					p256dh   = s.p256dh,
					auth     = s.auth,
					payload  = strings.clone(payload, heap),
				})
				queued += 1
			}
			if queued > 0 {
				if !web_push.worker_running {
					web_push.worker_running = true
					web_push.worker = thread.create_and_start(web_push_worker_loop)
					if web_push.worker == nil {
						web_push.worker_running = false
					}
				}
				sync.cond_signal(&web_push.cond)
			}
		}
	}
	if vapid_created do web_push_save_vapid()
	if pruned do web_push_save_subs()
	return queued
}

// ---- background delivery worker ----

@(private = "file")
web_push_worker_loop :: proc() {
	context.allocator = runtime.heap_allocator()
	for {
		job: Web_Push_Job
		vapid_priv: [32]u8
		vapid_pub: [65]u8
		has_vapid: bool
		{
			sync.guard(&web_push.mu)
			for len(web_push.queue) == 0 && !web_push.stopping {
				sync.cond_wait(&web_push.cond, &web_push.mu)
			}
			if web_push.stopping {
				return
			}
			job = web_push.queue[0]
			ordered_remove(&web_push.queue, 0)
			web_push.in_flight = true
			has_vapid = web_push.has_vapid
			vapid_priv = web_push.vapid_priv
			vapid_pub = web_push.vapid_pub
		}
		if has_vapid {
			status, _ := web_push_deliver_one(job, vapid_priv, vapid_pub)
			if status == 404 || status == 410 {
				web_push_prune_endpoint(job.endpoint)
			}
		}
		{
			sync.guard(&web_push.mu)
			web_push.in_flight = false
		}
		crypto.zero_explicit(&vapid_priv, len(vapid_priv))
		web_push_job_free(&job)
		free_all(context.temp_allocator)
	}
}

@(private = "file")
web_push_deliver_one :: proc(job: Web_Push_Job, vapid_priv: [32]u8, vapid_pub: [65]u8) -> (status: int, ok: bool) {
	now := time.to_unix_seconds(time.now())
	auth_hdr, aok := web_push_vapid_auth(job.endpoint, now, vapid_priv, vapid_pub, context.temp_allocator)
	if !aok do return 0, false
	encrypted, eok := web_push_encrypt_aes128gcm(job.p256dh, job.auth, transmute([]u8)job.payload, context.temp_allocator)
	if !eok do return 0, false

	when TEST_HOOKS {
		if web_push_test_sender != nil {
			return web_push_test_sender(job.endpoint, auth_hdr, encrypted)
		}
	}
	when ODIN_TEST {
		return 0, false
	}
	if autotest_active {
		return 0, false
	}
	return web_push_curl_send(job.endpoint, auth_hdr, encrypted)
}

// Builds the hardened /usr/bin/curl argv for Web Push delivery (temp allocator).
web_push_curl_argv :: proc(body_path: string, allocator := context.temp_allocator) -> []string {
	args := make([dynamic]string, 0, 20, allocator)
	append(&args,
		"/usr/bin/curl",
		"-q",
		"--silent",
		"--show-error",
		"--globoff",
		"--proto", "=https",
		"--proto-redir", "=https",
		"--max-redirs", "0",
		"--connect-timeout", "10",
		"--max-time", "15",
		"--request", "POST",
		"--config", "-",
		"--data-binary", fmt.aprintf("@%s", body_path, allocator = allocator),
		"--output", "/dev/null",
		"--write-out", "%{http_code}",
	)
	return args[:]
}

// Sends encrypted Web Push body via /usr/bin/curl.
// Passes URL and Authorization/TTL/Content-Encoding headers via stdin (`--config -`) so VAPID JWTs
// never appear in ps argv or on disk; encrypted ciphertext goes via a 0600 temp file unlinked on return.
@(private = "file")
web_push_curl_send :: proc(endpoint, auth_header: string, encrypted_body: []u8) -> (status: int, ok: bool) {
	if _, eok := web_push_endpoint_origin(endpoint, context.temp_allocator); !eok do return 0, false
	// Reject any header control/quote characters before formatting curl config.
	for ch in transmute([]u8)auth_header {
		if ch < 0x20 || ch >= 0x7f || ch == '"' || ch == '\\' do return 0, false
	}

	dir := os.get_env("TMPDIR", context.temp_allocator)
	if dir == "" do dir = "/tmp"
	dir = strings.trim_right(dir, "/")
	rnd: [12]u8
	crypto.rand_bytes(rnd[:])
	body_path, _ := filepath.join({dir, fmt.tprintf("deckhand-push-%s.bin", string(hex.encode(rnd[:], context.temp_allocator)))}, context.temp_allocator)
	cbody := strings.clone_to_cstring(body_path, context.temp_allocator)
	fd := posix.open(cbody, {.WRONLY, .CREAT, .EXCL, .NOFOLLOW, .CLOEXEC}, {.IRUSR, .IWUSR})
	if fd < 0 do return 0, false
	defer posix.unlink(cbody)
	wrote := web_push_write_all(fd, encrypted_body)
	posix.close(fd)
	if !wrote do return 0, false

	cfg := fmt.tprintf(
		"url = \"%s\"\nheader = \"Authorization: %s\"\nheader = \"TTL: 300\"\nheader = \"Content-Encoding: aes128gcm\"\nheader = \"Content-Type: application/octet-stream\"\n",
		endpoint,
		auth_header,
	)
	argv := web_push_curl_argv(body_path, context.temp_allocator)
	out, st := run_group(argv, 20 * time.Second, input = cfg, cap = 64, merge_stderr = false, stop = &web_push.stop_flag)
	if st != .Ok && out == "" do return 0, false
	code, cok := strconv.parse_int(strings.trim_space(out), 10)
	if !cok do return 0, false
	return code, code >= 200 && code < 300
}

// Joins the background delivery worker cleanly on core shutdown (called from web_stop).
// Sets stop_flag first so any in-flight curl child is cancelled promptly instead of blocking quit.
web_push_stop :: proc() {
	sync.atomic_store(&web_push.stop_flag, true)
	w: ^thread.Thread
	{
		sync.guard(&web_push.mu)
		web_push.stopping = true
		sync.cond_broadcast(&web_push.cond)
		w = web_push.worker
		web_push.worker = nil
	}
	if w != nil {
		thread.join(w)
		thread.destroy(w)
	}
	{
		sync.guard(&web_push.mu)
		for &j in web_push.queue do web_push_job_free(&j)
		clear(&web_push.queue)
		web_push.worker_running = false
		web_push.stopping = false
	}
	sync.atomic_store(&web_push.stop_flag, false)
}

when TEST_HOOKS {
	web_push_reset_for_test :: proc() {
		web_push_stop()
		web_push_test_sender = nil
		sync.guard(&web_push.mu)
		heap := runtime.heap_allocator()
		for &s in web_push.subs do web_push_sub_free(&s)
		clear(&web_push.subs)
		sync.atomic_store(&web_push.sub_count, 0)
		crypto.zero_explicit(&web_push.vapid_priv, len(web_push.vapid_priv))
		web_push.vapid_pub = {}
		delete(web_push.vapid_pub_b64, heap)
		web_push.vapid_pub_b64 = ""
		web_push.has_vapid = false
		web_push.loaded = true
		sync.atomic_store(&web_push.loaded_atomic, true)
	}

	web_push_reload_for_test :: proc() {
		web_push_stop()
		sync.guard(&web_push.mu)
		heap := runtime.heap_allocator()
		for &s in web_push.subs do web_push_sub_free(&s)
		clear(&web_push.subs)
		sync.atomic_store(&web_push.sub_count, 0)
		crypto.zero_explicit(&web_push.vapid_priv, len(web_push.vapid_priv))
		web_push.vapid_pub = {}
		delete(web_push.vapid_pub_b64, heap)
		web_push.vapid_pub_b64 = ""
		web_push.has_vapid = false
		web_push.loaded = false
		sync.atomic_store(&web_push.loaded_atomic, false)
	}

	web_push_sub_count_for_test :: proc() -> int {
		sync.guard(&web_push.mu)
		return len(web_push.subs)
	}

	// Waits up to timeout for the delivery queue and any in-flight send to drain (tests).
	web_push_wait_idle_for_test :: proc(timeout := 2 * time.Second) -> bool {
		deadline := time.tick_add(time.tick_now(), timeout)
		for {
			idle := false
			{
				sync.guard(&web_push.mu)
				idle = len(web_push.queue) == 0 && !web_push.in_flight
			}
			if idle do return true
			if time.tick_diff(time.tick_now(), deadline) <= 0 do return false
			time.sleep(5 * time.Millisecond)
		}
	}
}
