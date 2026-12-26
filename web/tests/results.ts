// What passed, as JUnit XML for scripts/check-parity.py --ran: a row names a test of this client
// "v2:web/<file>::<name>". Node's own `junit` reporter doesn't say which file a test is in.
// A test inside another, or in a `describe`, is named "<outer> > <inner>".
import { basename } from "node:path";
import type { TestEvent } from "node:test/reporters";

const escape = (text: string) =>
	text.replace(/[&<>"]/g, (it) => `&#${it.charCodeAt(0)};`).replace(/[\u0000-\u001f]/g, " ");

export default async function* results(events: AsyncIterable<TestEvent>) {
	const names: string[] = []; // of those that are begun, by how deep they are
	yield "<testsuites>\n";
	for await (const { type, data } of events) {
		if (type === "test:start") {
			names.length = data.nesting;
			names.push(data.name);
		} else if (type === "test:pass" || type === "test:fail") {
			const left = data.skip !== undefined || data.todo !== undefined;
			const said = left ? "<skipped/>" : type === "test:fail" ? "<failure/>" : "";
			const name = [...names.slice(0, data.nesting), data.name].join(" > ");
			yield `<testsuite name="web/${escape(basename(data.file ?? "nowhere"))}"><testcase name="${escape(name)}">${said}</testcase></testsuite>\n`;
		}
	}
	yield "</testsuites>\n";
}
