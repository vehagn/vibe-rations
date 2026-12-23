//! The server's HTTP: what a request is answered with ([`Reply`], or an [`Error`]) and how
//! that is sent, a request's target and query read, and the paths, tags and content types of
//! the files it serves. Nothing here knows of runs.

use std::collections::BTreeMap;
use std::fs::File;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Component as PathPart, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use tiny_http::{Header, Request, Response};

use crate::image::Map;

/// An HTTP error: status code and message.
#[derive(Debug)]
pub(super) struct Error(pub(super) u16, pub(super) String);

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Error(400, format!("{e:#}"))
    }
}

/// An error of the server's own, such as a file it can't write.
pub(super) fn internal(e: impl std::fmt::Display) -> Error {
    Error(500, e.to_string())
}

pub(super) fn not_found(what: &str) -> Error {
    Error(404, format!("no {what}"))
}

pub(super) fn conflict(message: impl Into<String>) -> Error {
    Error(409, message.into())
}

/// What to send back.
pub(super) enum Reply {
    Json(serde_json::Value),
    Bytes(&'static str, Vec<u8>, Vec<(&'static str, String)>),
    /// A file, with its content type and the headers it takes besides.
    File(File, &'static str, Vec<(&'static str, String)>),
    /// The page's file the client has, by its ETag.
    NotModified(String),
}

impl Reply {
    /// `value` as JSON.
    pub(super) fn json(value: &impl Serialize) -> Reply {
        Reply::Json(serde_json::to_value(value).expect("the server's answers serialise"))
    }

    /// A run's file or output: data, never a page of the server's origin ([`data_type`]).
    /// Opened by itself (a link, a tab) it is sandboxed, so that nothing in it runs as the
    /// server's page would, and saved rather than shown.
    pub(super) fn data(file: File, kind: &'static str) -> Reply {
        let apart = vec![
            ("Content-Security-Policy", "sandbox".into()),
            ("Content-Disposition", "attachment".into()),
        ];
        Reply::File(file, kind, apart)
    }

    /// The status it is sent with.
    pub(super) fn code(&self) -> u16 {
        match self {
            Reply::NotModified(_) => 304,
            _ => 200,
        }
    }

    pub(super) fn send(self, request: Request) -> io::Result<()> {
        match self {
            Reply::Json(v) => respond(
                request,
                200,
                "application/json",
                v.to_string().into_bytes(),
                vec![],
            ),
            Reply::Bytes(kind, body, headers) => respond(request, 200, kind, body, headers),
            Reply::File(file, kind, headers) => {
                request.respond(with_headers(Response::from_file(file), kind, headers))
            }
            Reply::NotModified(tag) => {
                // No Content-Type: a cache takes the 304's headers into the response it keeps.
                let mut response = Response::empty(304);
                for (name, value) in [("ETag", tag.as_str()), ("Cache-Control", "no-cache")] {
                    if let Ok(h) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
                        response.add_header(h);
                    }
                }
                request.respond(response)
            }
        }
    }
}

/// The authority of a request target in absolute form (`http://host:port/path?query`, RFC 9112
/// §3.2.2), which a server must accept, and whose authority, not Host, says where the request
/// is addressed; and the path and query that follow it (`/` for none). A target in origin form
/// (`/path?query`, what clients send a server that isn't a proxy) has none and is all path.
pub(super) fn absolute(target: &str) -> (Option<&str>, &str) {
    for scheme in ["http://", "https://"] {
        let Some(rest) = target
            .get(..scheme.len())
            .filter(|s| s.eq_ignore_ascii_case(scheme))
            .map(|_| &target[scheme.len()..])
        else {
            continue;
        };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let path = match &rest[end..] {
            "" => "/",
            p => p,
        };
        return (Some(&rest[..end]), path);
    }
    (None, target)
}

/// What `f` answers, or a 500 if it panics, so that the client hears why and the server goes on
/// (with the locks it held taken back by [`lock`]).
pub(super) fn guarded(f: impl FnOnce() -> Result<Reply, Error>) -> Result<Reply, Error> {
    panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("a panic");
        Err(Error(500, format!("the server failed: {message}")))
    })
}

