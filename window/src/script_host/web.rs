//! The steps of a script that are about a browser tab's page: the pointer in it, its pixels, and what only its own
//! code can say. The page is the tab's on screen, or one that a pane beside it shows; X and Y are its logical px.
//!
//! `web_open URL|FILE`, `web_waitpaint [MS]`, `web_title TEXT [MS]` (a part of it), `web_pixel X Y RRGGBB [MS]`,
//! `web_click X Y`, `page_rclick X Y`, `annot_move X Y`, `annot_drag X Y X Y`, `web_scroll LINES X Y`,
//! `web_mouse down|up|leave X Y`, `web_js CODE`, `page_crash`, `web_mark`, `web_stats`,
//! `web_assert WHAT VALUE [tab=ID]` ([`BrowserTabs::script_fact`], and what is below), `page_assert file SIZE PATH`,
//! `page_assert menu ROW|ROW` (a menu that is open; --: a line, -: no menu),
//! `annot_assert what|what_not N TEXT` (comment N's label), `annot_assert crop N W H` (its picture, in logical px).

use deckhand_browser::BrowserTabs;
use deckhand_protocol::id::TabId;
use deckhand_surfaces::testing;
use gpui_kit::{Modifiers, MouseButton, MouseExitEvent, ScrollDelta, ScrollEvent, point};

use super::*;

const PAINT_WAIT: Duration = Duration::from_secs(10);
const PAGE_WAIT: Duration = Duration::from_secs(5);
/// A comment's picture is scaled down to this (deckhand-browser's shot.rs).
const CROP_SIDE: f32 = 1024.0;

