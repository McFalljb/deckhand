package core

// The typed JSON store (json_store.odin) and each file on it: today's bytes read and written back
// unchanged, one bad entry skipped, an unreadable file kept, invalid UTF-8 written as U+FFFD.

import "base:runtime"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:testing"
import "core:time"

@(private = "file")
js_put :: proc(path, text: string) {_ = os.write_entire_file(path, transmute([]u8)text)}

@(private = "file")
js_get :: proc(path: string) -> string {
	b, _ := os.read_entire_file(path, context.temp_allocator)
	return string(b)
}

// The files beside path named <base>.unreadable-*, and what the last holds; removed, so the next
// call sees only the ones made after this.
@(private = "file")
js_aside :: proc(path: string) -> (n: int, text: string) {
	dir, base := filepath.split(path)
	f, err := os.open(dir)
	if err != nil do return
	defer os.close(f)
	infos, _ := os.read_dir(f, -1, context.temp_allocator)
	for fi in infos do if strings.has_prefix(fi.name, strings.concatenate({base, ".unreadable-"}, context.temp_allocator)) {
		n += 1
		text = js_get(fi.fullpath)
		os.remove(fi.fullpath)
	}
	return
}

// FIXTURE as json.marshal writes it: ✓ (U+2713) escaped.
@(private = "file")
js_escaped :: proc(s: string) -> string {
	out, _ := strings.replace_all(s, "✓", `\u2713`, context.temp_allocator)
	return out
}

@(private = "file")
js_update_path :: proc() -> string {return fmt.tprintf("%s/%s", update_data_dir(), UPDATE_FILE)}

@(test)
json_store_unreadable_kept_and_bad_utf8 :: proc(t: ^testing.T) {
	path := fmt.tprintf("%s/x.json", tk_dir(t, "js"))
	F :: struct {
		n:    int,
		name: string,
	}
	f := F{n = 7}
	testing.expect_value(t, json_store_load(path, &f, 1024, allocator = context.temp_allocator), Json_Load.Missing)
	testing.expect_value(t, f.n, 7) // absent: kept
	for bad in ([]string{"", "{", `{"name":"z","n":"x"}`, "[1]", strings.repeat(" ", 2000, context.temp_allocator)}) {
		js_put(path, bad)
		f = {n = 7}
		testing.expect_value(t, json_store_load(path, &f, 1024, allocator = context.temp_allocator), Json_Load.Unreadable)
		testing.expect_value(t, f, F{n = 7})
		testing.expect_value(t, js_get(path), bad) // reading never moves it
		testing.expect_value(t, json_store_save(path, F{1, "a\xffb\\x41"}), "")
		n, kept := js_aside(path)
		testing.expectf(t, n == 1 && kept == bad, "%q kept aside: %d %q", bad, n, kept)
		testing.expect_value(t, js_get(path), `{"n":1,"name":"a\ufffdb\\x41"}` + "\n")
		testing.expect_value(t, json_store_load(path, &f, 1024, allocator = context.temp_allocator), Json_Load.Ok)
		testing.expect_value(t, f, F{1, "a\ufffdb\\x41"})
		testing.expect_value(t, json_store_save(path, F{2, ""}), "")
		n, _ = js_aside(path)
		testing.expect_value(t, n, 0) // a good file is written over
		for fi in os.read_all_directory_by_path(filepath.dir(path), context.temp_allocator) or_else nil do if fi.name != "x.json" do os.remove(fi.fullpath)
	}
	// a link is not followed with nofollow
	other := fmt.tprintf("%s.real", path)
	js_put(other, `{"n":3}`)
	os.remove(path)
	testing.expect(t, os.symlink(other, path) == nil)
	testing.expect_value(t, json_store_load(path, &f, 1024, nofollow = true, allocator = context.temp_allocator), Json_Load.Unreadable)
	testing.expect_value(t, json_store_save(path, F{4, ""}), "")
	testing.expect_value(t, js_get(other), `{"n":3}`)
}

