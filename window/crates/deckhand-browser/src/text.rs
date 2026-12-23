//! Addresses, selectors and page-written text (src/core/commands.odin's browser_url_normalize,
//! src/core/browser_wire.odin, src/browser_agent.odin's masks and agent_selector_ok). All pure.

pub const BLANK: &str = "about:blank";

/// Control characters and line or paragraph separators.
fn breaks_line(c: char) -> bool {
    c < '\u{20}' || ('\u{7f}'..'\u{a0}').contains(&c) || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Characters that do not show, or that reorder text (core.rune_hidden).
fn hidden(c: char) -> bool {
    matches!(c,
        '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{206a}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}'
        | '\u{061c}' | '\u{00ad}' | '\u{180e}' | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// Text for Deckhand's own chrome: line breaks as spaces, nothing invisible or reordering.
pub fn one_line(s: &str) -> String {
    s.chars().filter(|c| !hidden(*c)).map(|c| if breaks_line(c) { ' ' } else { c }).collect()
}

/// All of `s` on one line: what [`one_line`] would leave out or change is spelled out.
pub fn spelled_out(s: &str) -> String {
    s.chars().map(|c| if hidden(c) || breaks_line(c) { c.escape_unicode().to_string() } else { c.to_string() }).collect()
}

/// At most `max` bytes, cut at a character.
pub fn cut(s: &str, max: usize) -> &str {
    &s[..s.floor_char_boundary(max)]
}

// ---- addresses ----

/// What the URL field's text becomes: an address Deckhand opens, or why not.
pub fn normalize(text: &str) -> Result<String, String> {
    const SEARCH: &str = "not a web address (search is not built in yet)";
    let no = |why: &str| Err(why.to_string());
    let foreign = |scheme: &str| Err(format!("Deckhand does not open {scheme}: addresses (http, https and file only)"));
    let t = text.trim();
    if t.is_empty() {
        return no("type a web address");
    }
    if t.contains([' ', '\t', '\n', '\r']) {
        return no(SEARCH);
    }
    let lower = t.to_ascii_lowercase();
    if lower == BLANK {
        return Ok(BLANK.into());
    }
    if let Some(i) = lower.find("://").filter(|i| *i > 0) {
        return match &lower[..i] {
            "http" | "https" | "file" | "deckhand-test" if t.len() == i + 3 => no("the address has nothing after ://"),
            "http" | "https" | "file" | "deckhand-test" => Ok(t.into()),
            scheme => foreign(scheme),
        };
    }
    if let Some(scheme) = ["about", "javascript", "data", "mailto", "chrome"].iter().find(|s| lower.strip_prefix(**s).is_some_and(|r| r.starts_with(':'))) {
        return foreign(scheme);
    }
    // a bare host, maybe with a port and a path
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    let hostport = &lower[..end];
    if hostport.contains('@') {
        return no("not a web address (a user name before @ is not opened from here)");
    }
    let port_ok = |s: &str| s.strip_prefix(':').is_some_and(|d| (1..=5).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()));
    let host = if hostport.starts_with('[') {
        let Some(k) = hostport.find(']') else { return no("not a web address") };
        if hostport.len() > k + 1 && !port_ok(&hostport[k + 1..]) {
            return no("not a web address");
        }
        &hostport[..=k]
    } else if let Some(k) = hostport.find(':') {
        if !port_ok(&hostport[k..]) {
            return no(SEARCH);
        }
        &hostport[..k]
    } else {
        hostport
    };
    if host.is_empty() {
        return no("not a web address");
    }
    let mut local = host == "localhost" || host.ends_with(".localhost") || host == "[::1]" || host.starts_with("127.") || private_ipv4(host);
    // a one-word machine name counts only with a port or a path: "nuc" alone could be a search
    if !local && !host.contains('.') && host.len() <= 63 && (hostport.len() > host.len() || end < t.len()) {
        local = !host.starts_with('-') && !host.ends_with('-') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    }
    if !local {
        let shaped = host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.' || c > '\u{7f}');
        let ipv4 = host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        let tld = host.rsplit('.').next().unwrap_or_default();
        if !shaped || !ipv4 && (tld.len() < 2 || tld.bytes().any(|b| b.is_ascii_digit())) {
            return no(SEARCH);
        }
    }
    Ok(format!("{}{t}", if local { "http://" } else { "https://" }))
}

/// 10.x, 172.16-31.x, 192.168.x, 169.254.x and 100.64-127.x (a tailnet's).
fn private_ipv4(host: &str) -> bool {
    let parts: Vec<Option<u8>> = host.split('.').map(|p| if p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None }).collect();
    matches!(parts[..], [Some(a), Some(b), Some(_), Some(_)]
        if a == 10 || a == 172 && (16..=31).contains(&b) || a == 192 && b == 168 || a == 169 && b == 254 || a == 100 && (64..=127).contains(&b))
}

/// The address without `user:pass@`: what the core's State, the log and agents see.
pub fn public(url: &str) -> String {
    let Some(start) = url.find("://").map(|i| i + 3) else { return url.into() };
    let end = url[start..].find(['/', '?', '#']).map_or(url.len(), |k| start + k);
    match url[start..end].rfind('@') {
        Some(at) => format!("{}{}", &url[..start], &url[start + at + 1..]),
        None => url.into(),
    }
}

/// `public`, for the window's log: its query keeps the keys, not their values, and it has no
/// fragment (core.browser_url_redacted).
pub fn redacted(url: &str) -> String {
    let (head, query) = match url.split('#').next().unwrap_or_default().split_once('?') {
        Some((head, query)) => (head, Some(query)),
        None => (url.split('#').next().unwrap_or_default(), None),
    };
    let mut head = public(head);
    if head.get(..7).is_some_and(|m| m.eq_ignore_ascii_case("mailto:")) {
        if let Some(at) = head.rfind('@') {
            head = format!("{}<redacted>{}", &head[..7], &head[at..]);
        }
    } else if !head.contains("://") {
        // as typed, with no scheme yet
        let end = head.find('/').unwrap_or(head.len());
        if let Some(at) = head[..end].rfind('@') {
            head = head[at + 1..].into();
        }
    }
    match query {
        None => head,
        Some(query) => {
            let parts: Vec<String> = query.split('&').map(|kv| kv.split_once('=').map_or("<redacted>".into(), |(k, _)| format!("{k}=<redacted>"))).collect();
            format!("{head}?{}", parts.join("&"))
        }
    }
}

/// `https://example.com:8443` for any address on it (`file://` for a file).
pub fn origin(url: &str) -> String {
    let Some(i) = url.find("://").filter(|i| *i > 0) else { return url.into() };
    let scheme = url[..i].to_ascii_lowercase();
    if scheme == "file" {
        return "file://".into();
    }
    let host = url[i + 3..].split(['/', '?', '#']).next().unwrap_or_default();
    format!("{scheme}://{}", host.rsplit('@').next().unwrap_or_default().to_lowercase())
}

/// The origin a recording belongs to; "" for a blank page.
pub fn real_origin(url: &str) -> String {
    if url.contains("://") {
        return origin(url);
    }
    match url.split_once(':') {
        Some((scheme, _)) if !scheme.is_empty() && !scheme.eq_ignore_ascii_case("about") => format!("{}:", scheme.to_ascii_lowercase()),
        _ => String::new(),
    }
}

/// An address without its fragment: markers belong to a document, not to a place in it.
pub fn document(url: &str) -> &str {
    url.split('#').next().unwrap_or_default()
}

fn has_scheme(url: &str, scheme: &str) -> bool {
    url.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme))
}

