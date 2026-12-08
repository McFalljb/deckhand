package core

import "core:encoding/json"

// Wraps a /learn model reply into the `pi --mode json` NDJSON message_end line the harvest parses.
learn_test_ndjson :: proc(text: string) -> string {
	b, _ := json.marshal(struct {
		type: string `json:"type"`,
		message: struct {
			role: string `json:"role"`,
			content: string `json:"content"`,
			usage: struct { input: int `json:"input"`, output: int `json:"output"`, totalTokens: int `json:"totalTokens"` } `json:"usage"`,
		} `json:"message"`,
	}{type = "message_end", message = {role = "assistant", content = text, usage = {input = 100, output = 40, totalTokens = 140}}}, allocator = context.temp_allocator)
	return string(b)
}
