//! The window's command line (src/main.odin's main and app_args_parse), checked before any window
//! opens:
//!
//!   deckhand [--fresh] [--claude] [DIR]       the window (--claude needs DIR)
//!   deckhand --ctl [--wait MS] JSON...        a control-socket client (ctl.rs)
//!   deckhand shot [FLAGS] [OUT.png]           a PNG of the window, drawn off screen. It takes no
//!                                             window link (the core has one, and the newest wins)
//!                                             unless --attach asks for it (no window runs).
//!                                             --panel NAME draws the shell with `ui.NAME` on, with
//!                                             no core at all; --theme, --mode and --size go with
//!                                             either
//!   deckhand check                            the window's own checks: its UI files, bundled and
//!                                             the user's
//!
//! Test builds also take `--print-token script|control`.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppArgs {
    pub dir: Option<String>,
    /// "script" | "control" (test builds only)
    pub token_kind: Option<String>,
    /// --fresh: do not restore the saved workspace
    pub fresh: bool,
    /// --claude DIR: a Claude session there instead of a pi chat
    pub claude: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invocation {
    App(AppArgs),
    /// the arguments after --ctl
    Ctl(Vec<String>),
    Shot(ShotArgs),
    Check,
}

/// `deckhand shot`. What is None was not asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShotArgs {
    pub out: Option<String>,
    /// --attach: over the window's own link, which a running window loses
    pub attach: bool,
    /// --panel: the shell alone, no core (so not with --attach)
    pub panel: Option<String>,
    /// one of THEMES
    pub theme: Option<&'static str>,
    pub dark: Option<bool>,
    /// logical pixels
    pub size: Option<(u32, u32)>,
}

pub const THEMES: [&str; 4] = ["standard", "deckhand", "ghostty", "warm"];
pub const SHOT_SIDE: std::ops::RangeInclusive<u32> = 320..=4096;

fn parse_shot(args: &[String]) -> Option<ShotArgs> {
    /// Each flag once.
    fn set<T>(slot: &mut Option<T>, value: Option<T>) -> Option<()> {
        if slot.is_some() {
            return None;
        }
        *slot = Some(value?);
        Some(())
    }
    let mut a = ShotArgs::default();
    let mut args = args.iter().map(String::as_str);
    while let Some(x) = args.next() {
        match x {
            "--attach" if !a.attach => a.attach = true,
            "--panel" => set(&mut a.panel, args.next().filter(|n| is_panel_name(n)).map(Into::into))?,
            "--theme" => set(&mut a.theme, args.next().and_then(|n| THEMES.into_iter().find(|t| *t == n)))?,
            "--mode" => set(
                &mut a.dark,
                match args.next()? {
                    "dark" => Some(true),
                    "light" => Some(false),
                    _ => None,
                },
            )?,
            "--size" => set(&mut a.size, args.next().and_then(parse_size))?,
            _ if x.starts_with('-') || x.is_empty() => return None,
            _ => {
                a.out = Some(x.into());
                break;
            }
        }
    }
    (args.next().is_none() && !(a.attach && a.panel.is_some())).then_some(a)
}

/// A UI state key's own part: `kit_gallery`.
fn is_panel_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

fn parse_size(text: &str) -> Option<(u32, u32)> {
    let side = |s: &str| s.bytes().all(|c| c.is_ascii_digit()).then(|| s.parse().ok()).flatten().filter(|n| SHOT_SIDE.contains(n));
    let (w, h) = text.split_once('x')?;
    Some((side(w)?, side(h)?))
}

const SHOT_USAGE: &str = "deckhand shot [--attach | --panel NAME] [--theme standard|deckhand|ghostty|warm] [--mode dark|light] [--size WxH] [OUT.png]";

pub fn usage(test_hooks: bool) -> String {
    let token = if test_hooks { " [--print-token script|control]" } else { "" };
    format!("usage: deckhand [--fresh]{token} [--claude] [DIR]   |   deckhand --ctl [--wait MS] JSON...   |   {SHOT_USAGE}   |   deckhand check")
}

