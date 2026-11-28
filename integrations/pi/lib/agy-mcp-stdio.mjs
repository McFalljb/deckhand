// Stdio MCP transport shim for Deckhand's Antigravity pi-tool bridge (lib/agy-mcp.ts).
// Spawned by `agy acp` via ACP `session/new` / `session/resume` `mcpServers`: reads the 0600
// config file `{ port, token }` from argv[2], authenticates to the pi process's loopback TCP
// bridge, and forwards NDJSON JSON-RPC lines bidirectionally between stdio and the socket.
// Zero dependencies and zero environment reads.
import fs from "node:fs";
import net from "node:net";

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
sock.setEncoding("utf8");
sock.on("connect", () => {
	sock.write(`${JSON.stringify({ auth: token })}\n`);
	process.stdin.setEncoding("utf8");
	process.stdin.on("data", (chunk) => {
		if (!sock.destroyed) sock.write(chunk);
	});
	process.stdin.on("end", () => sock.end());
	process.stdin.resume();
});
sock.on("data", (chunk) => {
	process.stdout.write(chunk);
});
sock.on("close", () => process.exit(0));
sock.on("error", (e) => {
	process.stderr.write(`agy-mcp-stdio: socket error: ${e?.message ?? e}\n`);
	process.exit(1);
});
