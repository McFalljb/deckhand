/**
 * Deckhand's optional model-rules extension (Settings → pi extensions; on by default): when the
 * session's model is an OpenAI GPT model, adds `rules/gpt.md` (or the user's
 * `<agent-dir>/rules/gpt.md`, which wins) as a `<gpt_rules>` system prompt section. Steps back if
 * another extension already populated `gpt_rules`.
 */
import { existsSync, readFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { livePath } from "../../lib/core-paths.ts";
import { addGptRules, isGpt } from "../../lib/model-rules.ts";

const BUNDLED_RULES = fileURLToPath(new URL("../../rules/gpt.md", import.meta.url));

function agentDir(): string {
	const raw = process.env.PI_CODING_AGENT_DIR;
	if (!raw) return path.join(os.homedir(), ".pi/agent");
	if (raw === "~") return os.homedir();
	if (raw.startsWith("~/")) return path.join(os.homedir(), raw.slice(2));
	return raw;
}

export default function modelRules(pi: any) {
	pi.on("before_agent_start", (event: any, ctx: any) => {
		const modelId = ctx?.model?.id;
		if (!isGpt(modelId)) return;
		const userPath = path.join(agentDir(), "rules/gpt.md");
		const src = existsSync(userPath) ? userPath : livePath(BUNDLED_RULES);
		if (!existsSync(src)) return;
		addGptRules(event?.systemPromptOptions, modelId, readFileSync(src, "utf8"));
	});
}
