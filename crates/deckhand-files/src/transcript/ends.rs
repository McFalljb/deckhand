//! How a chat ended, in the words that agents end their reports with.

/// What an agent's last answer says it came to: `Verdict: approve`, `Result: done`, or a `## Result` with the word below it. The last line
/// that says one counts. A line that only lists the words, like `done | partial | blocked`, says none.
pub fn outcome(text: &str) -> Option<&'static str> {
    const VERDICTS: [&str; 3] = ["approve-with-fixes", "approve", "block"];
    const RESULTS: [&str; 3] = ["done", "partial", "blocked"];
    let text = text.to_lowercase();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let after = |line: &str, marks: [&str; 2], words: &[&'static str]| marks.iter().flat_map(|mark| line.rmatch_indices(mark)).find_map(|(at, mark)| word(&line[at + mark.len()..], words));
    lines.iter().enumerate().rev().find_map(|(n, line)| {
        let below = || lines[n + 1..].iter().take(3).find(|line| !line.is_empty()).and_then(|line| word(line, &RESULTS));
        let is_title = ["# result", "## result", "### result"].contains(line);
        after(line, ["verdict:", "verdict**:"], &VERDICTS).or_else(|| after(line, ["result:", "result**:"], &RESULTS)).or_else(|| is_title.then(below).flatten())
    })
}
/// The word that a text begins with, if it is one of these.
fn word(text: &str, words: &[&'static str]) -> Option<&'static str> {
    let text = text.trim_start_matches([' ', '\t', ':', '*', '`', '-', '•', '>']);
    words.iter().copied().find(|word| {
        let rest = text.strip_prefix(word);
        rest.is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !rest.trim_start_matches([' ', '\t', '`', '*', '_']).starts_with('|'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_line_that_says_one_counts() {
        for (text, is) in [
            ("Verdict: approve", Some("approve")),
            ("2. **Verdict:** `VERDICT: approve-with-fixes`", Some("approve-with-fixes")),
            ("**Verdict**: block\nthen some more", Some("block")),
            ("Result: partial\nResult: DONE.", Some("done")),
            ("## Result\n\n**blocked** — the disk is full", Some("blocked")),
            ("## Result\nVerdict: block", Some("block")),
            ("## Result\nIt went well.", None),
            ("Result: done | partial | blocked", None),
            ("Verdict: approved", None),
            ("It is done.", None),
            ("", None),
        ] {
            assert_eq!(outcome(text), is, "{text}");
        }
    }
}