@(test)
json_store_machines :: proc(t: ^testing.T) {
	dir := tk_dir(t, "jsm")
	path := fmt.tprintf("%s/%s", dir, MACHINES_FILE)
	FIXTURE :: `{"next":5,"machines":[{"no":1,"name":"NUC \"lab\" ✓","target":"me@nuc","os":"linux","arch":"amd64","core_path":"~/.local/share/deckhand/core/current/deckhand-core-serve"},{"no":3,"name":"mini","target":"mini","os":"","arch":"","core_path":"","via":"build/deckhand-core-serve connect"}]}` + "\n"
	js_put(path, FIXTURE)
	list, next, ok := machines_read(path, context.temp_allocator)
	testing.expect(t, ok && next == 5 && len(list) == 2)
	testing.expect_value(t, machines_write(path, list[:], next), "")
	testing.expect_value(t, js_get(path), js_escaped(FIXTURE))
	list, next, ok = machines_read(path, context.temp_allocator)
	testing.expect(t, ok && len(list) == 2 && list[0].name == "NUC \"lab\" ✓")
	// bad entries (a wrong type, a number out of range): the rest load, and the next save keeps a
	// copy of the file as it was (once)
	BAD :: `{"next":2,"machines":[{"no":1,"name":5},{"no":9999999},{"no":4,"name":"b"},7]}`
	js_put(path, BAD)
	list, next, ok = machines_read(path, context.temp_allocator)
	testing.expect(t, ok && len(list) == 1 && list[0].name == "b" && next == 5)
	testing.expect_value(t, machines_write(path, list[:], next), "")
	n, kept := js_aside(path)
	testing.expect(t, n == 1 && kept == BAD)
	list, next, ok = machines_read(path, context.temp_allocator)
	testing.expect(t, ok && len(list) == 1 && list[0].name == "b" && next == 5, "the good entry saved")
	testing.expect_value(t, machines_write(path, list[:], next), "")
	n, _ = js_aside(path)
	testing.expect_value(t, n, 0)
	// unreadable: kept, not written over
	js_put(path, `{"next":"x","machines":[]}`)
	list, next, ok = machines_read(path, context.temp_allocator)
	testing.expect(t, !ok && len(list) == 0 && next == 1)
	testing.expect_value(t, machines_write(path, {{no = 1, name = "a\xff"}}, 2), "")
	n, kept = js_aside(path)
	testing.expect(t, n == 1 && kept == `{"next":"x","machines":[]}`)
	list, _, ok = machines_read(path, context.temp_allocator)
	testing.expect(t, ok && len(list) == 1 && list[0].name == "a\ufffd")
}

