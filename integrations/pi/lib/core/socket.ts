// The core's Unix socket, as the shared link sees it (shared/net/outside.ts). A WebSocket gives whole messages, a socket gives
// bytes: here they are cut into frames, wherever the pieces end. Nothing here keeps Pi's program running: whoever waits for an
// answer does that.

import { randomBytes } from "node:crypto";
import { createConnection } from "node:net";
import { FRAME_BYTES_MAX, HEADER_BYTES, type Client } from "./shared/net/protocol.ts";
import type { OnSocket, Outside, Socket } from "./shared/net/outside.ts";

/** So much can wait here for a core that doesn't read. With more the link ends. (The largest message goes twice.) */
export const WAITING_BYTES_MAX = 2 * FRAME_BYTES_MAX;

/** Cuts what comes into whole frames (`frame.rs`: length first). It holds one that isn't whole yet, and copies it once. */
export class Cutter {
	private pieces: Buffer[] = [];
	private bytes = 0;
	/** Of the frame that is coming, its head included. `null`: that isn't known yet. */
	private length: number | null = null;

	/** The frames that are whole by now. `null`: one says that it is larger than any, and nobody can tell where the next begins. */
	add(piece: Buffer): Uint8Array[] | null {
		const whole: Uint8Array[] = [];
		this.pieces.push(piece);
		this.bytes += piece.length;
		for (;;) {
			if (this.length === null && this.bytes >= HEADER_BYTES) {
				this.length = HEADER_BYTES + this.joined().readUInt32LE(5);
				if (this.length > HEADER_BYTES + FRAME_BYTES_MAX) return null;
			}
			if (this.length === null || this.bytes < this.length) return whole;
			const all = this.joined();
			whole.push(all.subarray(0, this.length));
			this.pieces = [all.subarray(this.length)];
			[this.bytes, this.length] = [all.length - this.length, null];
		}
	}
	private joined(): Buffer {
		if (this.pieces.length > 1) this.pieces = [Buffer.concat(this.pieces)];
		return this.pieces[0];
	}
}

/** The path of the core's socket, and the token of this agent in this process. */
export type Place = { readonly socket: string; readonly token: string };

/** `wakes`: gets what makes the link dial now, if it waits to. */
export function unixSocket({ socket, token }: Place, client: (token: string) => Client, wakes: (wake: () => void) => void): Outside {
	let key: string | null = token;
	return {
		dial: (on) => dial(socket, on),
		client,
		retry: { first: 500, ms: 500, most: 30_000 },
		after: (ms, then) => clearTimeout.bind(null, setTimeout(then, ms).unref()),
		now: () => performance.now(),
		random: () => randomBytes(8).toString("hex"),
		key: () => key,
		forgetKey: () => void (key = null),
		whoami: async () => null, // (the core says it itself, in its last message)
		isVisible: () => true,
		onSight: (listener) => (wakes(() => listener("wake")), () => wakes(() => {})),
	};
}

function dial(path: string, on: OnSocket): Socket {
	const socket = createConnection(path).unref(), cutter = new Cutter();
	let isOver = false;
	const over = () => {
		if (isOver) return;
		isOver = true;
		socket.destroy();
		on.close();
	};
	socket.on("connect", () => isOver || on.open());
	socket.on("data", (piece) => {
		const frames = isOver ? [] : cutter.add(piece);
		if (!frames) return over();
		for (const frame of frames) if (!isOver) on.message(frame);
	});
	socket.on("error", () => {}); // `close` follows
	socket.on("close", over);
	return {
		isOpen: () => !isOver && socket.readyState === "open",
		waiting: () => socket.writableLength,
		send(bytes) {
			if (!isOver) socket.write(bytes);
			if (socket.writableLength > WAITING_BYTES_MAX) setImmediate(over); // (whoever sends is told once they are through)
		},
		close() {
			if (isOver) return;
			isOver = true;
			socket.end();
			setTimeout(() => socket.destroy(), 1000).unref(); // (what was sent before this gets so long to leave)
		},
	};
}