/// Open in default browser: web addresses only (never a local file or app).
pub fn external_ok(url: &str) -> bool {
    has_scheme(url, "http://") || has_scheme(url, "https://")
}

/// A file: address opens from a file: page only.
pub fn file_link_ok(page: &str, link: &str) -> bool {
    !has_scheme(link, "file:") || has_scheme(page, "file:")
}

/// Pages agents may act on: http(s), about:blank and the test pages. Never file: (the user's),
/// chrome:, devtools:, data: or anything else.
pub fn act_allowed(url: &str) -> bool {
    let blank = has_scheme(url, BLANK) && matches!(url.as_bytes().get(BLANK.len()), None | Some(b'#' | b'?'));
    external_ok(url) || has_scheme(url, "deckhand-test://") || blank
}

// ---- what agents may see and ask ----

const SECRET_PARTS: [&str; 13] = ["token", "secret", "sig", "key", "pass", "auth", "session", "credential", "saml", "code", "state", "ticket", "jwt"];

fn secret_param(name: &str) -> bool {
    let bytes = name.as_bytes();
    let (mut plain, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| bytes.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        plain.push(hex.unwrap_or(bytes[i]).to_ascii_lowercase());
        i += if hex.is_some() { 3 } else { 1 };
    }
    let name = String::from_utf8_lossy(&plain);
    name.starts_with("x-amz-") || name.starts_with("x-goog-") || SECRET_PARTS.iter().any(|p| name.contains(p))
}

