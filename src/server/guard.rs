//! Which requests `serve` answers ([`Guard`]): those addressed to it by a name it is reached
//! by (Host), and, of those that change something, those sent from its own page or from no
//! page at all (Origin).
//!
//! The server has no authentication: it listens on localhost, and SSH or a container's port
//! published on 127.0.0.1 is what lets anyone else in. A browser on the user's machine is the
//! way round that. Any page it has open can send a "simple" request to
//! `http://localhost:PORT`, one the Fetch standard sends without asking first (a POST of a
//! `text/plain` body, say): the page can't read the answer, but the request does what it asks
//! (create, start or forget a run), which is cross-site request forgery (Barth, Jackson and
//! Mitchell 2008). And a page on a name whose DNS the attacker then points at 127.0.0.1 is the
//! server's own origin to the browser, and reads every answer, results and model files: DNS
//! rebinding (Jackson et al. 2009). Both show in what the browser itself writes, which a page
//! can't change (Fetch's forbidden request-headers):
//!
//! - **Host** (RFC 9110 §7.2) is the name and port the client reached the server by. After a
//!   rebinding it is the attacker's name, so only names that reach this server are answered:
//!   localhost and the names under it, which no registrar may grant (RFC 6761 §6.3), loopback
//!   addresses, the address `--listen` names, and the names given with `--allow-host`, at any
//!   port. A name the user's DNS answers for is only as safe as that DNS, so none is allowed
//!   unasked: not even `host.docker.internal`, how the dev container reaches a tunnel on its
//!   host, which the solver image allows on its command line.
//!   A Host that isn't one (RFC 3986's syntax), or two of them, or none in HTTP/1.1, is a bad
//!   request (400), as RFC 9112 §3.2 has it. HTTP/1.0 had no Host, and a browser always sends
//!   one, so a request without it comes from a program, which no check here can stop anyway.
//! - **Origin** says which page sent a request, and a browser sends it with every request
//!   whose method isn't GET or HEAD (Fetch). Those must carry the server's own origin (`http`
//!   and the Host as sent) or none: the command line and curl send none. A page served over
//!   https, or with no referrer, sends `null`, which is refused like any other.
//!
//! A GET needs no Origin check: a page elsewhere can send one but not read the answer, which
//! carries no CORS header, and a page that could read it (rebound) names the wrong Host.
//! None of this is authentication: anything that isn't a browser and can open a connection to
//! the port can send what it likes.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// A host as a request names it (RFC 3986's `host`), as RFC 3986 compares them: a name in
/// lowercase and without the trailing dot of one fully qualified, an address by its value
/// (`[::0001]` is `[::1]`, and an IPv4 address mapped into IPv6 is the IPv4 one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Host {
    Name(String),
    Ip(IpAddr),
}

impl Host {
    /// `text` as a host: an IPv6 address in brackets, an IPv4 address, or a registered name
    /// of RFC 3986's characters; None if it is none of these. IPvFuture, of which no version is
    /// defined, and zone identifiers (RFC 6874), which browsers don't send, are none here.
    pub fn parse(text: &str) -> Option<Host> {
        if let Some(inner) = text.strip_prefix('[') {
            let ip: Ipv6Addr = inner.strip_suffix(']')?.parse().ok()?;
            return Some(Host::Ip(IpAddr::V6(ip).to_canonical()));
        }
        if !registered_name(text) {
            return None;
        }
        let name = text.strip_suffix('.').unwrap_or(text).to_ascii_lowercase();
        // std's parser takes dotted decimal alone, without leading zeros: RFC 3986's
        // IPv4address. Another spelling ("2130706433", "0x7f.1") is a name here, as a
        // browser never sends one: it writes the address as dotted decimal.
        Some(match name.parse::<Ipv4Addr>() {
            Ok(ip) => Host::Ip(IpAddr::V4(ip)),
            Err(_) => Host::Name(name),
        })
    }

    /// `--allow-host`'s value: a host, an IPv6 address with or without its brackets, and no
    /// port (any port is allowed).
    pub fn allowed(text: &str) -> Result<Host, String> {
        Host::parse(text)
            .or_else(|| Host::parse(&format!("[{text}]")))
            .filter(|h| *h != Host::Name(String::new()))
            .ok_or_else(|| {
                format!("{text:?} isn't a host name or address (without a port: any is allowed)")
            })
    }

