package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"

@(test)
pi_models_split_and_join :: proc(t: ^testing.T) {
	Case :: struct {
		full, base, thinking, joined: string,
	}
	cases := [?]Case{
		{"", "", "", ""},
		{"anthropic/claude-sonnet-4", "anthropic/claude-sonnet-4", "", "anthropic/claude-sonnet-4"},
		{"anthropic/claude-sonnet-4:high", "anthropic/claude-sonnet-4", "high", "anthropic/claude-sonnet-4:high"},
		{"anthropic/claude-sonnet-4:minimal", "anthropic/claude-sonnet-4", "minimal", "anthropic/claude-sonnet-4:minimal"},
		{"openai/gpt-5:XHIGH", "openai/gpt-5", "xhigh", "openai/gpt-5:xhigh"},
		{"openai/gpt-5:off", "openai/gpt-5", "off", "openai/gpt-5:off"},
		// model tag with colon is NOT a thinking suffix
		{"ollama/llama3:8b", "ollama/llama3:8b", "", "ollama/llama3:8b"},
		{"ollama/llama3:8b:high", "ollama/llama3:8b", "high", "ollama/llama3:8b:high"},
		// colon before slash is never split
		{"custom:provider/model", "custom:provider/model", "", "custom:provider/model"},
		{"custom:provider/model:medium", "custom:provider/model", "medium", "custom:provider/model:medium"},
	}
	for c in cases {
		base, th := agent_model_split(c.full)
		testing.expectf(t, base == c.base, "%q: base got %q want %q", c.full, base, c.base)
		testing.expectf(t, th == c.thinking, "%q: thinking got %q want %q", c.full, th, c.thinking)
		joined := agent_model_join(base, th)
		testing.expectf(t, joined == c.joined, "%q: joined got %q want %q", c.full, joined, c.joined)
	}
	// never produces ":high" without a model
	testing.expect_value(t, agent_model_join("", "high"), "")
	testing.expect_value(t, agent_model_join("   ", "low"), "")
}

@(test)
pi_models_parse_list_table :: proc(t: ^testing.T) {
	sample := `
[ext] loaded plugin foo bar baz qux
No models available. Set API keys in environment or auth.json
provider      model                       context  max-out  thinking  images
--------      -----                       -------  -------  --------  ------
anthropic     claude-sonnet-4-20250514    200K     64K      yes       yes
openai        gpt-4o                      128K     16K      no        yes
google        gemini-2.5-pro              1M       64K      yes       yes
anthropic     claude-sonnet-4-20250514    200K     64K      no        yes
malformed-single-column
not           a-valid-row                 128K     16K      maybe     yes
openai        gpt-4o                      128K     16K      yes       yes
`
	got := pi_models_parse_list(sample, context.temp_allocator)
	testing.expect_value(t, len(got), 3)
	if len(got) == 3 {
		testing.expect_value(t, got[0].id, "anthropic/claude-sonnet-4-20250514")
		testing.expect_value(t, got[0].thinking, true) // preserved even when duplicate says no
		testing.expect_value(t, got[1].id, "openai/gpt-4o")
		testing.expect_value(t, got[1].thinking, true) // upgraded when duplicate says yes
		testing.expect_value(t, got[2].id, "google/gemini-2.5-pro")
		testing.expect_value(t, got[2].thinking, true)
	}

	// Non-table output without header yields zero models
	no_models := "No models available. Set API keys in environment or run /login.\nUpdate available: 1.2.3 -> 1.2.4\n"
	empty := pi_models_parse_list(no_models, context.temp_allocator)
	testing.expect_value(t, len(empty), 0)
}

@(test)
pi_models_merge_orders_priority_first :: proc(t: ^testing.T) {
	priority := []Pi_Model_Entry{
		{id = "openai/gpt-5:high", thinking = false},
		{id = "anthropic/claude-sonnet-4", thinking = false},
	}
	extra := []Pi_Model_Entry{
		{id = "z-prov/z-model", thinking = false},
		{id = "anthropic/claude-sonnet-4", thinking = true},
		{id = "a-prov/a-model", thinking = true},
		{id = "openai/gpt-5", thinking = true},
	}
	merged := pi_models_merge(priority, extra, context.temp_allocator)
	testing.expect_value(t, len(merged), 4)
	if len(merged) == 4 {
		// priority first in original order, with :thinking stripped and thinking upgraded from extra
		testing.expect_value(t, merged[0].id, "openai/gpt-5")
		testing.expect_value(t, merged[0].thinking, true)
		testing.expect_value(t, merged[1].id, "anthropic/claude-sonnet-4")
		testing.expect_value(t, merged[1].thinking, true)
		// remaining extra sorted alphabetically
		testing.expect_value(t, merged[2].id, "a-prov/a-model")
		testing.expect_value(t, merged[2].thinking, true)
		testing.expect_value(t, merged[3].id, "z-prov/z-model")
		testing.expect_value(t, merged[3].thinking, false)
	}
}

@(test)
pi_models_settings_ignores_models_json_and_globs :: proc(t: ^testing.T) {
	dir := fmt.tprintf("%s/dh-pimodels-%d", strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/"), time.now()._nsec % 1_000_000_000)
	os.make_directory_all(dir)
	defer os.remove_all(dir)

	old_dir, had_dir := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	os.set_env("PI_CODING_AGENT_DIR", dir)
	defer {
		if had_dir do os.set_env("PI_CODING_AGENT_DIR", old_dir)
		else do os.unset_env("PI_CODING_AGENT_DIR")
	}

	old_am := state.settings.agent_model
	state.settings.agent_model = "openai/atlas-only-model"
	defer state.settings.agent_model = old_am

	settings := `{
		// JSON5 comment allowed
		"defaultProvider": "anthropic",
		"defaultModel": "claude-sonnet-4",
		"enabledModels": [
			"anthropic/*",
			"openai/gpt-?",
			"google/[a-z]*",
			"openai/gpt-5:high",
			"google/gemini-2.5-pro"
		],
		"apiKey": "sk-secret-must-never-appear"
	}`
	_ = os.write_entire_file(fmt.tprintf("%s/settings.json", dir), transmute([]u8)settings)
	// models.json MUST be ignored completely
	_ = os.write_entire_file(fmt.tprintf("%s/models.json", dir), transmute([]u8)string(`{"providers":{"secret-prov":{"apiKey":"sk-123","models":[{"id":"secret-model"}]}}}`))

	// pi_default_model returns settings.json default, NOT Atlas's agent_model
	testing.expect_value(t, pi_default_model(context.temp_allocator), "anthropic/claude-sonnet-4")
	testing.expect(t, pi_default_model(context.temp_allocator) != agent_model(), "pi_default_model differs from Atlas agent_model")

	got := pi_models_snapshot(context.temp_allocator)
	has_default, has_gpt, has_gemini, has_secret, has_glob := false, false, false, false, false
	for m in got {
		if m.id == "anthropic/claude-sonnet-4" do has_default = true
		if m.id == "openai/gpt-5" do has_gpt = true
		if m.id == "google/gemini-2.5-pro" do has_gemini = true
		if strings.contains(m.id, "secret") do has_secret = true
		if strings.contains_any(m.id, "*?[") do has_glob = true
	}
	testing.expect(t, has_default, "defaultProvider/defaultModel loaded")
	testing.expect(t, has_gpt, "enabledModels :thinking stripped")
	testing.expect(t, has_gemini, "enabledModels loaded")
	testing.expect(t, !has_secret, "models.json never read")
	testing.expect(t, !has_glob, "glob patterns skipped")
}
