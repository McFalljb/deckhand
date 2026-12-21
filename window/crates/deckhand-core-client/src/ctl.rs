//! `deckhand --ctl [--wait MS] JSON...` (src/core/ctl.odin): a tiny control-socket client for
//! tests and scripts. Connects to $DECKHAND_SOCKET, says hello with $DECKHAND_TOKEN, then sends
//! each JSON argument in order and prints every line it receives. A plain command object
//! ({"type":"get_state"}) is wrapped in a command envelope; an object with "v" is sent as it is.
//! It waits for each request's reply (and for `finished` when the reply is pending), then keeps
//! printing incoming lines for --wait MS. Exit status 1 if a reply had "ok": false.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use deckhand_wire::msg::PROTOCOL_VERSION;

/// The value at a dotted path in a JSON document, as text: strings bare, numbers and bools as
/// written, "#" = the length of the array or object before it.
pub fn json_path(text: &str, path: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(text) else { return "<invalid json>".into() };
    for part in path.split('.') {
        if part == "#" {
            return match &v {
                serde_json::Value::Array(a) => a.len().to_string(),
                serde_json::Value::Object(o) => o.len().to_string(),
                _ => "<not a list>".into(),
            };
        }
        v = match v {
            serde_json::Value::Object(mut o) => match o.remove(part) {
                Some(x) => x,
                None => return "<missing>".into(),
            },
            serde_json::Value::Array(mut a) => match part.parse::<usize>() {
                Ok(i) if i < a.len() => a.swap_remove(i),
                _ => return "<missing>".into(),
            },
            _ => return "<missing>".into(),
        };
    }
    match v {
        serde_json::Value::String(s) => s,
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => "null".into(),
        _ => "<object>".into(),
    }
}

struct Reader {
    s: UnixStream,
    buf: Vec<u8>,
    closed: bool,
}

impl Reader {
    /// The next line, waiting up to `wait`.
    fn next(&mut self, wait: Duration) -> Option<String> {
        let start = Instant::now();
        loop {
            if let Some(i) = self.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                return Some(String::from_utf8_lossy(&line[..i]).into_owned());
            }
            if self.closed {
                return None;
            }
            let left = wait.checked_sub(start.elapsed()).filter(|d| !d.is_zero())?;
            self.s.set_read_timeout(Some(left)).ok()?;
            let mut chunk = [0u8; 16 * 1024];
            match self.s.read(&mut chunk) {
                Ok(0) => self.closed = true,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
                Err(_) => self.closed = true,
            }
        }
    }
}

/// The socket and token --ctl uses: DECKHAND_SOCKET and DECKHAND_TOKEN, else the old pair
/// (PI_DESK_SOCKET, PI_DESK_TOKEN: a control token copied before 0.2.0, a held session's env).
pub fn ctl_target(get: impl Fn(&str) -> Option<String>) -> Option<(String, String)> {
    let path = get("DECKHAND_SOCKET").unwrap_or_default();
    let token = get("DECKHAND_TOKEN").unwrap_or_default();
    let (path, token) = if path.is_empty() && token.is_empty() { (get("PI_DESK_SOCKET").unwrap_or_default(), get("PI_DESK_TOKEN").unwrap_or_default()) } else { (path, token) };
    (!path.is_empty() && !token.is_empty()).then_some((path, token))
}