impl Desk<'_> {
    fn browsers(&self) -> Option<Entity<BrowserTabs>> {
        Some(self.app.read(self.cx).surfaces.as_ref()?.read(self.cx).script_browsers().clone())
    }

    /// The browser tabs, and which of them a step is about.
    fn page(&self) -> Result<(Entity<BrowserTabs>, TabId), String> {
        let browsers = self.browsers().ok_or("the window shows no tabs yet")?;
        let front = self.app.read(self.cx).surfaces.as_ref().and_then(|s| s.read(self.cx).active_tab());
        let tab = browsers.read(self.cx).script_tab(front).ok_or("no browser tab is on screen")?;
        Ok((browsers, tab))
    }

    fn fact(&self, what: &str) -> Result<String, String> {
        let (browsers, tab) = self.page()?;
        browsers.read(self.cx).script_fact(tab, what).ok_or_else(|| format!("a page has no {what:?}"))
    }

    pub(super) fn web_step(&mut self, verb: &str, rest: &str) -> HostStep {
        let args: Vec<&str> = rest.split_whitespace().collect();
        let number = |i: usize| args.get(i).and_then(|n| n.parse::<f32>().ok());
        let most = |i: usize, usual: Duration| number(i).map_or(usual, |ms| Duration::from_millis(ms as u64));
        match verb {
            "web_waitpaint" => {
                self.request_frame();
                let painted = self.fact("painted").and_then(|n| if n == "0" { Err("web_waitpaint: nothing was drawn of the page".into()) } else { Ok(()) });
                return self.wait(most(0, PAINT_WAIT), painted);
            }
            "web_title" => {
                let (want, time) = match rest.rsplit_once(' ').and_then(|(text, ms)| Some((text, ms.parse::<u64>().ok()?))) {
                    Some((text, ms)) => (text, Duration::from_millis(ms)),
                    None => (rest, PAGE_WAIT),
                };
                let is = self.fact("title").and_then(|title| if title.contains(want) { Ok(()) } else { Err(format!("web_title: got {title:?}, want {want:?}")) });
                return self.wait(time, is);
            }
            "web_pixel" => {
                let (Some(x), Some(y), Some(want)) = (number(0), number(1), args.get(2).and_then(|rgb| u32::from_str_radix(rgb, 16).ok())) else {
                    return HostStep::Failed("web_pixel X Y RRGGBB [MS]".into());
                };
                self.request_frame();
                let got = self.page().ok().and_then(|(browsers, tab)| browsers.read(self.cx).script_pixel(tab, (x, y)));
                let near = got.is_some_and(|got| got.iter().zip(&want.to_be_bytes()[1..]).all(|(got, want)| got.abs_diff(*want) <= 8));
                return self.wait(most(3, PAGE_WAIT), if near { Ok(()) } else { Err(format!("web_pixel {rest}: got {got:02x?}")) });
            }
            "web_js" | "page_crash" => {
                let (browsers, tab) = match self.page() {
                    Ok(page) => page,
                    Err(why) => return HostStep::Missing(why),
                };
                let browsers = browsers.read(self.cx);
                if !(if verb == "web_js" { browsers.script_js(tab, rest) } else { browsers.script_crash(tab) }) {
                    return HostStep::Missing("its tab has no page".into());
                }
            }
            "web_mark" => {
                let Some(browsers) = self.browsers() else { return HostStep::Failed("web_mark: the window shows no tabs yet".into()) };
                let pumps = browsers.read(self.cx).script_stats(None).pumps;
                browsers.update(self.cx, |tabs, _| tabs.script_mark());
                self.app.update(self.cx, |app, _| app.script.pumps = pumps);
            }
            "web_stats" => {
                let (browsers, tab) = match self.page() {
                    Ok(page) => page,
                    Err(why) => return HostStep::Failed(why),
                };
                let s = browsers.read(self.cx).script_stats(Some(tab));
                let path = if s.gpu > 0 { "OnAcceleratedPaint" } else { "OnPaint" };
                println!(
                    "[browser] stats: paint path {path} (gpu frames {}, cpu frames {}, dropped {}); first paint {:.0} ms after its browser; pumps {}",
                    s.gpu, s.cpu, s.dropped, s.first_ms, s.pumps
                );
            }
            "web_click" | "page_rclick" | "annot_move" | "annot_drag" | "web_scroll" | "web_mouse" => {
                let first = usize::from(matches!(verb, "web_scroll" | "web_mouse"));
                let (Some(x), Some(y)) = (number(first), number(first + 1)) else { return HostStep::Failed(format!("{verb}: where?")) };
                self.request_frame();
                let place = |desk: &Self, at| desk.page().and_then(|(browsers, tab)| browsers.read(desk.cx).script_point(tab, at).ok_or_else(|| "its page is not laid out".into()));
                let at = match place(self, (x, y)) {
                    Ok(at) => at,
                    Err(why) => return HostStep::Missing(why),
                };
                let (none, left) = (Modifiers::default(), MouseButton::Left);
                match (verb, args[0]) {
                    ("annot_move", _) => self.move_to(at, None, none),
                    ("annot_drag", _) => {
                        let Some(to) = number(2).zip(number(3)).and_then(|to| place(self, to).ok()) else { return HostStep::Failed("annot_drag X Y X Y".into()) };
                        self.move_to(at, None, none);
                        self.press_at(at, left, none, 1);
                        for part in [0.5, 1.0] {
                            self.move_to(at + (to - at) * part, Some(left), none);
                        }
                        self.release_at(to, left, none, 1);
                    }
                    ("web_scroll", lines) => {
                        let Ok(lines) = lines.parse() else { return HostStep::Failed("web_scroll LINES X Y".into()) };
                        self.event(PlatformInput::Scroll(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0.0, lines)), ..Default::default() }));
                    }
                    ("web_mouse", "down") => self.press_at(at, left, none, 1),
                    ("web_mouse", "up") => self.release_at(at, left, none, 1),
                    ("web_mouse", "leave") => self.event(PlatformInput::MouseExited(MouseExitEvent { position: at, pressed_button: None, modifiers: none })),
                    ("web_mouse", _) => return HostStep::Failed("web_mouse down|up|leave X Y".into()),
                    _ => {
                        let button = if verb == "web_click" { left } else { MouseButton::Right };
                        self.move_to(at, None, none);
                        self.press_at(at, button, none, 1);
                        self.release_at(at, button, none, 1);
                    }
                }
            }
            _ => return HostStep::Unknown,
        }
        HostStep::Done
    }

    pub(super) fn web_check(&mut self, verb: &str, rest: &str) -> Option<Result<String, String>> {
        let (what, want) = rest.split_once(' ').unwrap_or((rest, ""));
        Some(match verb {
            "web_assert" => self.web_assert(what, want),
            "page_assert" if what == "menu" => {
                let rows: Vec<_> = self.nodes("popup-menu/items/*").iter().map(|row| row.label().filter(|label| !label.is_empty()).unwrap_or("--").to_owned()).collect();
                let got = if rows.is_empty() { "-".into() } else { rows.join("|") };
                if got == want { Ok(got) } else { Err(format!("page_assert menu: got {got:?}, want {want:?}")) }
            }
            "page_assert" if what == "file" => {
                let (size, path) = want.split_once(' ').unwrap_or((want, ""));
                let got = std::fs::metadata(path).map_or_else(|e| e.to_string(), |file| file.len().to_string());
                if got == size { Ok(format!("{path}: {got} bytes")) } else { Err(format!("{path}: got {got}, want {size} bytes")) }
            }
            "annot_assert" => self.comment_check(what, want),
            _ => return None,
        })
    }

    fn web_assert(&mut self, what: &str, want: &str) -> Result<String, String> {
        self.request_frame();
        let (want, tab) = match want.rsplit_once("tab=") {
            Some((want, tab)) => (want.trim_end(), Some(tab.parse::<TabId>().map_err(|_| format!("no tab {tab:?}"))?)),
            None => (want, None),
        };
        let browsers = self.browsers().ok_or("the window shows no tabs yet")?;
        let most = |got: u64| if want.parse::<u64>().is_ok_and(|want| got <= want) { Ok(format!("{what}: {got}, at most {want}")) } else { Err(format!("{what}: got {got}, want at most {want}")) };
        let got = match what {
            "freed" => {
                let (tabs, left) = (browsers.read(self.cx).tab_ids().count(), testing::totals());
                return if tabs == 0 && left == Default::default() { Ok("no page, frame or channel is left".into()) } else { Err(format!("{tabs} pages, and {left:?} of their frames are left")) };
            }
            "inflight_writes" => testing::inflight_writes().to_string(),
            "pumps_max" => return most(browsers.read(self.cx).script_stats(None).pumps - self.app.read(self.cx).script.pumps),
            _ => {
                let (fact, limited) = what.strip_suffix("_max").map_or((what, false), |fact| (fact, true));
                let tab = tab.map_or_else(|| self.page().map(|(_, tab)| tab), Ok)?;
                let got = browsers.read(self.cx).script_fact(tab, fact).ok_or_else(|| format!("tab {tab} has no {fact:?}"))?;
                if limited {
                    return most(got.parse().map_err(|_| format!("{fact} is {got:?}, no number"))?);
                }
                if got.is_empty() { "-".into() } else { got }
            }
        };
        if got == want { Ok(format!("{what} = {got}")) } else { Err(format!("{what}: got {got:?}, want {want:?}")) }
    }

    /// Of a pending comment of the session on screen, counted from 1.
    fn comment_check(&mut self, what: &str, rest: &str) -> Result<String, String> {
        let (n, want) = rest.split_once(' ').unwrap_or((rest, ""));
        let state = self.state();
        let session = state["open_sessions"].as_array().into_iter().flatten().find(|s| s["id"] == state["current_session"]);
        let comment = session.zip(n.parse::<usize>().ok()).and_then(|(s, n)| s["comments"].get(n.checked_sub(1)?)).ok_or_else(|| format!("there is no comment {n}"))?;
        match what {
            "what" | "what_not" => {
                let label = comment["what"].as_str().unwrap_or_default();
                if label.contains(want) == (what == "what") { Ok(format!("comment {n} is {label:?}")) } else { Err(format!("comment {n} is {label:?}; {what} {want:?}")) }
            }
            "crop" => {
                let path = comment["crop"].as_str().unwrap_or_default();
                let (w, h) = image::image_dimensions(path).map_err(|e| format!("comment {n}'s picture {path:?}: {e}"))?;
                let scale = self.in_window(|window, _| window.scale_factor()).unwrap_or(1.0);
                let sides: Vec<f32> = want.split_whitespace().filter_map(|n| n.parse::<f32>().ok()).map(|side| side * scale).collect();
                let [ww, wh] = sides[..] else { return Err("annot_assert crop N W H".into()) };
                let fit = (CROP_SIDE / ww.max(wh)).min(1.0);
                if (w as f32 - ww * fit).abs() <= 2.0 && (h as f32 - wh * fit).abs() <= 2.0 {
                    Ok(format!("comment {n}'s picture is {w}x{h} px"))
                } else {
                    Err(format!("comment {n}'s picture is {w}x{h} px, want {}x{}", ww * fit, wh * fit))
                }
            }
            _ => Err(format!("annot_assert has no {what:?}")),
        }
    }
}