when TEST_HOOKS { // web_reset_for_test and the like
	@(test)
	json_store_web_devices :: proc(t: ^testing.T) {
		H :: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
		K :: "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100"
		FIXTURE :: `{"v":1,"devices":[{"id":"0123456789ab","name":"iPhone","hash":"` + H + `","key":"` + K + `","paired":1765000000,"last_seen":1765000100}]}` + "\n"
		list := web_devices_decode(FIXTURE, context.temp_allocator)
		testing.expect_value(t, len(list), 1)
		testing.expect_value(t, web_devices_encode(list), FIXTURE)
		bad := `{"v":1,"devices":[{"id":"0123456789ab","name":"a","hash":"` + H + `","key":"` + K + `","paired":"x"},{"id":"ba9876543210","name":"b","hash":"` + H + `","key":"` + K + `","paired":1}]}`
		list = web_devices_decode(bad, context.temp_allocator)
		testing.expect(t, len(list) == 1 && list[0].name == "b")
		// unreadable: kept when a pairing saves the file
		context.allocator = runtime.heap_allocator()
		saved_home := home_root
		home_root = tk_dir(t, "jsw")
		web_reset_for_test()
		defer {
			web_reset_for_test()
			home_root = saved_home
		}
		js_put(web_devices_path(), "{oops")
		web_reload_for_test()
		now := time.to_unix_seconds(time.now())
		code, _ := web_code_open(now)
		_, tok, _ := web_pair_try(code, "Phone \xff", now)
		testing.expect(t, tok != "")
		web_tick()
		n, kept := js_aside(web_devices_path())
		testing.expect(t, n == 1 && kept == "{oops")
		web_reload_for_test()
		id, name, ok := web_token_device(tok, now)
		testing.expect(t, ok && id != "", "the new file loads back")
		testing.expect_value(t, name, text_clean("Phone \xff", WEB_NAME_MAX))
		// a bad device: the rest load, and the save after a pairing keeps a copy of the file
		bad_file := fmt.tprintf(`{{"v":1,"devices":[{{"id":"0123456789ab","name":"a","hash":"%s","key":"%s","paired":"x"}},{{"id":"ba9876543210","name":"b","hash":"%s","key":"%s","paired":%d,"last_seen":%d}}]}}`, H, K, H, K, now, now)
		js_put(web_devices_path(), bad_file)
		web_reload_for_test()
		code, _ = web_code_open(now)
		_, tok, _ = web_pair_try(code, "Pad", now)
		testing.expect(t, tok != "")
		web_tick()
		n, kept = js_aside(web_devices_path())
		testing.expect(t, n == 1 && kept == bad_file)
		web_reload_for_test()
		_, _, ok = web_token_device(tok, now)
		testing.expect(t, ok, "the new device saved")
		testing.expect_value(t, web_device_count_for_test(), 2)
		testing.expect(t, strings.contains(js_get(web_devices_path()), `"id":"ba9876543210"`), "the good device saved")
	}

	@(test)
	json_store_web_push :: proc(t: ^testing.T) {
		priv, pub, gok := web_push_vapid_generate()
		testing.expect(t, gok)
		VAPID :: `{{"v":1,"private_key":"%s","public_key":"%s"}}` + "\n" // web_push_vapid_encode's before json_store
		vfix := fmt.tprintf(VAPID, web_push_b64url_encode(priv[:]), web_push_b64url_encode(pub[:]))
		p2, u2, vok := web_push_vapid_decode(vfix)
		testing.expect(t, vok && p2 == priv && u2 == pub)
		testing.expect_value(t, web_push_vapid_encode(p2, u2), vfix)
		auth := [16]u8{1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16}
		SUB :: `{{"device_id":"%s","endpoint":"%s","p256dh":"%s","auth":"%s","created":%d}}`
		sub :: proc(id, ep: string, pub: [65]u8, auth: [16]u8, created: i64) -> string {
			pub, auth := pub, auth
			return fmt.tprintf(SUB, id, ep, web_push_b64url_encode(pub[:]), web_push_b64url_encode(auth[:]), created)
		}
		sfix := fmt.tprintf(`{{"v":1,"subscriptions":[%s,%s]}}` + "\n", sub("0123456789ab", "https://web.push.apple.com/a", pub, auth, 1765000000), sub("ba9876543210", "https://fcm.googleapis.com/fcm/send/b", pub, auth, 1765000001))
		subs := web_push_subs_decode(sfix, context.temp_allocator)
		testing.expect_value(t, len(subs), 2)
		testing.expect_value(t, web_push_subs_encode(subs), sfix)
		bad := fmt.tprintf(`{{"v":1,"subscriptions":[{{"device_id":5}},%s]}}`, sub("ba9876543210", "https://fcm.googleapis.com/fcm/send/b", pub, auth, 1))
		testing.expect_value(t, len(web_push_subs_decode(bad, context.temp_allocator)), 1)
		// unreadable files: kept when the key is made and a subscription saved
		context.allocator = runtime.heap_allocator()
		saved_home := home_root
		home_root = tk_dir(t, "jsp")
		web_reset_for_test()
		web_push_reload_for_test()
		defer {
			web_push_reset_for_test()
			web_reset_for_test()
			home_root = saved_home
		}
		js_put(web_push_vapid_path(), `{"v":1,"private_key":7}`)
		js_put(web_push_subs_path(), `{"v":1,"subscriptions":{}}`)
		now := time.to_unix_seconds(time.now())
		code, _ := web_code_open(now)
		_, tok, _ := web_pair_try(code, "Phone", now)
		dev, _, _ := web_token_device(tok, now)
		_, _, _, cok := web_push_config_for(dev)
		testing.expect(t, cok)
		body := fmt.tprintf(`{{"endpoint":"https://web.push.apple.com/c","keys":{{"p256dh":"%s","auth":"%s"}}}}`, web_push_b64url_encode(pub[:]), web_push_b64url_encode(auth[:]))
		st, _, _ := web_push_subscribe(dev, body, now)
		testing.expect_value(t, st, 200)
		n, kept := js_aside(web_push_vapid_path())
		testing.expect(t, n == 1 && kept == `{"v":1,"private_key":7}`)
		n, kept = js_aside(web_push_subs_path())
		testing.expect(t, n == 1 && kept == `{"v":1,"subscriptions":{}}`)
		web_push_reload_for_test()
		web_push_startup_load(now)
		testing.expect_value(t, web_push_sub_count_for_test(), 1)
		// a bad subscription: the rest load, and the next save keeps a copy of the file
		bad_file := fmt.tprintf(`{{"v":1,"subscriptions":[{{"device_id":5}},%s]}}`, sub(dev, "https://web.push.apple.com/c", pub, auth, now))
		js_put(web_push_subs_path(), bad_file)
		web_push_reload_for_test()
		web_push_startup_load(now)
		testing.expect_value(t, web_push_sub_count_for_test(), 1)
		body = fmt.tprintf(`{{"endpoint":"https://web.push.apple.com/d","keys":{{"p256dh":"%s","auth":"%s"}}}}`, web_push_b64url_encode(pub[:]), web_push_b64url_encode(auth[:]))
		st, _, _ = web_push_subscribe(dev, body, now)
		testing.expect_value(t, st, 200)
		n, kept = js_aside(web_push_subs_path())
		testing.expect(t, n == 1 && kept == bad_file)
		disk := web_push_subs_decode(js_get(web_push_subs_path()), context.temp_allocator)
		testing.expect(t, len(disk) == 2 && disk[0].endpoint == "https://web.push.apple.com/c" && disk[1].endpoint == "https://web.push.apple.com/d")
	}
}

