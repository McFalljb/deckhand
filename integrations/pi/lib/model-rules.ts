// Pure helpers for Deckhand's optional model-rules extension (unit-tested without pi).

export interface PromptOptionsLike {
	sections?: Record<string, string | null | undefined>;
}

/**
 * Matches on the model id, not the provider, so GPT served by openai, openai-codex, a router or
 * Bedrock (ids like "gpt-5.4", "openai/gpt-5.4", "us.openai.gpt-5.4") all count.
 */
export function isGpt(modelId: string | undefined): boolean {
	return /(^|[/.])gpt-/i.test(modelId ?? "");
}

/**
 * Adds `<gpt_rules>` to pi's system prompt sections when running a GPT model, unless another
 * extension (such as an installed pi-kit) already populated `gpt_rules`.
 */
export function addGptRules(options: PromptOptionsLike | undefined, modelId: string | undefined, rules: string): boolean {
	if (!options?.sections || !isGpt(modelId)) return false;
	if (typeof options.sections.gpt_rules === "string" && options.sections.gpt_rules.trim().length > 0) return false;
	const trimmed = rules.trim();
	if (!trimmed) return false;
	options.sections.gpt_rules = trimmed;
	return true;
}
