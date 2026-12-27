/** Rust Line counts Unicode scalars and refuses controls and invisible characters (text::unseen). */
export function cleanLine(s: string, max = 512): string {
	let line = "";
	for (const ch of s) {
		if (max-- <= 0) break;
		line += ch;
	}
	return line.replace(/[\x00-\x1f\x7f-\x9f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\ud800-\udfff\ufeff\ufff9-\ufffb\u{e0000}-\u{e007f}]/gu, " ");
}
