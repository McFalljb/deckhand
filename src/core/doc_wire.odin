package core

// Documents on the window link (docs/PROTOCOL.md, Documents; W01-ARCHITECTURE.md §6.3): every
// batch a document takes goes to the attached link as doc.patch when that link's client has a
// view of the document (an attachment), except to the client whose doc_edit it is (that one gets
// its reply's rev as its ack). A client's own doc_undo or doc_redo, and the core's own batches (a
// reload, a clean document following its file), do go to it: it has not got their text otherwise.
//
//   {"v":1,"type":"doc.patch","doc_id":D,"rev":R,"saved_rev":S,"dirty":B,"origin_serial":"N",
//    "ops":[{"at":A,"del":L,"ins":"…"}]}
//
// ops are the batch as the core applied it, on the document at rev-1 (UTF-8 byte offsets);
// origin_serial is the sender's link_serial (doc_client_of) as a decimal string (a u64: past what
// a JSON number holds exactly), the order of concurrent inserts at one place (the lower first).
// A batch too large for a frame goes as {"type":"doc.patch","doc_id":D,"rev":R,"resnap":true} with
// no ops: the client opens the document again (doc_open). Only the link's own client's
// attachments count (never another's, never a hub's), and never a file outside that client's
// reach (doc_path_for: a browser's only inside a project, never a secret).

import "core:fmt"
import "core:strings"
import jg "../jsonguard"

DOC_PATCH_MAX :: 8 << 20 // a doc.patch's text, at most (larger: resnap)

// The client whose doc_edit is being applied (doc_apply): its own batch is acked by the reply.
@(private = "package")
doc_acking: Maybe(u64)

// doc_patch_hook's default: the batch to the attached link, when its client shows the document.
doc_patch_broadcast :: proc(d: ^Doc, b: ^Doc_Batch) {
	caller, ok := window_link_doc_caller()
	if !ok do return
	serial := doc_client_of(caller).link_serial
	if ack, acking := doc_acking.?; acking && ack == serial && b.origin.link_serial == serial do return
	if !doc_attached_by(d, serial) do return
	if _, err := doc_path_for(d.key.path, caller); err != "" do return
	window_link_send_doc(doc_patch_json(d, b))
}

// The client (by its serial) has a view of the document.
doc_attached_by :: proc(d: ^Doc, serial: u64) -> bool {
	for a in d.attachments do if a.client.link_serial == serial do return true
	return false
}

// The doc.patch of a batch (temp).
doc_patch_json :: proc(d: ^Doc, b: ^Doc_Batch) -> string {
	sb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&sb, `{{"v":%d,"type":"doc.patch","doc_id":%d,"rev":%d,"saved_rev":%d,"dirty":%v,"origin_serial":"%d","ops":[`, PROTOCOL_VERSION, u64(d.id), b.rev, d.saved_rev, doc_dirty(d), b.origin.link_serial)
	for o, i in b.ops {
		if i > 0 do strings.write_byte(&sb, ',')
		fmt.sbprintf(&sb, `{{"at":%d,"del":%d,"ins":`, o.at, o.del)
		json_quote(&sb, o.ins)
		strings.write_byte(&sb, '}')
	}
	strings.write_string(&sb, "]}")
	if strings.builder_len(sb) <= DOC_PATCH_MAX do return strings.to_string(sb)
	return fmt.tprintf(`{{"v":%d,"type":"doc.patch","doc_id":%d,"rev":%d,"saved_rev":%d,"dirty":%v,"origin_serial":"%d","resnap":true}}`, PROTOCOL_VERSION, u64(d.id), b.rev, d.saved_rev, doc_dirty(d), b.origin.link_serial)
}

// One op as doc_edit's ops carry it (temp).
doc_op_json :: proc(o: Doc_Op) -> string {
	sb := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&sb, `{{"at":%d,"del":%d,"ins":`, o.at, o.del)
	json_quote(&sb, o.ins)
	strings.write_byte(&sb, '}')
	return strings.to_string(sb)
}

// A doc.patch as a client reads it (temp).
Doc_Patch_Msg :: struct {
	doc_id:        u64,
	rev:           u64,
	saved_rev:     u64,
	dirty:         bool,
	origin_serial: u64,
	resnap:        bool, // no ops: open the document again
	ops:           []Doc_Op,
}

doc_patch_parse :: proc(text: string) -> (m: Doc_Patch_Msg, ok: bool) {
	x: struct {
		type:          string,
		doc_id:        u64,
		rev:           u64,
		saved_rev:     u64,
		dirty:         bool,
		origin_serial: string,
		resnap:        bool,
		ops:           []struct {
			at:  int,
			del: int,
			ins: string,
		},
	}
	if jg.unmarshal_string(text, &x, .JSON, context.temp_allocator) != nil || x.type != "doc.patch" || x.doc_id == 0 do return {}, false
	m = {doc_id = x.doc_id, rev = x.rev, saved_rev = x.saved_rev, dirty = x.dirty, resnap = x.resnap || x.ops == nil}
	if x.origin_serial != "" {
		n, nok := doc_serial_parse(x.origin_serial)
		if !nok do return {}, false
		m.origin_serial = n
	}
	ops := make([]Doc_Op, len(x.ops), context.temp_allocator)
	for o, i in x.ops do ops[i] = {at = o.at, del = o.del, ins = o.ins}
	m.ops = ops
	return m, true
}

// A link_serial as the wire carries it: a decimal u64 (at most 20 digits, no sign).
doc_serial_parse :: proc(s: string) -> (n: u64, ok: bool) {
	if len(s) == 0 || len(s) > 20 do return 0, false
	for c in transmute([]u8)s {
		if c < '0' || c > '9' do return 0, false
		d := u64(c - '0')
		if n > (max(u64) - d) / 10 do return 0, false
		n = n * 10 + d
	}
	return n, true
}

// doc_open's data as a client reads it (temp).
Doc_Open_Reply :: struct {
	doc_id:      u64,
	rev:         u64,
	saved_rev:   u64,
	dirty:       bool,
	readonly:    bool,
	eol:         string,
	link_serial: u64,
	mine_rev:    u64, // the last revision of the caller's own batches in the history (0: none)
	history_rev: u64, // the oldest base the history reaches
	text:        string,
}

doc_open_reply_parse :: proc(data: string) -> (r: Doc_Open_Reply, ok: bool) {
	x: struct {
		doc_id:      u64,
		rev:         u64,
		saved_rev:   u64,
		dirty:       bool,
		readonly:    bool,
		eol:         string,
		link_serial: string,
		mine_rev:    u64,
		history_rev: u64,
		text:        string,
	}
	if jg.unmarshal_string(data, &x, .JSON, context.temp_allocator) != nil || x.doc_id == 0 do return {}, false
	serial, sok := doc_serial_parse(x.link_serial)
	if !sok do return {}, false
	return {doc_id = x.doc_id, rev = x.rev, saved_rev = x.saved_rev, dirty = x.dirty, readonly = x.readonly, eol = x.eol, link_serial = serial, mine_rev = x.mine_rev, history_rev = x.history_rev, text = x.text}, true
}