@(test)
json_store_update :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home, saved := home_root, upd
	home_root = tk_dir(t, "jsu")
	upd = {}
	defer {
		home_root = saved_home
		upd = saved
	}
	FIXTURE :: `{"checks":false,"last_ok":1765000000,"last_try":1765000100,"skip":"0.1.2","backup":"/Applications/Deckhand ✓.app","backup_for":"0.1.1","backup_starts":2,"staged":""}` + "\n"
	js_put(js_update_path(), FIXTURE)
	update_load()
	testing.expect(t, upd.checks_off && upd.last_ok == 1765000000 && upd.skipped == "0.1.2" && upd.backup_starts == 2)
	update_save()
	testing.expect_value(t, js_get(js_update_path()), js_escaped(FIXTURE))
	// null: as if absent (checks stay on)
	upd = {}
	js_put(js_update_path(), `{"checks":null,"skip":"0.1.3"}`)
	update_load()
	testing.expect(t, !upd.checks_off && upd.skipped == "0.1.3")
	// unreadable: defaults (checks on), kept when saved
	upd = {}
	js_put(js_update_path(), `{"checks":"no"}`)
	update_load()
	testing.expect(t, !upd.checks_off && upd.skipped == "")
	upd.backup = "/x\xff"
	update_save()
	n, kept := js_aside(js_update_path())
	testing.expect(t, n == 1 && kept == `{"checks":"no"}`)
	upd = {}
	update_load()
	testing.expect_value(t, upd.backup, "/x\ufffd")
}

@(test)
json_store_claude_hints :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	saved_home := home_root
	home_root = tk_dir(t, "jsh")
	defer {
		claude_status_reset()
		home_root = saved_home
	}
	path := fmt.tprintf("%s/%s", update_data_dir(), CLAUDE_HINTS_FILE)
	tab := Tab{id = 1 << 41, kind = Claude_Tab{harness = .Claude}, status = .Running}
	tab.reload.version = "2.1.250" // older than CLAUDE_MIN_VERSION
	FIXTURE :: `{"version_dismissed":"2.1.250"}` + "\n"
	js_put(path, FIXTURE)
	claude_status_reset()
	testing.expect_value(t, claude_status_message(&tab), "") // dismissed, as read
	claude_status_dismiss(&tab)
	testing.expect_value(t, js_get(path), FIXTURE)
	// unreadable: shown, and kept when the dismissal saves
	js_put(path, `{"version_dismissed":1}`)
	claude_status_reset()
	testing.expect(t, claude_status_message(&tab) != "")
	claude_status_dismiss(&tab)
	n, kept := js_aside(path)
	testing.expect(t, n == 1 && kept == `{"version_dismissed":1}`)
	testing.expect_value(t, js_get(path), FIXTURE)
}