fn mask_params(part: &str) -> String {
    part.split_inclusive(['&', ';'])
        .map(|piece| {
            let kv = piece.trim_end_matches(['&', ';']);
            match kv.split_once('=') {
                Some((k, v)) if !v.is_empty() && secret_param(k) => format!("{k}=***{}", &piece[kv.len()..]),
                _ => piece.to_string(),
            }
        })
        .collect()
}

/// An address for an agent: no `user:pass@`, and the values of secret-looking parameters as ***,
/// in the query and in the fragment (a hash router's after its `?`).
pub fn masked(url: &str) -> String {
    let url = public(url);
    let (rest, fragment) = url.split_once('#').map_or((url.as_str(), None), |(a, b)| (a, Some(b)));
    let mut out = match rest.split_once('?') {
        Some((head, query)) => format!("{head}?{}", mask_params(query)),
        None => rest.to_string(),
    };
    if let Some(fragment) = fragment {
        out.push('#');
        match fragment.split_once('?') {
            Some((path, query)) => out.push_str(&format!("{path}?{}", mask_params(query))),
            None if fragment.contains('=') => out.push_str(&mask_params(fragment)),
            None => out.push_str(fragment),
        }
    }
    out
}

/// Text with the web addresses in it masked.
pub fn text_masked(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(start) = ["https://", "http://"].iter().filter_map(|p| rest.find(p)).min() {
        out.push_str(&rest[..start]);
        let end = rest[start..].find([' ', '\t', '\r', '\n', '"', '\'', '<', '>', '`', ')', ']', '}']).map_or(rest.len(), |k| start + k);
        out.push_str(&masked(&rest[start..end]));
        rest = &rest[end..];
    }
    out + rest
}

pub const SELECTOR_UNSUPPORTED: &str = r#"only simple selectors: tag names, #ids and .classes, joined by spaces or > (e.g. "main article p", "div.card > a#buy"), or an outline's ref (e.g. "ref=e12"); no attributes, pseudo-classes, escapes, commas, *, + or ~"#;

