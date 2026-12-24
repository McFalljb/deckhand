//! The checks of a script that are about what the window says in passing: a toast, a tooltip, its clipboard,
//! what it showed in the Finder, the machines.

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
            // the tooltip there is; for a control's, which cannot be read, what the control under the pointer says it is
            ("assert_tip", _) => {
                let got = self.in_drawn(|window| {
                    let drawn = |t: &test_support::TextSnapshot| t.path().iter().any(|id| id.to_string() == "tooltip-popup");
                    if let Some(tip) = test_support::texts(window).iter().find(|t| drawn(t)) {
                        return Some(tip.text().to_owned());
                    }
                    let at = window.mouse_position();
                    let under = window.elements().into_iter().filter(|e| e.visible() && e.bounds().contains(&at));
                    let own = under.max_by_key(|e| e.path().len())?;
                    own.description().or_else(|| own.label()).map(str::to_owned)
                });
                let got = got.flatten().unwrap_or_default();
                let holds = got == rest;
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