// Leftover temp files of a crashed save (<name>.tmp-<16 hex>) go at the load; nothing else does.
@(test)
json_store_temp_litter_swept :: proc(t: ^testing.T) {
	dir := tk_dir(t, "jst")
	path := fmt.tprintf("%s/%s", dir, MACHINES_FILE)
	js_put(path, `{"next":1,"machines":[]}`)
	gone := fmt.tprintf("%s.tmp-0123456789abcdef", path)
	fresh := fmt.tprintf("%s.tmp-fedcba9876543210", path) // another process's save, still running
	kept := []string{fresh, fmt.tprintf("%s.tmp-0123456789abcde", path), fmt.tprintf("%s.tmp-0123456789abcdefa", path), fmt.tprintf("%s.tmp-0123456789abcdeg", path), fmt.tprintf("%s.new", path), fmt.tprintf("%s/other.json.tmp-0123456789abcdef", dir)}
	js_put(gone, "partial")
	for k in kept do js_put(k, "x")
	old := time.time_add(time.now(), -61 * time.Second)
	for p in ([]string{gone, kept[1], kept[2], kept[3], kept[4], kept[5]}) do os.change_times(p, old, old)
	_, _, ok := machines_read(path, context.temp_allocator)
	testing.expect(t, ok)
	testing.expect(t, !os.exists(gone), gone)
	for k in kept do testing.expect(t, os.exists(k), k)
}