/// Selectors an agent may use: an outline's `ref=eN`, or tag names, #ids and .classes joined by
/// spaces or `>`: none can ask about a field's value, however it is spelled.
pub fn selector_ok(selector: &str) -> bool {
    let s = selector.trim_matches(' ');
    if let Some(n) = s.strip_prefix("ref=e") {
        return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    }
    let compound = |part: &str| {
        let names = part.find(['#', '.']).unwrap_or(part.len());
        let (tag, mut rest) = part.split_at(names);
        let tag_ok = tag.is_empty() || tag.as_bytes()[0].is_ascii_alphabetic() && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        while !rest.is_empty() {
            let end = rest[1..].find(['#', '.']).map_or(rest.len(), |k| k + 1);
            let name = &rest.as_bytes()[1..end];
            let starts = match name {
                [] => false,
                [b'-', next, ..] => *next != b'-' && !next.is_ascii_digit(),
                [b'-'] => false,
                [first, ..] => !first.is_ascii_digit(),
            };
            if !starts || !name.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
                return false;
            }
            rest = &rest[end..];
        }
        tag_ok && !part.is_empty()
    };
    // `a > b`, `a>b` and `a b`; never an empty side
    !s.is_empty() && s.split('>').all(|side| !side.trim_matches(' ').is_empty() && side.split(' ').filter(|p| !p.is_empty()).all(compound))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_becomes_an_address_or_says_why_not() {
        for (typed, want) in [
            ("example.com", "https://example.com"),
            (" Example.com/Path?q=1 ", "https://Example.com/Path?q=1"),
            ("example.com:8080", "https://example.com:8080"),
            ("localhost:3000", "http://localhost:3000"),
            ("app.localhost", "http://app.localhost"),
            ("127.0.0.1", "http://127.0.0.1"),
            ("[::1]:8080/x", "http://[::1]:8080/x"),
            ("192.168.1.4", "http://192.168.1.4"),
            ("100.64.0.1", "http://100.64.0.1"),
            ("100.128.0.1", "https://100.128.0.1"),
            ("172.32.0.1", "https://172.32.0.1"),
            ("nuc:3001", "http://nuc:3001"),
            ("nuc/", "http://nuc/"),
            ("HTTP://a.b", "HTTP://a.b"),
            ("file:///tmp/a.html", "file:///tmp/a.html"),
            ("deckhand-test://web/a.html", "deckhand-test://web/a.html"),
            ("ABOUT:blank", BLANK),
            ("bücher.example", "https://bücher.example"),
        ] {
            assert_eq!(normalize(typed).as_deref(), Ok(want), "{typed}");
        }
        for bad in [
            "",
            "nuc",
            "two words",
            "http://",
            "ftp://x.y",
            "javascript:alert(1)",
            "about:config",
            "data:text/html,x",
            "chrome:crash",
            "me@evil.com",
            "127.0.0.1@evil.com",
            "a.b1",
            "a.b:99999999",
            "-x:1",
            ".com",
            "x.",
            "[::1",
            "a.c",
        ] {
            assert!(normalize(bad).is_err(), "{bad}");
        }
        assert_eq!(normalize("ftp://x").unwrap_err(), "Deckhand does not open ftp: addresses (http, https and file only)");
    }

    #[test]
    fn credentials_leave_addresses() {
        assert_eq!(public("https://me:pw@a.b/x?u=c@d"), "https://a.b/x?u=c@d");
        assert_eq!(public("https://a.b/@x"), "https://a.b/@x");
        assert_eq!(redacted("https://me:pw@a.b/x?code=1&k&s=2#access_token=9"), "https://a.b/x?code=<redacted>&<redacted>&s=<redacted>");
        assert_eq!(redacted("me:pw@a.b/x"), "a.b/x");
        assert_eq!(redacted("mailto:me@a.b"), "mailto:<redacted>@a.b");
        assert_eq!(masked("https://u:p@a.b/x?q=1&api_key=9;Sig=2&t%6Fken=3#/r?code=4&n=5"), "https://a.b/x?q=1&api_key=***;Sig=***&t%6Fken=***#/r?code=***&n=5");
        assert_eq!(masked("https://a.b/#access_token=1&x=2"), "https://a.b/#access_token=***&x=2");
        assert_eq!(masked("https://a.b/?X-Amz-Date=1&token="), "https://a.b/?X-Amz-Date=***&token=");
        assert_eq!(text_masked("see (https://a.b/?key=1) or http://c.d?x=1"), "see (https://a.b/?key=***) or http://c.d?x=1");
    }

    #[test]
    fn origins() {
        assert_eq!(origin("HTTPS://u@Example.com:8443/x?y@z"), "https://example.com:8443");
        assert_eq!((origin("file:///a"), origin("about:blank")), ("file://".into(), BLANK.to_string()));
        assert_eq!((real_origin(BLANK), real_origin(""), real_origin("data:x"), real_origin("http://A/b")), (String::new(), String::new(), "data:".into(), "http://a".into()));
        assert_eq!(document("http://a/b#c"), "http://a/b");
    }

    #[test]
    fn agents_act_on_web_pages_only() {
        for ok in ["https://a.b", "HTTP://a", "about:blank", "about:blank#x", "deckhand-test://web/a"] {
            assert!(act_allowed(ok), "{ok}");
        }
        for no in ["file:///etc/passwd", "chrome://gpu", "devtools://x", "view-source:http://a", "data:text/html,x", "about:blankx", "javascript:1", ""] {
            assert!(!act_allowed(no), "{no}");
        }
        assert!(external_ok("HTTPS://a") && !external_ok("file:///a") && !external_ok("deckhand-test://a"));
        assert!(file_link_ok("file:///a", "FILE:///b") && !file_link_ok("https://a", "file:///b") && file_link_ok("https://a", "https://b"));
    }

    #[test]
    fn selectors_are_simple() {
        for ok in ["ref=e12", "main article p", "div.card > a#buy", "div>p", ".a.b#c", "h1", "my-tag", "#-x", "._a", " p ", "a  >  b"] {
            assert!(selector_ok(ok), "{ok}");
        }
        for no in [
            "",
            " ",
            "ref=e",
            "ref=ex",
            "ref=e1 p",
            "input[value^=a]",
            "a:hover",
            "*",
            "a,b",
            "a+b",
            "a~b",
            "a|b",
            "#1a",
            ".",
            "a.",
            "#--x",
            "#-1",
            "#-",
            "> a",
            "a >",
            "a >> b",
            "a\\b",
            "a/**/b",
            "1a",
            "a\tb",
            "é",
        ] {
            assert!(!selector_ok(no), "{no}");
        }
    }

    #[test]
    fn chrome_text_is_one_visible_line() {
        assert_eq!(one_line("a\nb\u{202e}c\u{200b}\u{2028}d"), "a bc d");
        assert_eq!(cut("héé", 2), "h");
    }
}