/// The arguments after the program's name. None: not a command line this build takes (print
/// `usage` and exit 2).
pub fn parse(args: &[String], test_hooks: bool) -> Option<Invocation> {
    match args.first().map(String::as_str) {
        Some("--ctl") => return Some(Invocation::Ctl(args[1..].to_vec())),
        Some("shot") => return parse_shot(&args[1..]).map(Invocation::Shot),
        Some("check") if args.len() == 1 => return Some(Invocation::Check),
        _ => {}
    }
    let mut a = AppArgs::default();
    let mut i = 0;
    while i < args.len() {
        let x = args[i].as_str();
        if test_hooks && x == "--print-token" && i + 1 < args.len() && (args[i + 1] == "script" || args[i + 1] == "control") {
            a.token_kind = Some(args[i + 1].clone());
            i += 1;
        } else if x == "--fresh" {
            a.fresh = true;
        } else if x == "--claude" {
            a.claude = true;
        } else if x.starts_with('-') || a.dir.is_some() {
            return None;
        } else {
            a.dir = Some(x.to_string());
        }
        i += 1;
    }
    if a.claude && a.dir.is_none() {
        return None;
    }
    Some(Invocation::App(a))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str], hooks: bool) -> Option<Invocation> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), hooks)
    }

    fn app(dir: Option<&str>, fresh: bool, claude: bool, token: Option<&str>) -> Option<Invocation> {
        Some(Invocation::App(AppArgs { dir: dir.map(Into::into), fresh, claude, token_kind: token.map(Into::into) }))
    }

    #[test]
    fn the_command_lines() {
        assert_eq!(p(&[], false), app(None, false, false, None));
        assert_eq!(p(&["/p"], false), app(Some("/p"), false, false, None));
        assert_eq!(p(&["--fresh", "/p"], false), app(Some("/p"), true, false, None));
        assert_eq!(p(&["--claude", "/p"], false), app(Some("/p"), false, true, None));
        assert_eq!(p(&["/p", "--claude", "--fresh"], false), app(Some("/p"), true, true, None));
        assert_eq!(p(&["--claude"], false), None, "--claude needs DIR");
        assert_eq!(p(&["/a", "/b"], false), None, "one DIR");
        assert_eq!(p(&["--nope"], false), None);
        // --print-token: test builds only
        assert_eq!(p(&["--print-token", "script", "/p"], true), app(Some("/p"), false, false, Some("script")));
        assert_eq!(p(&["--print-token", "script", "/p"], false), None);
        assert_eq!(p(&["--print-token", "root"], true), None);
        // --ctl takes the rest as it is
        assert_eq!(p(&["--ctl", "--wait", "100", r#"{"type":"get_state"}"#], false), Some(Invocation::Ctl(vec!["--wait".into(), "100".into(), r#"{"type":"get_state"}"#.into()])));
        assert_eq!(p(&["/p", "--ctl"], false), None, "--ctl only first");
        assert_eq!(p(&["check"], false), Some(Invocation::Check));
        assert_eq!(p(&["check", "x"], false), None);
        assert!(usage(true).contains("--print-token") && !usage(false).contains("--print-token"));
    }

    fn shot(args: &str) -> Option<ShotArgs> {
        let args: Vec<&str> = std::iter::once("shot").chain(args.split_whitespace()).collect();
        match p(&args, false) {
            Some(Invocation::Shot(a)) => Some(a),
            None => None,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn shot_flags_in_any_order_before_the_path() {
        let none = ShotArgs::default();
        assert_eq!(shot(""), Some(none.clone()), "no window link unless asked for");
        assert_eq!(shot("/tmp/a.png"), Some(ShotArgs { out: Some("/tmp/a.png".into()), ..none.clone() }));
        assert_eq!(shot("--attach"), Some(ShotArgs { attach: true, ..none.clone() }));
        assert_eq!(shot("--attach /tmp/a.png"), Some(ShotArgs { out: Some("/tmp/a.png".into()), attach: true, ..none.clone() }));
        let all = ShotArgs { out: Some("g.png".into()), attach: false, panel: Some("kit_gallery".into()), theme: Some("deckhand"), dark: Some(true), size: Some((1440, 960)) };
        assert_eq!(shot("--panel kit_gallery --theme deckhand --mode dark --size 1440x960 g.png"), Some(all.clone()));
        assert_eq!(shot("--size 1440x960 --mode dark --panel kit_gallery --theme deckhand g.png"), Some(all));
        assert_eq!(shot("--mode light --attach --size 320x4096"), Some(ShotArgs { attach: true, dark: Some(false), size: Some((320, 4096)), ..none }));
        for name in THEMES {
            assert_eq!(shot(&format!("--theme {name}")).unwrap().theme, Some(name));
        }
        assert!(["--panel", "--theme", "--mode", "--size", "--attach"].iter().all(|f| usage(false).contains(f)));
    }

    #[test]
    fn shot_refuses_what_it_cannot_draw() {
        for bad in [
            "--x",
            "a b",
            "a.png --attach",
            "--attach --attach",
            "--mode dark --mode light",
            "--attach --panel kit_gallery",
            "--panel",
            "--panel ../x",
            "--panel --attach",
            "--panel Kit",
            "--theme",
            "--theme solarized",
            "--theme Warm",
            "--mode",
            "--mode auto",
            "--size",
            "--size 0x960",
            "--size 319x960",
            "--size 960x4097",
            "--size -960x640",
            "--size +960x640",
            "--size 960",
            "--size 960x",
            "--size x640",
            "--size 960x640x2",
            "--size 960X640",
            "--size 9.5x640",
            "--size 99999999999x640",
        ] {
            assert_eq!(shot(bad), None, "{bad}");
        }
    }
}
