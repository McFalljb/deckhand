// Asks v1's own code about commands: `node judge.mjs <v1's integrations/pi/lib>`, with {scratch, commands} on
// stdin. For each command: why the parser alone refuses it, why it refuses it in front of the system's
// confinement (null: it doesn't), and the command as v1 runs it confined (null: no confinement works here).
import path from "node:path";
import { text } from "node:stream/consumers";
import { pathToFileURL } from "node:url";

const lib = (f) => import(pathToFileURL(path.join(process.argv[2], f)).href);
const { mutatingReason } = await lib("shell-scanner.ts");
const { confinement } = await lib("confine.ts");
const { scratch, commands } = JSON.parse(await text(process.stdin));
const confine = confinement(scratch);
console.log(JSON.stringify(commands.map((c) => ({
	parser: mutatingReason(c, { scratch }) ?? null,
	front: mutatingReason(c, { scratch, confined: true }) ?? null,
	confined: confine?.(c, scratch) ?? null,
}))));
