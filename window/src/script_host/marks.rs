//! The checks of a script that are about what the window says in passing: a toast, its clipboard, the machines.

use super::*;

impl Desk<'_> {
    pub(super) fn mark_check(&mut self, verb: &str, rest: &str) -> Option<Result<String, String>> {
        // `-`: there is none
        let has = |got: &str, want: &str| if want == "-" { got.is_empty() } else { got.contains(want) };
        let (got, holds) = match (verb, rest.split_once(' ')) {
            ("assert_toast", _) => {
                let got = self.in_window(deckhand_kit::shown_toast).unwrap_or_default().to_string();
                let holds = has(&got, rest);
                (got, holds)
            }
            ("assert_clipboard", _) => {
                let got = self.app.update(self.cx, |app, cx| app.machine().clipboard_text(cx)).unwrap_or_default();
                let holds = has(&got, &rest.replace("\\n", "\n"));
                (got, holds)
            }
            ("assert_revealed", _) => {
                let got = self.app.update(self.cx, |app, _| app.machine().revealed.clone());
                let holds = has(&got, rest);
                (got, holds)
            }
            ("assert_rows", Some(("machines", want))) => {
                let got = machines(&self.state());
                let holds = if want == "-" { got.is_empty() } else { got == want };
                (got, holds)
            }
            _ => return None,
        };
        Some(if holds { Ok(format!("{verb} {got:?}")) } else { Err(format!("{verb}: got {got:?}, want {rest:?}")) })
    }
}

/// Each other machine: its name, its status, and how many tabs its open sessions have here.
fn machines(state: &Value) -> String {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let tabs = |machine: &Value| list(&state["open_sessions"]).iter().filter(|s| s["machine"] == *machine).map(|s| list(&s["tabs"]).len()).sum::<usize>();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    list(&state["machines"]).iter().map(|m| format!("{}:{}:{}", text(&m["name"]), text(&m["status"]), tabs(&m["name"]))).collect::<Vec<_>>().join(",")
}