pub(super) fn respond(
    request: Request,
    code: u16,
    kind: &'static str,
    body: Vec<u8>,
    headers: Vec<(&'static str, String)>,
) -> io::Result<()> {
    let response = with_headers(Response::from_data(body), kind, headers).with_status_code(code);
    request.respond(response)
}

/// The content type, the extra headers, and those every response gets: cross-origin isolation
/// (the page's threads need it), revalidation before any reuse (`no-cache`, unless the extra
/// headers say otherwise; the page's files carry ETags, so that costs a 304), no sniffing.
fn with_headers<R: io::Read>(
    mut response: Response<R>,
    kind: &str,
    extra: Vec<(&'static str, String)>,
) -> Response<R> {
    let cached = extra.iter().any(|(name, _)| *name == "Cache-Control");
    let fixed = [
        ("Content-Type", kind.to_string()),
        ("Cross-Origin-Opener-Policy", "same-origin".into()),
        ("Cross-Origin-Embedder-Policy", "require-corp".into()),
        ("X-Content-Type-Options", "nosniff".into()),
    ];
    let revalidated = (!cached).then(|| ("Cache-Control", "no-cache".to_string()));
    for (name, value) in fixed.into_iter().chain(revalidated).chain(extra) {
        if let Ok(h) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(h);
        }
    }
    response
}

/// Raw values' content type: little-endian 32-bit floats, nothing else.
pub(super) const F32: &str = "application/octet-stream";

/// Values as little-endian 32-bit floats, as a Float32Array reads them.
pub(super) fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A relative path with no way out of the directory it is joined to.
pub(super) fn relative(path: &str) -> Result<PathBuf, Error> {
    let p = Path::new(path);
    let ok = !path.is_empty() && p.components().all(|c| matches!(c, PathPart::Normal(_)));
    if ok {
        Ok(p.to_path_buf())
    } else {
        Err(Error(
            400,
            format!("{path} must be a relative path inside the run"),
        ))
    }
}

/// `rel` under `root`, refusing anything that would leave it.
pub(super) fn inside(root: &Path, rel: &str) -> Result<PathBuf, Error> {
    Ok(root.join(relative(rel)?))
}

/// A file's ETag: its length and modification time, which change with every build of the
/// page (a new image), so a client's copy is current if its tag is.
pub(super) fn etag(file: &File) -> Option<String> {
    let meta = file.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("\"{:x}-{:x}\"", meta.len(), modified.as_nanos()))
}

/// Whether the request's If-None-Match names `tag` (or any tag, `*`), weak or not.
pub(super) fn has_tag(request: &Request, tag: &str) -> bool {
    request
        .headers()
        .iter()
        .filter(|h| h.field.equiv("If-None-Match"))
        .flat_map(|h| h.value.as_str().split(','))
        .map(|t| t.trim())
        .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag)
}

/// What a run's file is served as: a client's upload, named as its configuration names it
/// (`vp.html` as well as `vp.npy`), so never as a page or a picture that runs a script
/// (HTML, SVG) from the server's origin: a TOML file (an inversion's true model) as text, the
/// rest as bytes.
pub(super) fn data_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("toml") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub(super) fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("toml") | Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// A request's query: its keys with their values.
pub(super) struct Query(BTreeMap<String, String>);

impl Query {
    /// A query string read as a form writes one: a + is a space, and the rest
    /// percent-decoded.
    pub(super) fn parse(query: &str) -> Query {
        let value = |s: &str| decode(&s.replace('+', " "));
        let pairs = query.split('&').filter(|p| !p.is_empty()).map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (value(k), value(v))
        });
        Query(pairs.collect())
    }

    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// A key's value, or `default` where the request gives none.
    pub(super) fn text<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.get(key).unwrap_or(default)
    }

    /// A flag: true for `true` or `1`.
    pub(super) fn flag(&self, key: &str) -> bool {
        matches!(self.get(key), Some("true" | "1"))
    }

    pub(super) fn number(&self, key: &str, default: f64) -> Result<f64, Error> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => v
                .parse()
                .map_err(|_| Error(400, format!("{key} must be a number"))),
        }
    }

    /// A count or an index, a whole number from 0: `-1`, `1.7` and `nan` are refused, where
    /// they were once read as 0, 1 and 0 and drew another plane than was asked for.
    pub(super) fn whole(&self, key: &str, default: usize) -> Result<usize, Error> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => v
                .parse()
                .map_err(|_| Error(400, format!("{key} must be a whole number, 0 or more"))),
        }
    }

    /// Whether a picture is asked for as values (`format=f32`) rather than a PNG (`png`, the
    /// default).
    pub(super) fn raw(&self) -> Result<bool, Error> {
        match self.get("format") {
            None | Some("png") => Ok(false),
            Some("f32") => Ok(true),
            Some(other) => Err(Error(
                400,
                format!("unknown format {other}; use png or f32"),
            )),
        }
    }

    /// The colour map a picture asks for (`map`): classic unless it names another.
    pub(super) fn map(&self) -> Result<Map, Error> {
        match self.get("map") {
            None => Ok(Map::Classic),
            Some(name) => Map::parse(name).map_err(|e| Error(400, e.to_string())),
        }
    }
}

