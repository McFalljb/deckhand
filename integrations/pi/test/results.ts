// Use the same JUnit names as the page, with Pi's own suite path for the parity inventory.
import results from "../../../web/tests/results.ts";
import { relative } from "node:path";

export default async function* piResults(events: AsyncIterable<any>) {
	let file = "";
	async function* tests() {
		for await (const event of events) {
			if (event.data.file) file = relative(import.meta.dirname, event.data.file);
			yield event;
		}
	}
	for await (const line of results(tests())) yield line.replace(/name="web\/[^"<>]*"/, `name="integrations/pi/test/${file}"`);
}