    /// Whether it is an address no client is sent to (0.0.0.0, ::), which a server listens on
    /// to take every interface's connections.
    fn unspecified(&self) -> bool {
        matches!(self, Host::Ip(ip) if ip.is_unspecified())
    }
}

/// Whether `text` is RFC 3986's `reg-name`: unreserved characters, sub-delimiters and
/// percent escapes.
fn registered_name(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let escape = bytes.get(i + 1..i + 3);
                if !escape.is_some_and(|e| e.iter().all(u8::is_ascii_hexdigit)) {
                    return false;
                }
                i += 3;
                continue;
            }
            b if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=".contains(&b) => {}
            _ => return false,
        }
        i += 1;
    }
    true
}

/// Where a request is addressed: RFC 9110 §7.2's `uri-host [ ":" port ]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Authority {
    pub host: Host,
    /// None when none is said (or the port is empty, which RFC 3986 allows): the scheme's.
    pub port: Option<u16>,
}

impl Authority {
    /// `text` as a host and an optional port; None if it isn't one (a user, a path, a port
    /// that isn't a number of 16 bits).
    pub fn parse(text: &str) -> Option<Authority> {
        // The port follows the first colon after the brackets of an IPv6 address, which has
        // colons of its own.
        let after = text.rfind(']').map_or(0, |i| i + 1);
        let (host, port) = match text[after..].find(':') {
            Some(i) => (&text[..after + i], &text[after + i + 1..]),
            None => (text, ""),
        };
        let port = match port {
            "" => None,
            p if p.bytes().all(|b| b.is_ascii_digit()) => Some(p.parse().ok()?),
            _ => return None,
        };
        Some(Authority {
            host: Host::parse(host)?,
            port,
        })
    }

    /// Whether `origin` (an Origin field's value: `scheme://host[:port]`, or `null`) is the
    /// origin a page loaded from this authority over http has.
    fn origin_of(&self, origin: &str) -> bool {
        let Some((scheme, rest)) = origin.split_once("://") else {
            return false;
        };
        let theirs = Authority::parse(rest);
        scheme.eq_ignore_ascii_case("http")
            && theirs.is_some_and(|o| o.host == self.host && o.port.unwrap_or(80) == self.port())
    }

    /// Its port, http's 80 if it says none.
    fn port(&self) -> u16 {
        self.port.unwrap_or(80)
    }
}

/// What a request says of where it is going and where it comes from.
pub struct Asked<'a> {
    /// Its Host fields' values.
    pub hosts: Vec<&'a str>,
    /// The authority of its target in absolute form (`GET http://host:port/path`), which a
    /// server must accept and take in Host's place (RFC 9112 §3.2.2); None in origin form.
    pub target: Option<&'a str>,
    /// Whether it is HTTP/1.1, which must name its host, rather than HTTP/1.0.
    pub http11: bool,
    /// Whether its method may change something: any but GET and HEAD.
    pub changes: bool,
    /// Its Origin fields' values.
    pub origins: Vec<&'a str>,
}

/// The names and addresses a server is reached by, and the check of each request against
/// them ([`Guard::check`]).
pub struct Guard {
    /// Those besides localhost's and loopback's: the address it listens on, and
    /// `--allow-host`'s.
    also: Vec<Host>,
}

impl Guard {
    /// A server's that listens on `listen` (`--listen`'s address, and the one bound, which
    /// differ for a name or port 0) and is also reached by the names `allowed`. An unspecified
    /// address (0.0.0.0) names no host: the clients of a server listening on every interface
    /// reach it by some other name, which must be allowed.
    pub fn new(listen: &[&str], allowed: Vec<Host>) -> Guard {
        let listening = listen
            .iter()
            .filter_map(|a| Authority::parse(a))
            .map(|a| a.host)
            .filter(|h| !h.unspecified());
        Guard {
            also: allowed.into_iter().chain(listening).collect(),
        }
    }

    /// Whether `host` reaches this server.
    pub fn reaches(&self, host: &Host) -> bool {
        let here = match host {
            Host::Ip(ip) => ip.is_loopback(),
            Host::Name(name) => name == "localhost" || name.ends_with(".localhost"),
        };
        here || self.also.contains(host)
    }

