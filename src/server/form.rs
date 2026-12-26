//! A request's body read: a configuration as text, or a form of a configuration and the
//! model files it names (`multipart/form-data`), up to a limit.

use std::io;

use tiny_http::Request;

use super::http::Error;
use crate::memory;

/// The most a configuration sent alone may be (a new run's, an estimate's), held in memory
/// while it is read. The largest example is 3 KiB, and a receiver listed by itself about 60
/// bytes, so a quarter of a million fit.
pub const CONFIG_LIMIT: u64 = 16 << 20;

/// A configuration sent as the body, UTF-8 TOML. Refused (413) over [`CONFIG_LIMIT`], before
/// reading it when the client says how long it is, as [`plan_body`] refuses a plan.
pub(super) fn body_text(request: &mut Request) -> Result<String, Error> {
    if let Some(len) = request.body_length()
        && len as u64 > CONFIG_LIMIT
    {
        return Err(too_large(Some(len as u64), CONFIG_LIMIT, CONFIG_TAKES));
    }
    read_text(request.as_reader(), CONFIG_LIMIT)
}

/// What a configuration's limit is, after "the request is … over the …".
const CONFIG_TAKES: &str = "a configuration may be";

/// [`body_text`]'s reading, of at most `limit` bytes.
fn read_text(body: impl io::Read, limit: u64) -> Result<String, Error> {
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut body.take(limit + 1), &mut bytes).map_err(unreadable)?;
    if bytes.len() as u64 > limit {
        return Err(too_large(None, limit, CONFIG_TAKES));
    }
    String::from_utf8(bytes).map_err(|_| Error(400, "the configuration isn't UTF-8".into()))
}

/// A file by its name, as [`Files::Memory`] holds them.
type Named = (String, Vec<u8>);

/// The most a plan request may carry, its configuration and model files together: it holds
/// them in memory while it plans. A model larger than that is planned where its files are,
/// with `vibe-rations plan`.
pub const PLAN_LIMIT: u64 = 1 << 30;

/// A plan request's configuration and model files ([`Files::Memory`]): the body is the TOML,
/// or multipart/form-data (a browser's `FormData`, `curl -F`) with the TOML in a part named
/// `config` and each model file in a part named as the configuration names it. Refused (413)
/// over [`PLAN_LIMIT`], before reading it when the client says how long it is (and before a
/// client that asks whether to send it, as curl does for a large one, has sent it).
pub(super) fn plan_body(request: &mut Request) -> Result<(String, Vec<Named>), Error> {
    let boundary = match request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
    {
        Some(h) => form_boundary(h.value.as_str())?,
        None => None,
    };
    if let Some(len) = request.body_length()
        && len as u64 > PLAN_LIMIT
    {
        return Err(too_large(Some(len as u64), PLAN_LIMIT, PLAN_TAKES));
    }
    read_plan(request.as_reader(), boundary.as_deref(), PLAN_LIMIT)
}

/// [`plan_body`]'s reading, of at most `limit` bytes: the configuration and the files.
fn read_plan(
    body: impl io::Read,
    boundary: Option<&str>,
    limit: u64,
) -> Result<(String, Vec<Named>), Error> {
    let mut body = io::BufReader::with_capacity(1 << 16, body.take(limit + 1));
    let parts = match boundary {
        None => {
            let mut text = Vec::new();
            io::Read::read_to_end(&mut body, &mut text)
                .map(|_| vec![("config".to_string(), text)])
                .map_err(unreadable)
        }
        Some(boundary) => multipart(&mut body, boundary),
    };
    // Over the limit, the form was cut short: that is the error to give.
    if body.get_ref().limit() == 0 {
        return Err(too_large(None, limit, PLAN_TAKES));
    }
    let mut config = None;
    let mut files = Vec::new();
    for (name, content) in parts? {
        if name != "config" {
            files.push((name, content));
        } else if config.is_some() {
            return Err(Error(400, "the form has two parts named config".into()));
        } else {
            let text = String::from_utf8(content)
                .map_err(|_| Error(400, "the configuration isn't UTF-8".into()))?;
            config = Some(text);
        }
    }
    let config =
        config.ok_or_else(|| Error(400, "the form has no part named config, the TOML".into()))?;
    Ok((config, files))
}

fn unreadable(e: io::Error) -> Error {
    Error(400, format!("reading the request: {e}"))
}

/// What a plan's limit is, after "the request is … over the …".
const PLAN_TAKES: &str = "a plan takes: it holds the configuration and its model files in \
                          memory; plan a larger model where its files are, with `vibe-rations \
                          plan`";

/// 413: a request over `limit` bytes, `len` of them if the client said; `takes` says what
/// the limit is.
fn too_large(len: Option<u64>, limit: u64, takes: &str) -> Error {
    let size = match len {
        Some(len) => {
            let [len, limit] = memory::human_pair(len, limit);
            format!("{len}, over the {limit}")
        }
        None => format!("over the {}", memory::human(limit)),
    };
    Error(413, format!("the request is {size} {takes}"))
}