/// ctl_main: the exit status. reply_wait: how long each request's reply is waited for (60 s).
pub fn ctl_main(args: &[String], target: Option<(String, String)>, out: &mut dyn Write, err: &mut dyn Write, reply_wait: Duration) -> i32 {
    let Some((path, token)) = target else {
        let _ = writeln!(err, "deckhand --ctl: DECKHAND_SOCKET and DECKHAND_TOKEN must be set (Settings › Copy a control token gives both)");
        return 2;
    };
    let mut rest = args;
    let mut wait_ms = 0u64;
    if rest.len() >= 2 && rest[0] == "--wait" {
        wait_ms = rest[1].parse().unwrap_or(0);
        rest = &rest[2..];
    }
    let s = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(_) => {
            let _ = writeln!(err, "deckhand --ctl: cannot connect to {path}");
            return 1;
        }
    };
    let mut w = match s.try_clone() {
        Ok(w) => w,
        Err(_) => return 1,
    };
    let mut r = Reader { s, buf: Vec::new(), closed: false };
    let mut send = |line: &str, err: &mut dyn Write| -> bool {
        let ok = w.write_all(format!("{line}\n").as_bytes()).is_ok();
        if !ok {
            let _ = writeln!(err, "deckhand --ctl: connection closed");
        }
        ok
    };
    let hello = format!(r#"{{"id":"hello","v":{PROTOCOL_VERSION},"type":"hello","token":{}}}"#, serde_json::to_string(&token).unwrap_or_default());
    if !send(&hello, err) {
        return 1;
    }
    match r.next(Duration::from_secs(5)) {
        Some(line) if json_path(&line, "result.ok") == "true" => {}
        line => {
            let _ = writeln!(err, "deckhand --ctl: hello failed: {}", line.unwrap_or_default());
            return 1;
        }
    }
    let mut status = 0;
    for (i, arg) in rest.iter().enumerate() {
        let Ok(serde_json::Value::Object(obj)) = serde_json::from_str::<serde_json::Value>(arg) else {
            let _ = writeln!(err, "deckhand --ctl: not a JSON object: {arg}");
            return 2;
        };
        let (line, id) = if obj.contains_key("v") {
            (arg.clone(), obj.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string()) // no id: nothing to wait for
        } else {
            let id = format!("c{}", i + 1);
            (format!(r#"{{"id":"{id}","v":{PROTOCOL_VERSION},"type":"command","command":{arg}}}"#), id)
        };
        if !send(&line, err) {
            return 1;
        }
        if id.is_empty() {
            continue;
        }
        // print until our reply, then (if pending) until its finished event
        let mut finish = String::new();
        let start = Instant::now();
        while start.elapsed() < reply_wait {
            let Some(l) = r.next(Duration::from_secs(1).min(reply_wait)) else {
                if r.closed {
                    return 1;
                }
                continue;
            };
            let _ = writeln!(out, "{l}");
            if finish.is_empty() && json_path(&l, "id") == id {
                if json_path(&l, "result.ok") == "false" {
                    status = 1;
                }
                if json_path(&l, "result.pending") != "true" {
                    break;
                }
                finish = json_path(&l, "request_id");
            } else if !finish.is_empty() && json_path(&l, "event") == "finished" && json_path(&l, "request_id") == finish {
                if json_path(&l, "result.ok") == "false" {
                    status = 1;
                }
                break;
            }
        }
    }
    let end = Instant::now();
    while end.elapsed() < Duration::from_millis(wait_ms) {
        match r.next(Duration::from_millis(100)) {
            Some(l) => {
                let _ = writeln!(out, "{l}");
            }
            None if r.closed => break,
            None => {}
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use std::io::BufRead;
    use std::os::unix::net::UnixListener;

    use super::*;

    #[test]
    fn json_paths() {
        let t = r#"{"result":{"ok":true,"n":3,"f":1.5,"s":"x","z":null,"list":[{"a":1},{"a":2}],"o":{}}}"#;
        assert_eq!(json_path(t, "result.ok"), "true");
        assert_eq!(json_path(t, "result.n"), "3");
        assert_eq!(json_path(t, "result.f"), "1.5");
        assert_eq!(json_path(t, "result.s"), "x");
        assert_eq!(json_path(t, "result.z"), "null");
        assert_eq!(json_path(t, "result.list.#"), "2");
        assert_eq!(json_path(t, "result.list.1.a"), "2");
        assert_eq!(json_path(t, "result.list.2.a"), "<missing>");
        assert_eq!(json_path(t, "result.nope"), "<missing>");
        assert_eq!(json_path(t, "result.o"), "<object>");
        assert_eq!(json_path(t, "result.s.#"), "<not a list>");
        assert_eq!(json_path("{", "a"), "<invalid json>");
    }

    #[test]
    fn targets() {
        let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(ctl_target(env(&[("DECKHAND_SOCKET", "/s"), ("DECKHAND_TOKEN", "t")])), Some(("/s".into(), "t".into())));
        assert_eq!(ctl_target(env(&[("PI_DESK_SOCKET", "/o"), ("PI_DESK_TOKEN", "u")])), Some(("/o".into(), "u".into())));
        assert_eq!(ctl_target(env(&[("DECKHAND_SOCKET", "/s"), ("PI_DESK_TOKEN", "u")])), None, "never a mixed pair");
        assert_eq!(ctl_target(env(&[])), None);
    }

    /// A line server that answers the hello, then each request: a pending reply and its finished
    /// for get_state, a failure for anything else.
    fn fake_core(path: std::path::PathBuf) -> std::thread::JoinHandle<Vec<String>> {
        let l = UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut w = s.try_clone().unwrap();
            let mut seen = Vec::new();
            for line in std::io::BufReader::new(s).lines() {
                let line = line.unwrap();
                let id = json_path(&line, "id");
                let reply = match json_path(&line, "type").as_str() {
                    "hello" => format!(r#"{{"id":"{id}","result":{{"ok":true}}}}"#),
                    _ if json_path(&line, "command.type") == "get_state" => {
                        format!(
                            "{{\"event\":\"noise\"}}\n{{\"id\":\"{id}\",\"request_id\":5,\"result\":{{\"ok\":true,\"pending\":true}}}}\n{{\"event\":\"finished\",\"request_id\":5,\"result\":{{\"ok\":true}}}}"
                        )
                    }
                    _ => format!(r#"{{"id":"{id}","result":{{"ok":false,"error":"no"}}}}"#),
                };
                seen.push(line);
                w.write_all(format!("{reply}\n").as_bytes()).unwrap();
            }
            seen
        })
    }

    #[test]
    fn a_session_against_a_fake_core() {
        let dir = tempfile::Builder::new().prefix("dh-ctl").tempdir_in("/tmp").unwrap();
        let sock = dir.path().join("s.sock");
        let core = fake_core(sock.clone());
        let mut out = Vec::new();
        let mut err = Vec::new();
        let args: Vec<String> = vec![r#"{"type":"get_state"}"#.into(), r#"{"id":"raw","v":1,"type":"subscribe"}"#.into()];
        let st = ctl_main(&args, Some((sock.to_string_lossy().into(), "tok".into())), &mut out, &mut err, Duration::from_secs(10));
        assert_eq!(st, 1, "the raw subscribe's reply had ok false");
        let printed = String::from_utf8(out).unwrap();
        assert_eq!(printed.lines().count(), 4, "{printed}"); // noise, pending reply, finished, the refusal
        drop(err);
        let seen = core.join().unwrap();
        assert_eq!(json_path(&seen[0], "token"), "tok");
        assert_eq!(json_path(&seen[1], "type"), "command");
        assert_eq!(json_path(&seen[1], "id"), "c1");
        assert_eq!(seen[2], r#"{"id":"raw","v":1,"type":"subscribe"}"#);
    }

    #[test]
    fn refuses_without_a_target_or_with_bad_json() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(ctl_main(&[], None, &mut out, &mut err, Duration::from_secs(1)), 2);
        assert_eq!(ctl_main(&[], Some(("/nonexistent/x.sock".into(), "t".into())), &mut out, &mut err, Duration::from_secs(1)), 1);
    }
}