    /// Nothing if the request is to be answered, else its status code and why, in words that
    /// name neither the request's host nor the names allowed (an answer may be pasted on).
    pub fn check(&self, asked: &Asked) -> Result<(), (u16, &'static str)> {
        let host = match asked.hosts[..] {
            [] if asked.http11 => {
                return Err((400, "an HTTP/1.1 request must name its host (Host)"));
            }
            [] => None,
            [host] => Some(Authority::parse(host).ok_or((
                400,
                "the request's Host isn't a host name or address and port",
            ))?),
            _ => return Err((400, "the request names its host (Host) more than once")),
        };
        let addressed = match asked.target {
            Some(target) => Some(Authority::parse(target).ok_or((
                400,
                "the request's target isn't addressed to a host name or address and port",
            ))?),
            None => host,
        };
        if addressed.as_ref().is_some_and(|a| !self.reaches(&a.host)) {
            return Err((
                403,
                "refused: this server answers requests addressed to localhost, a loopback \
                 address or a name given with `serve --allow-host` (host.docker.internal \
                 too, from the dev container), so that no other site's page can reach it \
                 through a name of its own (README, \"Remote runs\")",
            ));
        }
        if asked.changes && !asked.origins.is_empty() {
            let own = match (&addressed, &asked.origins[..]) {
                (Some(a), [origin]) => a.origin_of(origin),
                _ => false,
            };
            if !own {
                return Err((
                    403,
                    "refused: only this server's own page, or a program, may change its runs, \
                     not another site's page (Origin)",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(n: &str) -> Host {
        Host::Name(n.into())
    }

    fn ip(a: &str) -> Host {
        Host::Ip(a.parse().unwrap())
    }

    /// Hosts compare as RFC 3986 says: names without case or the trailing dot, addresses by
    /// value; anything else isn't one.
    #[test]
    fn reads_hosts_as_rfc_3986_writes_them() {
        assert_eq!(Host::parse("LocalHost."), Some(name("localhost")));
        assert_eq!(Host::parse("Run-1.example"), Some(name("run-1.example")));
        assert_eq!(Host::parse("a%2Db"), Some(name("a%2db")));
        assert_eq!(Host::parse(""), Some(name("")));
        assert_eq!(Host::parse("127.0.0.1"), Some(ip("127.0.0.1")));
        assert_eq!(Host::parse("127.0.0.1."), Some(ip("127.0.0.1")));
        assert_eq!(Host::parse("[::1]"), Some(ip("::1")));
        assert_eq!(Host::parse("[0:0::0001]"), Some(ip("::1")));
        assert_eq!(Host::parse("[::ffff:7f00:1]"), Some(ip("127.0.0.1")));
        // Not dotted decimal as RFC 3986 has it: a name, which is no address of ours.
        assert_eq!(Host::parse("127.000.0.1"), Some(name("127.000.0.1")));
        assert_eq!(Host::parse("2130706433"), Some(name("2130706433")));
        for bad in [
            "a b",
            "a@b",
            "a/b",
            "a:b",
            "[::1",
            "::1",
            "[::1]x",
            "[v1.x]",
            "[fe80::1%25en0]",
            "%2",
            "%zz",
            "é",
        ] {
            assert_eq!(Host::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_an_authority_with_a_port_or_without() {
        let at = |h: Host, port: Option<u16>| Some(Authority { host: h, port });
        assert_eq!(Authority::parse("localhost"), at(name("localhost"), None));
        assert_eq!(Authority::parse("localhost:"), at(name("localhost"), None));
        assert_eq!(
            Authority::parse("localhost:08089"),
            at(name("localhost"), Some(8089))
        );
        assert_eq!(Authority::parse("[::1]:8088"), at(ip("::1"), Some(8088)));
        assert_eq!(Authority::parse("[::1]"), at(ip("::1"), None));
        for bad in [
            "localhost:+80",
            "localhost:65536",
            "localhost:http",
            "a:1:2",
            "[::1]:x",
            "u@h:1",
            "h:1/",
        ] {
            assert_eq!(Authority::parse(bad), None, "{bad}");
        }
        // An empty host is one (an empty reg-name), which reaches nothing.
        assert_eq!(Authority::parse(""), at(name(""), None));
        assert_eq!(Authority::parse(":80"), at(name(""), Some(80)));
    }

    #[test]
    fn allows_a_name_or_address_without_a_port() {
        assert_eq!(Host::allowed("Runs.Example"), Ok(name("runs.example")));
        assert_eq!(Host::allowed("2001:db8::7"), Ok(ip("2001:db8::7")));
        assert_eq!(Host::allowed("[2001:db8::7]"), Ok(ip("2001:db8::7")));
        for bad in [
            "runs.example:8088",
            "[::1]:8088",
            "http://runs.example",
            "",
            "a b",
        ] {
            assert!(Host::allowed(bad).is_err(), "{bad}");
        }
    }

    /// localhost and under it, loopback, what it listens on unless it is every interface,
    /// and the names given; nothing like them, and no other name unasked, host.docker.internal
    /// included (its DNS may answer for it), which a guard reaches once given it.
    #[test]
    fn is_reached_by_its_own_names_only() {
        let guard = Guard::new(
            &["192.0.2.1:8088", "0.0.0.0:8088"],
            vec![name("runs.example")],
        );
        for ours in [
            "localhost",
            "a.b.localhost",
            "127.0.0.1",
            "127.255.0.9",
            "::1",
            "::ffff:127.0.0.1",
            "192.0.2.1",
            "runs.example",
        ] {
            let host = Host::parse(ours).or_else(|| Host::parse(&format!("[{ours}]")));
            assert!(guard.reaches(&host.unwrap()), "{ours}");
        }
        let docker = Host::parse("host.docker.internal").unwrap();
        assert!(!guard.reaches(&docker));
        let asked = Guard::new(
            &["0.0.0.0:8088"],
            vec![Host::allowed("Host.Docker.Internal.").unwrap()],
        );
        assert!(asked.reaches(&docker));
        for other in [
            "localhost.example",
            "localhostx",
            "example.localhost.example",
            "0.0.0.0",
            "::",
            "::2",
            "10.0.0.1",
            "192.0.2.2",
            "a.runs.example",
            "docker.internal",
            "",
        ] {
            let host = Host::parse(other).or_else(|| Host::parse(&format!("[{other}]")));
            assert!(!guard.reaches(&host.unwrap()), "{other}");
        }
    }

    /// Host decides first, Origin then only for methods that change something.
    #[test]
    fn checks_the_host_then_the_origin() {
        let guard = Guard::new(&["127.0.0.1:8088"], vec![]);
        let asked = |hosts: &[&'static str], changes: bool, origins: &[&'static str]| Asked {
            hosts: hosts.to_vec(),
            target: None,
            http11: true,
            changes,
            origins: origins.to_vec(),
        };
        let code = |a: Asked| guard.check(&a).err().map(|e| e.0);
        assert_eq!(code(asked(&["localhost:8088"], false, &[])), None);
        assert_eq!(code(asked(&["evil.example"], false, &[])), Some(403));
        assert_eq!(code(asked(&[], false, &[])), Some(400));
        assert_eq!(code(asked(&["a", "a"], false, &[])), Some(400));
        assert_eq!(code(asked(&["a b"], false, &[])), Some(400));
        let own = "http://localhost:8088";
        assert_eq!(code(asked(&["localhost:8088"], true, &[own])), None);
        assert_eq!(code(asked(&["localhost:8088"], true, &[])), None);
        // A GET from elsewhere is answered: it can't be read.
        assert_eq!(code(asked(&["localhost:8088"], false, &["null"])), None);
        for other in [
            "null",
            "http://evil.example",
            "http://localhost:8089",
            "https://localhost:8088",
            "http://127.0.0.1:8088",
            "localhost:8088",
            "",
        ] {
            assert_eq!(
                code(asked(&["localhost:8088"], true, &[other])),
                Some(403),
                "{other}"
            );
        }
        assert_eq!(
            code(asked(&["localhost:8088"], true, &[own, own])),
            Some(403)
        );
        // HTTP/1.0 may leave Host out; then no Origin is its own.
        let old = |origins: &[&'static str]| Asked {
            http11: false,
            ..asked(&[], true, origins)
        };
        assert_eq!(code(old(&[])), None);
        assert_eq!(code(old(&[own])), Some(403));
        // A target in absolute form says where the request goes, Host aside.
        let to = |target: &'static str, host: &'static str| Asked {
            target: Some(target),
            ..asked(&[host], true, &["http://localhost:8088"])
        };
        assert_eq!(code(to("localhost:8088", "evil.example")), None);
        assert_eq!(code(to("evil.example", "localhost:8088")), Some(403));
        assert_eq!(code(to("u@localhost", "localhost:8088")), Some(400));
    }
}