/// The boundary of a `multipart/form-data` content type; none for another type.
fn form_boundary(kind: &str) -> Result<Option<String>, Error> {
    let mut params = kind.split(';').map(str::trim);
    if !params
        .next()
        .is_some_and(|t| t.eq_ignore_ascii_case("multipart/form-data"))
    {
        return Ok(None);
    }
    params
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("boundary"))
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .filter(|b| !b.is_empty())
        .map(Some)
        .ok_or_else(|| Error(400, "the form's Content-Type has no boundary".into()))
}

/// The parts of a `multipart/form-data` body (RFC 7578), read as it arrives: each one's name,
/// from its Content-Disposition, and its bytes, which go straight into a buffer of their own,
/// so a form takes the memory of its parts and no more. A browser escapes `"`, CR and LF in a
/// name as %22, %0D and %0A, and nothing else.
fn multipart(body: &mut impl io::BufRead, boundary: &str) -> Result<Vec<Named>, Error> {
    let bad = |why: &str| Error(400, format!("the form doesn't parse: {why}"));
    let delimiter = format!("--{boundary}").into_bytes();
    // Whether a line is a delimiter, and if so whether it is the last: the boundary, `--` after
    // the last one, perhaps blanks, and the line end, which the last one may lack.
    let delimits = |line: &[u8]| -> Option<bool> {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let rest = line.strip_prefix(&delimiter[..])?;
        let (last, rest) = rest
            .strip_prefix(b"--")
            .map_or((false, rest), |r| (true, r));
        rest.iter()
            .all(|b| matches!(b, b' ' | b'\t'))
            .then_some(last)
    };
    let mut line = Vec::new();
    // The preamble, to the first delimiter.
    loop {
        line.clear();
        if body.read_until(b'\n', &mut line).map_err(unreadable)? == 0 {
            return Err(bad("no boundary"));
        }
        match delimits(&line) {
            Some(false) => break,
            Some(true) => return Ok(Vec::new()),
            None => {}
        }
    }
    let mut parts = Vec::new();
    loop {
        let mut name = None;
        loop {
            line.clear();
            if body.read_until(b'\n', &mut line).map_err(unreadable)? == 0 {
                return Err(bad("a part without headers"));
            }
            if line == b"\r\n" || line == b"\n" {
                break;
            }
            let header = String::from_utf8_lossy(&line);
            if header
                .get(.."content-disposition:".len())
                .is_some_and(|h| h.eq_ignore_ascii_case("content-disposition:"))
            {
                name = disposition_name(&header);
            }
        }
        let name = name
            .ok_or_else(|| bad("a part without a name"))?
            .replace("%22", "\"")
            .replace("%0D", "\r")
            .replace("%0A", "\n");
        // Its bytes, a line at a time, to the line end and delimiter that close it.
        let mut content = Vec::new();
        let last = loop {
            let start = content.len();
            if body.read_until(b'\n', &mut content).map_err(unreadable)? == 0 {
                return Err(bad(&format!("the part named {name} doesn't end")));
            }
            if content[..start].ends_with(b"\r\n")
                && let Some(last) = delimits(&content[start..])
            {
                content.truncate(start - 2);
                break last;
            }
        };
        parts.push((name, content));
        if last {
            return Ok(parts);
        }
    }
}

