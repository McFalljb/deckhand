//! The window's command line (src/main.odin's main and app_args_parse), checked before any window
//! opens:
//!
//!   deckhand [--fresh] [--claude] [DIR]       the window (--claude needs DIR)
//!   deckhand --ctl [--wait MS] JSON...        a control-socket client (ctl.rs)
//!   deckhand shot [--attach] [OUT.png]        a PNG of the window, drawn off screen. It takes no
//!                                             window link (the core has one, and the newest wins)
//!                                             unless --attach asks for it (no window runs)
//!   deckhand check                            the window's own checks (W0-C, W2-B)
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
    Shot {
        out: Option<String>,
        /// --attach: over the window's own link, which a running window loses
        attach: bool,
    },
    Check,
}

pub fn usage(test_hooks: bool) -> &'static str {
    if test_hooks {
        "usage: deckhand [--fresh] [--print-token script|control] [--claude] [DIR]   |   deckhand --ctl [--wait MS] JSON...   |   deckhand shot [--attach] [OUT.png]   |   deckhand check"
    } else {
        "usage: deckhand [--fresh] [--claude] [DIR]   |   deckhand --ctl [--wait MS] JSON...   |   deckhand shot [--attach] [OUT.png]   |   deckhand check"
    }
}

/// The arguments after the program's name. None: not a command line this build takes (print
/// `usage` and exit 2).
pub fn parse(args: &[String], test_hooks: bool) -> Option<Invocation> {
    match args.first().map(String::as_str) {
        Some("--ctl") => return Some(Invocation::Ctl(args[1..].to_vec())),
        Some("shot") => {
            let attach = args.get(1).is_some_and(|x| x == "--attach");
            return match &args[1 + attach as usize..] {
                [] => Some(Invocation::Shot { out: None, attach }),
                [out] if !out.starts_with('-') => Some(Invocation::Shot { out: Some(out.clone()), attach }),
                _ => None,
            };
        }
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
        // shot and check
        assert_eq!(p(&["shot"], false), Some(Invocation::Shot { out: None, attach: false }), "no window link unless asked for");
        assert_eq!(p(&["shot", "/tmp/a.png"], false), Some(Invocation::Shot { out: Some("/tmp/a.png".into()), attach: false }));
        assert_eq!(p(&["shot", "--attach"], false), Some(Invocation::Shot { out: None, attach: true }));
        assert_eq!(p(&["shot", "--attach", "/tmp/a.png"], false), Some(Invocation::Shot { out: Some("/tmp/a.png".into()), attach: true }));
        assert_eq!(p(&["shot", "--attach", "--attach"], false), None);
        assert_eq!(p(&["--attach", "/p"], false), None, "shot's only");
        assert_eq!(p(&["shot", "--x"], false), None);
        assert_eq!(p(&["shot", "a", "b"], false), None);
        assert_eq!(p(&["check"], false), Some(Invocation::Check));
        assert_eq!(p(&["check", "x"], false), None);
        assert!(usage(true).contains("--print-token") && !usage(false).contains("--print-token"));
    }
}
