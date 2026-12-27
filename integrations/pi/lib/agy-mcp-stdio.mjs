// Stdio MCP transport shim for Deckhand's Antigravity pi-tool bridge (lib/agy-mcp.ts).
// Spawned by `agy acp` via ACP `session/new` / `session/resume` `mcpServers`: reads the 0600
// config file `{ port, token }` from argv[2], authenticates to the pi process's loopback TCP
// bridge, and forwards NDJSON JSON-RPC lines bidirectionally between stdio and the socket with
// bounded backpressure and clean teardown when either reader stops.
// Zero dependencies and zero environment reads.
import fs from "node:fs";
import net from "node:net";

const MAX_PENDING_BYTES = 16 * 1024 * 1024;

const cfgPath = process.argv[2];
if (!cfgPath) {
	process.stderr.write("agy-mcp-stdio: missing config path\n");
	process.exit(2);
}

let cfg;
try {
	cfg = JSON.parse(fs.readFileSync(cfgPath, "utf8"));
} catch (e) {
	process.stderr.write(`agy-mcp-stdio: failed to read config: ${e?.message ?? e}\n`);
	process.exit(2);
}

const port = Number(cfg?.port);
const token = typeof cfg?.token === "string" ? cfg.token : "";
if (!Number.isInteger(port) || port <= 0 || !token) {
	process.stderr.write("agy-mcp-stdio: invalid config\n");
	process.exit(2);
}

const sock = net.createConnection({ host: "127.0.0.1", port });
sock.setNoDelay(true);
sock.setEncoding("utf8");

let exiting = false;
let stdinPaused = false;
let sockPaused = false;

function shutdown(code) {
	if (exiting) return;
	exiting = true;
	try {
		process.stdin.pause();
	} catch {}
	if (!sock.destroyed) {
		try {
			sock.destroy();
		} catch {}
	}
	process.exit(code);
}

function exitAfterStdoutDrain(code) {
	if (exiting) return;
	exiting = true;
	try {
		process.stdin.pause();
	} catch {}
	if (process.stdout.destroyed || process.stdout.writableEnded || process.stdout.writableLength === 0) {
		process.exit(code);
		return;
	}
	const timer = setTimeout(() => process.exit(code), 250);
	timer.unref?.();
	process.stdout.once("drain", () => {
		clearTimeout(timer);
		process.exit(code);
	});
}

process.stdout.on("error", () => shutdown(0));
process.stdout.on("close", () => shutdown(0));
process.stdout.on("drain", () => {
	if (sockPaused && !sock.destroyed && !exiting) {
		sockPaused = false;
		sock.resume();
	}
});

sock.on("drain", () => {
	if (stdinPaused && !exiting) {
		stdinPaused = false;
		process.stdin.resume();
	}
});

sock.on("connect", () => {
	if (exiting) return;
	sock.write(`${JSON.stringify({ auth: token })}\n`);
	process.stdin.setEncoding("utf8");
	process.stdin.on("data", (chunk) => {
		if (exiting || sock.destroyed) return;
		const ok = sock.write(chunk);
		if (sock.writableLength > MAX_PENDING_BYTES) {
			process.stderr.write("agy-mcp-stdio: bridge write buffer limit exceeded\n");
			shutdown(1);
			return;
		}
		if (!ok && !stdinPaused) {
			stdinPaused = true;
			process.stdin.pause();
		}
	});
	process.stdin.on("end", () => {
		if (!sock.destroyed) sock.end();
	});
	process.stdin.on("close", () => {
		if (!sock.destroyed) sock.end();
	});
	process.stdin.on("error", () => shutdown(0));
	process.stdin.resume();
});

sock.on("data", (chunk) => {
	if (exiting || process.stdout.destroyed || process.stdout.writableEnded) {
		shutdown(0);
		return;
	}
	const ok = process.stdout.write(chunk);
	if (process.stdout.writableLength > MAX_PENDING_BYTES) {
		process.stderr.write("agy-mcp-stdio: stdout write buffer limit exceeded\n");
		shutdown(1);
		return;
	}
	if (!ok && !sockPaused) {
		sockPaused = true;
		sock.pause();
	}
});

sock.on("close", () => exitAfterStdoutDrain(0));
sock.on("error", (e) => {
	if (exiting) return;
	process.stderr.write(`agy-mcp-stdio: socket error: ${e?.message ?? e}\n`);
	shutdown(1);
});
