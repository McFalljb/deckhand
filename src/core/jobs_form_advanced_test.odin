package core

// The job sheet's Advanced fields (PR 6): enabled, touches, worktree and the ## Script block round
// trip through job_form_new_note / job_note_apply_form / job_form_from_note; a new job is always
// written enabled: true; a note without an enabled line reads as disabled (as job_parse); the web
// form (Job_Draft), which does not show these fields, keeps them as the note has them.

import "core:strings"
import "core:testing"

@(test)
jobs_form_advanced_fields_round_trip :: proc(t: ^testing.T) {
	f := Job_Form{name = "Nightly", for_project = "~/code/api", folder = "~/code/api", schedule = "manual", prompt = "Run the suite.", access = "read", notify = "always", touches = "src/, docs/", worktree = "false", check = "make test"}
	text, err := job_form_new_note(f, "adv123", "2026-12-01")
	testing.expect_value(t, err, "")
	testing.expect(t, strings.contains(text, "\nenabled: true\n"), text)
	testing.expect(t, strings.contains(text, "\ntouches: [src/, docs/]\n"), text)
	testing.expect(t, strings.contains(text, "\nworktree: false\n"), text)
	testing.expect(t, strings.contains(text, "## Script\n```sh\nmake test\n```"), text)
	d := job_parse(text, "/n/jobs/adv.md", context.temp_allocator)
	testing.expect_value(t, d.err, "")
	testing.expect(t, d.enabled, "a new job runs")
	testing.expect_value(t, d.script, "make test")
	testing.expect_value(t, len(d.touches), 2)

	g, gerr := job_form_from_note(text)
	testing.expect_value(t, gerr, "")
	testing.expect_value(t, g, f)
	again, _ := job_note_apply_form(text, g)
	testing.expect_value(t, again, text) // nothing changed: nothing rewritten

	// disable, then enable again
	g.disabled = true
	off, oerr := job_note_apply_form(text, g)
	testing.expect_value(t, oerr, "")
	testing.expect(t, strings.contains(off, "\nenabled: false\n"), off)
	testing.expect(t, !job_parse(off, "/n/jobs/adv.md", context.temp_allocator).enabled, "disabled")
	h, _ := job_form_from_note(off)
	testing.expect(t, h.disabled, "reads back disabled")
	h.disabled = false
	on, _ := job_note_apply_form(off, h)
	testing.expect(t, strings.contains(on, "\nenabled: true\n"), on)

	// clearing the script drops the ## Script block; changing touches rewrites the list
	h.check = ""
	h.touches = "lib/"
	cleared, cerr := job_note_apply_form(on, h)
	testing.expect_value(t, cerr, "")
	testing.expect(t, !strings.contains(cleared, "## Script"), cleared)
	testing.expect(t, strings.contains(cleared, "\ntouches: [lib/]\n"), cleared)
	testing.expect(t, strings.contains(cleared, "## Recent runs"), "the runs section stays")

	// a check holding a fence line is refused
	bad := h
	bad.check = "```\nrm -rf /\n```"
	_, berr := job_note_apply_form(on, bad)
	testing.expect(t, berr != "", "fence lines in the check")
}

@(test)
jobs_form_missing_enabled_reads_disabled :: proc(t: ^testing.T) {
	note := "---\nid: n1\nschedule: manual\nsummary: No line\n---\n# No line\n\n## Prompt\nhi\n"
	testing.expect(t, !job_parse(note, "/n/jobs/n1.md", context.temp_allocator).enabled, "job_parse: no enabled line = disabled")
	f, err := job_form_from_note(note)
	testing.expect_value(t, err, "")
	testing.expect(t, f.disabled, "the form shows what runs: disabled")
	same, _ := job_note_apply_form(note, f, check = false)
	testing.expect(t, !strings.contains(same, "enabled:"), same) // left as it was
	f.disabled = false
	on, _ := job_note_apply_form(note, f, check = false)
	testing.expect(t, strings.contains(on, "\nenabled: true\n"), on)
}

@(test)
jobs_draft_write_keeps_fields_it_does_not_show :: proc(t: ^testing.T) {
	base := "---\ntype: job\nid: w1\nenabled: false\nschedule: manual\nfolder: ~\naccess: read\nnotify: always\ntouches: [src/]\nworktree: false\nsummary: Web\n---\n# Web\n\n## Prompt\nold\n\n## Check\n```sh\nmake lint\n```\n\n## Recent runs\n"
	r := job_draft_apply(Job_Draft{op = "write", base = base, path = "/n/jobs/w1.md", name = "Web", preset = "manual", prompt = "new", access = "read", notify = "always", folder = "~"})
	testing.expect(t, r.ok, r.error)
	testing.expect(t, strings.contains(r.data, `enabled: false`), r.data)
	testing.expect(t, strings.contains(r.data, `touches: [src/]`), r.data)
	testing.expect(t, strings.contains(r.data, `worktree: false`), r.data)
	testing.expect(t, strings.contains(r.data, "make lint"), r.data)
	testing.expect(t, strings.contains(r.data, "new"), r.data)
}

// PR 6 review (data): a touches item holding a comma keeps its boundaries. The sheet shows it
// quoted ("src/foo,bar", docs/), an untouched list is never rewritten (even by another field's
// edit), and editing the text round-trips back to the same two items.
@(test)
jobs_form_touches_with_commas_round_trip :: proc(t: ^testing.T) {
	note := "---\ntype: job\nid: tch123\nenabled: true\nschedule: manual\nfolder: ~\nfor_project: none\naccess: read\nnotify: always\ntouches: [\"src/foo,bar\", docs/]\nsummary: Commas\n---\n\n# Commas\n\n## Prompt\n\nCheck.\n"
	d0 := job_parse(note, "/n/jobs/tch.md", context.temp_allocator)
	testing.expect_value(t, d0.err, "")
	if !testing.expect_value(t, len(d0.touches), 2) do return
	f, ferr := job_form_from_note(note)
	testing.expect_value(t, ferr, "")
	testing.expect_value(t, f.touches, `"src/foo,bar", docs/`)
	same, _ := job_note_apply_form(note, f) // (the writer tidies the prompt's blank lines once)
	testing.expect(t, strings.contains(same, "\ntouches: [\"src/foo,bar\", docs/]\n"), same)
	again, _ := job_note_apply_form(same, f)
	testing.expect_value(t, again, same) // nothing changed: nothing rewritten
	f.prompt = "Check again." // another field's edit keeps the list's line as it was
	other, oerr := job_note_apply_form(note, f)
	testing.expect_value(t, oerr, "")
	testing.expect(t, strings.contains(other, "\ntouches: [\"src/foo,bar\", docs/]\n"), other)
	d1 := job_parse(other, "/n/jobs/tch.md", context.temp_allocator)
	if testing.expect_value(t, len(d1.touches), 2) {
		testing.expect_value(t, d1.touches[0], "src/foo,bar")
		testing.expect_value(t, d1.touches[1], "docs/")
	}
	// an edit to the list writes each item once, the comma kept inside its item
	f.touches = `"src/foo,bar", docs/, lib/`
	edited, eerr := job_note_apply_form(note, f)
	testing.expect_value(t, eerr, "")
	d2 := job_parse(edited, "/n/jobs/tch.md", context.temp_allocator)
	if testing.expect_value(t, len(d2.touches), 3) {
		testing.expect_value(t, d2.touches[0], "src/foo,bar")
		testing.expect_value(t, d2.touches[2], "lib/")
	}
	g, _ := job_form_from_note(edited)
	testing.expect_value(t, g.touches, `"src/foo,bar", docs/, lib/`)
}