when TEST_HOOKS { // web_reset_for_test and the like
	@(private = "file")
	js_web_begin :: proc(t: ^testing.T, tag: string) -> (now: i64) {
		home_root = tk_dir(t, tag)
		web_reset_for_test()
		web_push_reload_for_test()
		return time.to_unix_seconds(time.now())
	}

	@(private = "file")
	js_web_end :: proc() {
		web_push_reset_for_test()
		web_reset_for_test()
	}

	@(private = "file")
	js_sub :: proc(id, ep: string, created: i64) -> string {
		_, pub, _ := web_push_vapid_generate()
		auth := [16]u8{1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16}
		return fmt.tprintf(`{{"device_id":"%s","endpoint":"%s","p256dh":"%s","auth":"%s","created":%d}}`, id, ep, web_push_b64url_encode(pub[:]), web_push_b64url_encode(auth[:]), created)
	}

	@(private = "file")
	js_device :: proc(id: string, now: i64, key := true) -> string {
		H :: "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"
		if !key do return fmt.tprintf(`{{"id":"%s","name":"old","hash":"%s","paired":%d,"last_seen":%d}}`, id, H, now, now)
		return fmt.tprintf(`{{"id":"%s","name":"d","hash":"%s","key":"%s","paired":%d,"last_seen":%d}}`, id, H, H, now, now)
	}

	// web-devices.json not read whole: no subscription is pruned (saved) until a clean load.
	@(test)
	json_store_push_prune_waits_for_clean_devices :: proc(t: ^testing.T) {
		context.allocator = runtime.heap_allocator()
		saved_home := home_root
		defer {
			js_web_end()
			home_root = saved_home
		}
		now := js_web_begin(t, "jsq")
		subs := fmt.tprintf(`{{"v":1,"subscriptions":[%s]}}`, js_sub("0123456789ab", "https://web.push.apple.com/a", now))
		for devices in ([]string{"{oops", fmt.tprintf(`{{"v":1,"devices":[{{"id":"0123456789ab","paired":"x"}},%s]}}`, js_device("ba9876543210", now))}) {
			js_put(web_devices_path(), devices)
			js_put(web_push_subs_path(), subs)
			web_reload_for_test()
			web_push_reload_for_test()
			web_push_startup_load(now)
			testing.expect_value(t, web_push_sub_count_for_test(), 1)
			testing.expect_value(t, js_get(web_push_subs_path()), subs)
			_, _, queued := web_push_send_test("0123456789ab", now) // an unpaired browser: never sent to
			testing.expect_value(t, queued, 0)
			testing.expect_value(t, js_get(web_push_subs_path()), subs)
			js_aside(web_devices_path())
		}
		// a devices save after an unclean load: memory is the truth, the unpaired subscription goes
		js_put(web_devices_path(), fmt.tprintf(`{{"v":1,"devices":[{{"id":"0123456789ab","paired":"x"}},%s]}}`, js_device("ba9876543210", now)))
		js_put(web_push_subs_path(), subs)
		web_reload_for_test()
		web_push_reload_for_test()
		web_push_startup_load(now)
		testing.expect_value(t, web_push_sub_count_for_test(), 1)
		code, _ := web_code_open(now)
		_, tok, _ := web_pair_try(code, "Pad", now)
		testing.expect(t, tok != "")
		web_tick() // saves web-devices.json (its bad entry copied aside)
		pad, _, _ := web_token_device(tok, now)
		web_push_send_test(pad, now)
		testing.expect_value(t, web_push_sub_count_for_test(), 0)
		testing.expect(t, !strings.contains(js_get(web_push_subs_path()), "0123456789ab"))
		js_aside(web_devices_path())
		// a clean load: the unpaired subscription goes
		js_put(web_push_subs_path(), subs)
		js_put(web_devices_path(), fmt.tprintf(`{{"v":1,"devices":[%s]}}`, js_device("ba9876543210", now)))
		web_reload_for_test()
		web_push_reload_for_test()
		web_push_startup_load(now)
		testing.expect_value(t, web_push_sub_count_for_test(), 0)
	}

	// A VAPID file that parses but holds unusable keys is moved aside before a new pair is saved.
	@(test)
	json_store_vapid_unusable_kept :: proc(t: ^testing.T) {
		context.allocator = runtime.heap_allocator()
		saved_home := home_root
		defer {
			js_web_end()
			home_root = saved_home
		}
		now := js_web_begin(t, "jsv")
		BAD :: `{"v":1,"private_key":"","public_key":""}`
		js_put(web_push_vapid_path(), BAD)
		code, _ := web_code_open(now)
		_, tok, _ := web_pair_try(code, "Phone", now)
		dev, _, _ := web_token_device(tok, now)
		_, _, _, ok := web_push_config_for(dev)
		testing.expect(t, ok)
		n, kept := js_aside(web_push_vapid_path())
		testing.expect(t, n == 1 && kept == BAD)
		testing.expect(t, js_get(web_push_vapid_path()) != BAD)
	}

	// Entries the code means to forget make no copy: a device paired before keys, a duplicate
	// endpoint. A stored endpoint subscribe would refuse is corrupt: copied.
	@(test)
	json_store_intentional_drops_no_copy :: proc(t: ^testing.T) {
		context.allocator = runtime.heap_allocator()
		saved_home := home_root
		defer {
			js_web_end()
			home_root = saved_home
		}
		now := js_web_begin(t, "jsi")
		js_put(web_devices_path(), fmt.tprintf(`{{"v":1,"devices":[%s,%s]}}`, js_device("0123456789ab", now, key = false), js_device("ba9876543210", now)))
		a := js_sub("ba9876543210", "https://web.push.apple.com/a", now)
		js_put(web_push_subs_path(), fmt.tprintf(`{{"v":1,"subscriptions":[%s,%s]}}`, a, a))
		web_reload_for_test()
		web_push_reload_for_test()
		web_push_startup_load(now)
		testing.expect_value(t, web_device_count_for_test(), 1)
		testing.expect_value(t, web_push_sub_count_for_test(), 1)
		code, _ := web_code_open(now)
		_, tok, _ := web_pair_try(code, "Pad", now)
		testing.expect(t, tok != "")
		web_tick()
		web_push_revoke_device("ba9876543210") // saves the subscriptions
		n, _ := js_aside(web_devices_path())
		testing.expect_value(t, n, 0)
		n, _ = js_aside(web_push_subs_path())
		testing.expect_value(t, n, 0)
		testing.expect_value(t, web_push_sub_count_for_test(), 0)
		refused := fmt.tprintf(`{{"v":1,"subscriptions":[%s,%s]}}`, a, js_sub("ba9876543210", "https://printer.local/x", now))
		js_put(web_push_subs_path(), refused)
		web_push_reload_for_test()
		web_push_startup_load(now)
		testing.expect_value(t, web_push_sub_count_for_test(), 1)
		web_push_revoke_device("ba9876543210")
		kept: string
		n, kept = js_aside(web_push_subs_path())
		testing.expect(t, n == 1 && kept == refused)
	}
}