/// Percent-decoding, as a path's parts take it: a + there is a plus sign (RFC 3986), so a
/// file named `vp+10.npy` is found under its name. An escape is a % and two hexadecimal
/// digits; anything else stands for itself.
pub(super) fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let escaped = match b[i..] {
            [b'%', high, low, ..] => digit(high).zip(digit(low)).map(|(h, l)| 16 * h + l),
            _ => None,
        };
        out.push(escaped.unwrap_or(b[i]));
        i += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A target in absolute form is the server's authority and a path, which is `/` if it
    /// says none; one in origin form is all path.
    #[test]
    fn splits_a_target_in_absolute_form() {
        assert_eq!(absolute("/api/runs?x=1"), (None, "/api/runs?x=1"));
        assert_eq!(absolute("*"), (None, "*"));
        assert_eq!(
            absolute("http://localhost:8088/api/runs?x=1"),
            (Some("localhost:8088"), "/api/runs?x=1")
        );
        assert_eq!(absolute("HTTPS://[::1]:1"), (Some("[::1]:1"), "/"));
        assert_eq!(absolute("http://a?x"), (Some("a"), "?x"));
        assert_eq!(absolute("http:/a"), (None, "http:/a"));
    }

    /// A + is a space in a query, as forms write one, and itself in a path; an escaped one is
    /// a plus in both.
    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(decode("a%20b+c"), "a b+c");
        assert_eq!(decode("%2b%2B"), "++");
        for itself in ["100%", "%zz", "%4", "%+f", "%-1"] {
            assert_eq!(decode(itself), itself);
        }
        let query = Query::parse("a=1&b=x%2Fy&c+d=e+f%2Bg&on=1&off=0");
        assert_eq!(query.get("b"), Some("x/y"));
        assert_eq!(query.get("c d"), Some("e f+g"));
        assert_eq!(query.text("a", "2"), "1");
        assert_eq!(query.text("none", "2"), "2");
        assert!(query.flag("on") && !query.flag("off") && !query.flag("none"));
    }

    #[test]
    fn keeps_paths_inside() {
        assert!(relative("models/vp.npy").is_ok());
        for bad in ["../etc/passwd", "/etc/passwd", "a/../../b", ""] {
            assert!(relative(bad).is_err(), "{bad}");
        }
    }

    /// A handler's panic answers 500 with its message, instead of dropping the request.
    #[test]
    fn a_panic_in_a_request_answers_500() {
        match guarded(|| panic!("drawing went wrong")) {
            Err(Error(500, m)) => assert!(m.contains("drawing went wrong"), "{m}"),
            _ => panic!("a panic should answer 500"),
        }
        let index = 3;
        match guarded(|| panic!("plane {index} is wrong")) {
            Err(Error(500, m)) => assert!(m.contains("plane 3 is wrong"), "{m}"),
            _ => panic!("a panic should answer 500"),
        }
        assert!(matches!(
            guarded(|| Ok(Reply::NotModified("x".into()))),
            Ok(Reply::NotModified(_))
        ));
    }

    #[test]
    fn serves_the_page_with_isolation_headers() {
        assert_eq!(content_type(Path::new("x.wasm")), "application/wasm");
        assert_eq!(content_type(Path::new("app.js")), "text/javascript");
    }
}
