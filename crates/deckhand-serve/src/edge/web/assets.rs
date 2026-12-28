//! Only the page's public entry points and flat, strictly typed assets are addressable.

use sha2::{Digest, Sha256};

use super::http::Reply;

const FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/web.rs"));
const MISSING: &[u8] = b"<!doctype html><title>Deckhand</title><p>This build doesn't include the web client. Build web/dist, then rebuild Deckhand.</p>";

pub(super) fn get(path: &str, etags: &str, accepts: &str) -> Option<Reply> {
    serve(FILES, path, etags, accepts)
}

fn serve(files: &[(&str, &'static [u8])], path: &str, etags: &str, accepts: &str) -> Option<Reply> {
    let file = |name: &str| files.iter().find(|(key, _)| *key == name).map(|(_, bytes)| *bytes);
    let name = match path {
        "/" | "/index.html" => "index.html",
        "/sw.js" | "/manifest.webmanifest" | "/apple-touch-icon.png" | "/icon-192.png" => &path[1..],
        _ => path.strip_prefix("/assets/")?,
    };
    if name.starts_with('.') || name.len() > 128 || !name.bytes().all(|ch| ch.is_ascii_alphanumeric() || b"._-".contains(&ch)) {
        return None;
    }
    let (base, extension) = name.rsplit_once('.')?;
    let mime = match extension {
        "html" if name == "index.html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "wasm" => "application/wasm",
        _ => return None,
    };
    let data = file(name).or_else(|| (name == "index.html").then_some(MISSING))?;
    let mut reply = Reply::new(200, mime, data);
    reply.cache = "no-cache";
    if path == "/sw.js" {
        reply.extra.push_str("Service-Worker-Allowed: /\r\n");
    }
    if base.rsplit_once('.').is_some_and(|(_, hash)| hash.len() >= 10 && hash.bytes().all(|b| b.is_ascii_hexdigit())) {
        reply.cache = "public, max-age=31536000, immutable";
    } else {
        let tag = format!("\"{}\"", deckhand_protocol::text::Sha256(Sha256::digest(data).into()));
        reply.extra.push_str(&format!("ETag: {tag}\r\n"));
        if etags.split(',').map(str::trim).any(|t| t == "*" || t.trim_start_matches("W/") == tag) {
            reply.status = 304;
            reply.body = Default::default();
        }
    }
    if path.starts_with("/assets/")
        && let Some(bytes) = file(&format!("{name}.gz"))
    {
        reply.extra.push_str("Vary: Accept-Encoding\r\n");
        let allows = |what: &str| {
            accepts.split(',').find_map(|part| {
                let (kind, q) = part.split_once(';').unwrap_or((part, "q=1"));
                kind.trim().eq_ignore_ascii_case(what).then(|| q.trim().strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()).is_some_and(|n| n > 0.))
            })
        };
        if reply.status == 200 && allows("gzip").or_else(|| allows("*")).unwrap_or(false) {
            reply.extra.push_str("Content-Encoding: gzip\r\n");
            reply.body = bytes.into();
        }
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_edge_only_public_files_have_routes_and_only_hashes_are_immutable() {
        let files: &[(&str, &[u8])] =
            &[("sw.js", b"worker"), ("app.0123456789.js", b"app"), ("app.0123456789.js.gz", b"packed"), ("../app.js", b"private"), (".private.js", b"private"), ("other.bin", b"private")];
        let worker = serve(files, "/sw.js", "*", "").unwrap();
        assert_eq!(worker.status, 304);
        assert!(worker.extra.contains("Service-Worker-Allowed: /\r\n") && worker.body.is_empty());
        assert_eq!(worker.cache, "no-cache");
        for (accept, body) in [("gzip", &b"packed"[..]), ("*, gzip;q=0", b"app")] {
            let app = serve(files, "/assets/app.0123456789.js", "", accept).unwrap();
            assert!(app.cache.contains("immutable"));
            assert_eq!(app.body.as_ref(), body);
        }
        for path in ["/assets/../app.js", "/assets/.private.js", "/assets/other.bin", "/assets/app.0123456789.js.gz"] {
            assert!(serve(files, path, "", "").is_none());
        }
    }
}