/// The `name` a Content-Disposition line gives, not its `filename`.
fn disposition_name(line: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = line[from..].find("name=\"") {
        let at = from + i;
        let start = at + "name=\"".len();
        if line[..at].ends_with([' ', ';', '\t']) {
            let len = line[start..].find('"')?;
            return Some(line[start..start + len].to_string());
        }
        from = start;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A form's parts as browsers and curl send them: the configuration, and model files whose
    /// bytes hold line ends, dashes and the boundary itself, named by their paths, the name
    /// before or after the file name; read alike however the bytes arrive.
    #[test]
    fn reads_a_form_of_a_configuration_and_its_files() {
        let boundary = |kind| form_boundary(kind).map_err(|Error(code, _)| code);
        assert_eq!(
            boundary("multipart/form-data; boundary=----x1"),
            Ok(Some("----x1".into()))
        );
        assert_eq!(
            boundary("Multipart/Form-Data;boundary=\"a b\""),
            Ok(Some("a b".into()))
        );
        assert_eq!(boundary("text/plain; charset=utf-8"), Ok(None));
        assert_eq!(boundary("multipart/form-data"), Err(400));
        assert_eq!(boundary("multipart/form-data; boundary="), Err(400));
        let file: Vec<u8> = b"\x93NUMPY\n\r\n--\r\n----x1-\r\n------x1x\r\n \x00\xff\r".to_vec();
        let mut body = Vec::new();
        body.extend_from_slice(
            b"preamble\r\n------x1\r\nContent-Disposition: form-data; name=\"config\"\r\n\r\n\
              [grid]\r\n------x1\r\nContent-Disposition: form-data; filename=\"vp.npy\"; \
              name=\"m/vp.npy\"\r\nContent-Type: application/octet-stream\r\n\r\n",
        );
        body.extend_from_slice(&file);
        body.extend_from_slice(
            b"\r\n------x1 \r\ncontent-disposition: form-data; name=\"a%22b\"\r\n\r\n\r\n------x1--",
        );
        let want = vec![
            ("config".to_string(), b"[grid]".to_vec()),
            ("m/vp.npy".to_string(), file),
            ("a\"b".to_string(), Vec::new()),
        ];
        assert_eq!(multipart(&mut &body[..], "----x1").unwrap(), want);
        for size in [1, 2, 7] {
            let mut slow = io::BufReader::with_capacity(size, &body[..]);
            assert_eq!(multipart(&mut slow, "----x1").unwrap(), want, "{size}");
        }
        for broken in [
            &b"no boundary"[..],
            b"------x1\r\nno headers",
            b"------x1\r\nA: b\r\n\r\nnever ends",
            b"------x1\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nx\r\n------x1",
            b"------x1\r\nContent-Disposition: form-data\r\n\r\nx\r\n------x1--",
        ] {
            let Error(code, _) = multipart(&mut &broken[..], "----x1").unwrap_err();
            assert_eq!(code, 400);
        }
        assert_eq!(
            multipart(&mut &b"------x1--\r\n"[..], "----x1").unwrap(),
            []
        );
    }

    /// A configuration alone: read up to its limit, refused (413) a byte over it whether or
    /// not the client said how long it is, and (400) if it isn't UTF-8.
    #[test]
    fn reads_a_configuration_up_to_its_limit() {
        assert_eq!(read_text(&b"[grid]"[..], 6).unwrap(), "[grid]");
        let Error(code, message) = read_text(&b"[grid]\n"[..], 6).unwrap_err();
        assert_eq!(code, 413);
        assert!(
            message.starts_with("the request is over the 6 B a configuration may be"),
            "{message}"
        );
        let Error(code, message) = read_text(&b"\xff[grid]"[..], 7).unwrap_err();
        assert_eq!(
            (code, message.as_str()),
            (400, "the configuration isn't UTF-8")
        );
        let Error(_, message) = too_large(Some(2 * CONFIG_LIMIT), CONFIG_LIMIT, CONFIG_TAKES);
        assert_eq!(
            message,
            "the request is 32 MiB, over the 16 MiB a configuration may be"
        );
    }

    /// A plan request: its TOML alone, or a form of the TOML and its files; refused if it is
    /// over the limit however it arrives, if the TOML isn't UTF-8, and if the form hasn't one
    /// part named config.
    #[test]
    fn reads_a_plan_request_up_to_its_limit() {
        let code = |r: Result<_, Error>| r.map(|_| ()).map_err(|Error(code, _)| code);
        let (text, files) = read_plan(&b"[grid]"[..], None, 6).unwrap();
        assert_eq!((text.as_str(), files), ("[grid]", vec![]));
        assert_eq!(code(read_plan(&b"[grid]\n"[..], None, 6)), Err(413));
        assert_eq!(code(read_plan(&b"\xff"[..], None, 6)), Err(400));
        let form = |parts: &[(&str, &[u8])]| {
            let mut body = Vec::new();
            for (name, bytes) in parts {
                body.extend_from_slice(
                    format!("--b\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                        .as_bytes(),
                );
                body.extend_from_slice(bytes);
                body.extend_from_slice(b"\r\n");
            }
            body.extend_from_slice(b"--b--\r\n");
            body
        };
        let body = form(&[("m/vp.npy", b"\x93NUMPY"), ("config", b"[grid]")]);
        let len = body.len() as u64;
        let (text, files) = read_plan(&body[..], Some("b"), len).unwrap();
        assert_eq!(text, "[grid]");
        assert_eq!(files, [("m/vp.npy".to_string(), b"\x93NUMPY".to_vec())]);
        let Error(over, message) = read_plan(&body[..], Some("b"), len - 1).unwrap_err();
        assert_eq!(over, 413);
        assert!(message.contains("vibe-rations plan"), "{message}");
        assert_eq!(
            code(read_plan(&form(&[("m/vp.npy", b"")])[..], Some("b"), len)),
            Err(400)
        );
        let twice = form(&[("config", b"[grid]"), ("config", b"[time]")]);
        assert_eq!(code(read_plan(&twice[..], Some("b"), len)), Err(400));
        assert_eq!(
            code(read_plan(&form(&[("config", b"\xff")])[..], Some("b"), len)),
            Err(400)
        );
        let Error(_, message) = too_large(Some(3 << 30), PLAN_LIMIT, PLAN_TAKES);
        assert!(
            message.starts_with("the request is 3.00 GiB, over the 1.00 GiB"),
            "{message}"
        );
    }
}
