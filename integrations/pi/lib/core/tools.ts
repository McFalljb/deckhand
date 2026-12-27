// Pi gets JSON schemas from the catalogue. Only here are their flat arguments turned into wire commands.
import { spawn } from "node:child_process";
import { closeSync, constants, fstatSync, openSync, readSync } from "node:fs";
import { resolve } from "node:path";
import type { CommandName, ImageData, Wait, WaitFor } from "./shared/net/protocol.ts";
import { cleanLine } from "./line.ts";
import { TOOLS } from "./shared/pi.gen.ts";

export const commands: Record<string, CommandName> = {
	agent_start: "agent.start", agent_stop: "agent.stop", agent_send: "agent.send", agent_reply: "agent.reply",
	agent_status: "agent.status", wait: "wait", ask_user: "ask_user", browser_screenshot: "browser.screenshot", app_screenshot: "app.screenshot",
};

type Args = Record<string, any>;
const aliases: Record<string, string> = { tabId: "tab", tab_id: "tab", cmd: "command", content: "text" };
export function argumentsOf(name: string, input: Args): Args {
	const schema = TOOLS[name].parameters as { properties: Record<string, { maxLength?: number }> };
	const args: Args = {};
	for (const [key, value] of Object.entries(input)) {
		const field = Object.hasOwn(aliases, key) ? aliases[key] : key;
		if (!Object.hasOwn(schema.properties, field) || Object.hasOwn(args, field)) throw new Error(`Unknown or repeated argument: ${key}`);
		args[field] = schema.properties[field].maxLength && typeof value === "string" ? cleanLine(value, schema.properties[field].maxLength) : value;
	}
	return args;
}

/** Never read a pipe or follow a link, and bound the bytes even for a growing file. */
export function image(file: string, cwd: string): ImageData {
	const fd = openSync(resolve(cwd, file), constants.O_RDONLY | constants.O_NONBLOCK | constants.O_NOFOLLOW);
	try {
		const stat = fstatSync(fd);
		if (!stat.isFile() || !stat.size || stat.size > (5 << 20) * 3 / 4) throw new Error("Expected an image file of at most 3.75 MiB");
		const bytes = Buffer.alloc(stat.size);
		if (readSync(fd, bytes) !== bytes.length) throw new Error("The image changed while it was read");
		const mime = bytes[0] === 0x89 && bytes.toString("ascii", 1, 4) === "PNG" ? "image/png" : bytes[0] === 0xff && bytes[1] === 0xd8 ? "image/jpeg" : bytes.toString("ascii", 8, 12) === "WEBP" ? "image/webp" : null;
		if (!mime) throw new Error("Expected a PNG, JPEG or WebP image");
		return { mime, data: bytes.toString("base64") };
	} finally { closeSync(fd); }
}

export function wire(name: string, args: Args, cwd: string): Args {
	switch (name) {
		case "agent_start": {
			const { place: kind = "child", session, reason, project, ...other } = args;
			if ((kind !== "tab" && (session !== undefined || reason !== undefined)) || (kind !== "session" && project !== undefined)) throw new Error("session and reason require a tab; project requires a session.");
			return { ...other, place: { kind, session, reason, project } };
		}
		case "agent_send": {
			const { agent: to, images, ...other } = args;
			return { ...other, to, images: images?.map((file: string) => image(file, cwd)) };
		}
		case "ask_user": return { ...args, options: args.options?.map((opt: string | { label: string; about?: string }) => typeof opt === "string"
			? { label: cleanLine(opt) } : { ...opt, label: cleanLine(opt.label), about: opt.about && cleanLine(opt.about) }) };
		case "browser_screenshot":
		case "app_screenshot": {
			if (args.rect === undefined) return args;
			if (!/^\d+,\d+,\d+,\d+$/.test(args.rect)) throw new Error("Use x,y,width,height for rect.");
			const [x, y, w, h] = args.rect.split(",").map(Number);
			return { ...args, rect: { x, y, w, h } };
		}
		default: return args;
	}
}

export function waiting(args: Args): Wait {
	const any: WaitFor[] = [];
	for (const task of args.task ?? []) any.push({ kind: "task", task });
	for (const agent of args.agent ?? []) any.push({ kind: "agent", agent });
	for (const mail of args.mail ?? []) any.push({ kind: "reply", mail });
	if (args.time_ms !== undefined) any.push({ kind: "time", ms: args.time_ms });
	return { ...(any.length && { any }), timeout_ms: args.timeout_ms };
}

/** The two no-shell tools use the CLI's restricted command parser, never a shell. The generic
 * no-shell profile has the same two line tools. No persistent server, no integration hello. */
export function lineTool(cwd: string, env: NodeJS.ProcessEnv, signal: AbortSignal, call?: { name: string; arguments: Args }): Promise<any> {
	signal.throwIfAborted();
	return new Promise((done, fail) => {
		const child = spawn("deckhand", ["mcp", "--profile", "other", "--no-shell"], { cwd, env, signal, stdio: ["pipe", "pipe", "ignore"] });
		const stop = (why?: unknown) => {
			clearTimeout(timer);
			child.stdin.end();
			if (why) fail(why);
			setTimeout(() => { if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL"); }, 1000).unref();
		};
		const timer = setTimeout(() => stop(new Error("Deckhand did not answer in time")), call ? 60_000 : 2000);
		child.on("error", stop).on("close", () => stop(new Error("Deckhand closed before answering")));
		child.stdin.on("error", stop);
		let text = "";
		child.stdout.setEncoding("utf8").on("data", (chunk) => {
			text += chunk;
			if (text.length > 8 << 20) return stop(new Error("Deckhand's answer was too large"));
			const lines = text.split("\n");
			text = lines.pop()!;
			for (const line of lines) {
				try {
					const answer = JSON.parse(line);
					if (answer.id !== 1) continue;
					if (answer.error) throw new Error(answer.error.message);
					done(answer.result);
					return stop();
				} catch (error) { return stop(error); }
			}
		});
		child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method: call ? "tools/call" : "tools/list", params: call ?? {} }) + "\n");
	});
}
