//! `vibe-rations serve` and its client, as separate processes talking HTTP: remote runs give
//! the same results as local ones, outlast their clients, and outlast the server's restarts.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use vibe_rations::config::Config;
use vibe_rations::memory;
use vibe_rations::model::Files;
use vibe_rations::npy;
use vibe_rations::remote::{self, Remote};
use vibe_rations::server::{self, Phase};

const BIN: &str = env!("CARGO_BIN_EXE_vibe-rations");

/// A fresh, empty directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("vibe-rations-remote-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A server process, stopped when dropped.
struct Server {
    child: Child,
    url: String,
}

impl Server {
    /// Starts a server on a port of its own choosing, which it names on its first line.
    fn start(data: &Path, page: Option<&Path>) -> Server {
        Server::start_with(data, page, &[])
    }

    /// The same with options of `serve`'s besides.
    fn start_with(data: &Path, page: Option<&Path>, options: &[&str]) -> Server {
        Server::start_in(data, page, options, &[])
    }

    /// The same in an environment with `env` besides.
    fn start_in(
        data: &Path,
        page: Option<&Path>,
        options: &[&str],
        env: &[(&str, &Path)],
    ) -> Server {
        let mut cmd = Command::new(BIN);
        cmd.args(["serve", "--listen", "127.0.0.1:0", "--data"])
            .arg(data)
            .args(options)
            .envs(env.iter().copied())
            .stderr(Stdio::piped());
        if let Some(p) = page {
            cmd.arg("--page").arg(p);
        }
        let mut child = cmd.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let url = line
            .strip_prefix("serving on ")
            .and_then(|rest| rest.split(':').take(3).collect::<Vec<_>>().join(":").into())
            .unwrap_or_else(|| panic!("the server said {line:?}"));
        Server { child, url }
    }

    fn client(&self) -> Remote {
        remote::connect(&self.url, 0).unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const CONFIG: &str = r#"
[grid]
points = [24, 24, 20]
spacing = 10.0
[time]
duration = 0.05
[boundary]
pml_width = 6
[[model.layer]]
top = 0.0
vp = 2000.0
vs = 1000.0
rho = 2000.0
[[source]]
position = [120.0, 120.0, 60.0]
explosion = 1e12
wavelet = { kind = "ricker", frequency = 10.0 }
[receivers]
components = ["vz", "p"]
[[receivers.line]]
from = [90.0, 120.0, 0.0]
to = [150.0, 120.0, 0.0]
count = 4
[[snapshot]]
field = "vz"
plane = "xz"
at = 120.0
interval = 0.025
formats = ["png", "npy"]
"#;

/// The traces a local run of `config` (in `dir`) writes.
fn local_traces(dir: &Path, config: &Path) -> Vec<f32> {
    let out = dir.join("local-out");
    let status = Command::new(BIN)
        .args(["run", "--quiet", "--out"])
        .arg(&out)
        .arg(config)
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    npy::read(&out.join("vz.npy")).unwrap().1
}

#[test]
fn a_remote_run_gives_what_a_local_one_does() {
    let dir = scratch("same");
    let config = dir.join("tiny.toml");
    fs::write(&config, CONFIG).unwrap();
    let server = Server::start(&dir.join("data"), None);
    let r = server.client();
    let s = r.submit(&config).unwrap();
    assert!(s.info.is_some());
    let end = r.follow(&s.id, false).unwrap();
    assert_eq!(end.phase, Phase::Done, "{:?}", end.error);
    let out = dir.join("remote-out");
    let n = r.download(&s.id, &out).unwrap();
    assert!(n >= 6, "{n} files");
    assert!(out.join("snapshots").read_dir().unwrap().count() >= 2);
    assert_eq!(
        npy::read(&out.join("vz.npy")).unwrap().1,
        local_traces(&dir, &config)
    );
    // Its run.json says how fast it stepped, from its chunks' time, as a local run's does.
    let info: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("run.json")).unwrap()).unwrap();
    let cells = 24 * 24 * 20 * info["steps"].as_u64().unwrap();
    assert_eq!(info["cell_updates"], cells, "{info}");
    assert_eq!(info["forward_runs"], 1.0, "{info}");
    let wall = info["wall_seconds"].as_f64().unwrap();
    let speed = info["mcells_per_second"].as_f64().unwrap();
    assert!(
        wall > 0.0 && info["setup_seconds"].as_f64().unwrap() > 0.0,
        "{info}"
    );
    assert!(
        (speed - cells as f64 / wall / 1e6).abs() <= 1e-9 * speed,
        "{info}"
    );
    // The CLI does the same in one go.
    let cli_out = dir.join("cli-out");
    let ok = Command::new(BIN)
        .args(["run", "--quiet", "--remote", &server.url, "--out"])
        .arg(&cli_out)
        .arg(&config)
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(ok.success());
    assert_eq!(
        fs::read(cli_out.join("vz.npy")).unwrap(),
        fs::read(out.join("vz.npy")).unwrap()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn uploads_model_files() {
    let dir = scratch("files");
    let (nx, ny, nz) = (24, 24, 20);
    let n = nx * ny * nz;
    fs::create_dir_all(dir.join("model")).unwrap();
    for (name, v) in [("vp", 2000.0f32), ("vs", 1000.0), ("rho", 2000.0)] {
        npy::write(
            &dir.join(format!("model/{name}.npy")),
            &[nz, ny, nx],
            &vec![v; n],
        )
        .unwrap();
    }
    let text = CONFIG.replace(
        "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1000.0\nrho = 2000.0",
        "[model.files]\nvp = \"model/vp.npy\"\nvs = \"model/vs.npy\"\nrho = \"model/rho.npy\"",
    );
    assert!(text.contains("model/vp.npy"));
    let config = dir.join("files.toml");
    fs::write(&config, &text).unwrap();
    let server = Server::start(&dir.join("data"), None);
    let r = server.client();
    let s = r.submit(&config).unwrap();
    assert!(s.needs.is_empty());
    assert_eq!(r.follow(&s.id, false).unwrap().phase, Phase::Done);
    let out = dir.join("remote-out");
    r.download(&s.id, &out).unwrap();
    assert_eq!(
        npy::read(&out.join("vz.npy")).unwrap().1,
        local_traces(&dir, &config)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// `POST /api/plan` plans a configuration as `plan --json` does, allocating nothing: one in
/// text, or in a form with the model files it names (as the page holds them), never read from
/// the server's own disk; one larger than the server; and one that can't run, refused in
/// set-up's words.
#[test]
fn plans_what_it_is_sent_without_setting_it_up() {
    let dir = scratch("plan");
    let server = Server::start(&dir.join("data"), None);
    let post = |body: Vec<u8>, kind: &str| plan_request(&server, body, kind);
    let here = |text: &str, base: &Path| {
        let cfg = Config::from_toml(text).unwrap();
        serde_json::to_value(memory::preview(&cfg, Files::Dir(base)).unwrap()).unwrap()
    };
    let text = "text/plain; charset=utf-8";
    let (code, plan) = post(CONFIG.into(), text);
    assert_eq!(code, 200, "{plan}");
    assert_eq!(plan, here(CONFIG, &dir));
    assert!(plan["memory"]["gradient"]["reconstruct"]["peak"].as_u64() > Some(0));

    // Its model in files, sent in a form beside it, the bytes binary.
    let (with_files, parts) = model_form(&dir, [24, 24, 20]);
    let multipart = "multipart/form-data; boundary=b0undary";
    let (code, plan) = post(form(&parts), multipart);
    assert_eq!(code, 200, "{plan}");
    assert_eq!(plan, here(&with_files, &dir));
    assert_eq!(plan["vp_max"], 2412.0);
    // A file left out is named; the server doesn't look for it on its own disk.
    let (code, e) = post(
        form(&[parts[0].clone(), parts[2].clone(), parts[3].clone()]),
        multipart,
    );
    assert_eq!(code, 400);
    assert!(error(&e).contains("model/vp.npy wasn't given"), "{e}");
    // rho too, which sets no speed but which setting up reads.
    let (code, e) = post(form(&parts[..3]), multipart);
    assert_eq!(code, 400);
    assert!(error(&e).contains("model/rho.npy wasn't given"), "{e}");
    let (code, e) = post(with_files.clone().into(), text);
    assert_eq!(code, 400);
    assert!(error(&e).contains("wasn't given"), "{e}");

    // Larger than the server: planned all the same.
    let huge = CONFIG.replace("points = [24, 24, 20]", "points = [4000, 4000, 2000]");
    let (code, plan) = post(huge.into(), text);
    assert_eq!(code, 200, "{plan}");
    assert!(plan["memory"]["run"]["peak"].as_u64().unwrap() > 1 << 40);
    // What can't run is refused as setting it up would refuse it.
    let off = CONFIG.replace(
        "position = [120.0, 120.0, 60.0]",
        "position = [120.0, 120.0, 600.0]",
    );
    let (code, e) = post(off.into(), text);
    assert_eq!(code, 400);
    assert!(error(&e).contains("off the grid"), "{e}");
    // Nothing was set up.
    assert!(server.client().runs().unwrap().is_empty());
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// What `POST /api/plan` refuses, each with a 400 that says why: a configuration that isn't
/// TOML, or isn't UTF-8; a form without one, or two, or that doesn't parse; a model file that
/// isn't an array, or is the wrong shape. And bodies: a large form planned as one from disk,
/// and one over [`server::PLAN_LIMIT`] refused (413) before it is sent. The server answers
/// on after them all.
#[test]
fn refuses_plans_it_cannot_read_and_takes_large_ones() {
    let dir = scratch("plan-refused");
    let server = Server::start(&dir.join("data"), None);
    let post = |body: Vec<u8>, kind: &str| plan_request(&server, body, kind);
    let multipart = "multipart/form-data; boundary=b0undary";
    let refused = |(code, e): (u16, serde_json::Value), why: &str| {
        assert_eq!(code, 400, "{e}");
        assert!(error(&e).contains(why), "{why}: {e}");
    };
    refused(post(b"[grid\npoints = 3".to_vec(), "text/plain"), "TOML");
    refused(post(Vec::new(), "text/plain"), "TOML");
    refused(post(b"\xff\xfe[grid]".to_vec(), "text/plain"), "UTF-8");
    refused(post(CONFIG.into(), "multipart/form-data"), "boundary");
    refused(post(CONFIG.into(), multipart), "the form doesn't parse");
    let (with_files, parts) = model_form(&dir, [24, 24, 20]);
    refused(post(form(&parts[1..]), multipart), "no part named config");
    let mut twice = parts.clone();
    twice.push(parts[0].clone());
    refused(post(form(&twice), multipart), "two parts named config");
    let mut cut = form(&parts);
    cut.truncate(cut.len() - 40);
    refused(post(cut, multipart), "doesn't end");
    let mut garbled = parts.clone();
    garbled[1].1 = b"not an array".to_vec();
    refused(post(form(&garbled), multipart), "reading model/vp.npy");
    let (_, small) = model_form(&dir.join("small"), [24, 24, 19]);
    let mut shaped = parts.clone();
    shaped[2].1 = small[2].1.clone();
    refused(post(form(&shaped), multipart), "model/vs.npy has shape");
    drop(with_files);

    // A large form: 3 × 22 MiB of model, planned as from its files on disk.
    let (with_files, parts) = model_form(&dir.join("large"), [180, 180, 180]);
    let body = form(&parts);
    assert!(body.len() > 60 << 20);
    let (code, plan) = post(body, multipart);
    assert_eq!(code, 200, "{plan}");
    let cfg = Config::from_toml(&with_files).unwrap();
    let local = memory::preview(&cfg, Files::Dir(&dir.join("large"))).unwrap();
    assert_eq!(plan, serde_json::to_value(local).unwrap());

    // Over the limit: refused at once, without the body, which a client asking whether to
    // send it (Expect: 100-continue, as curl does) is never told to send.
    let len = server::PLAN_LIMIT + 1;
    for expect in ["", "Expect: 100-continue\r\n"] {
        let head = format!(
            "POST /api/plan HTTP/1.1\r\nHost: localhost\r\nContent-Type: {multipart}\r\n\
             Content-Length: {len}\r\n{expect}\r\n"
        );
        let answer = raw_request(&server.url, &head);
        assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
        assert!(answer.contains("vibe-rations plan"), "{answer}");
    }
    let (code, _) = post(CONFIG.into(), "text/plain");
    assert_eq!(code, 200);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A configuration sent alone, to make a run or estimate one, is refused (413) over
/// [`server::CONFIG_LIMIT`] before it is sent, and (400) if it isn't UTF-8; nothing is set
/// up, and the server answers on after them.
#[test]
fn refuses_configurations_it_will_not_hold() {
    let dir = scratch("config-refused");
    let server = Server::start(&dir.join("data"), None);
    let len = server::CONFIG_LIMIT + 1;
    for path in ["/api/runs", "/api/estimate"] {
        for expect in ["", "Expect: 100-continue\r\n"] {
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: text/plain\r\n\
                 Content-Length: {len}\r\n{expect}\r\n"
            );
            let answer = raw_request(&server.url, &head);
            assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
            assert!(answer.contains("a configuration may be"), "{answer}");
        }
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut r = agent
        .post(format!("{}/api/runs", server.url))
        .send(&b"\xff\xfe[grid]"[..])
        .unwrap();
    assert_eq!(r.status().as_u16(), 400);
    let e: serde_json::Value =
        serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap();
    assert!(error(&e).contains("isn't UTF-8"), "{e}");
    assert!(server.client().runs().unwrap().is_empty());
    let r = agent
        .post(format!("{}/api/runs", server.url))
        .send(CONFIG)
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(server.client().runs().unwrap().len(), 1);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// `POST /api/plan` with `body` as `kind`: the status and the JSON answer.
fn plan_request(server: &Server, body: Vec<u8>, kind: &str) -> (u16, serde_json::Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut r = agent
        .post(format!("{}/api/plan", server.url))
        .header("Content-Type", kind)
        .send(&body[..])
        .unwrap();
    let code = r.status().as_u16();
    let body = r.body_mut().read_to_string().unwrap();
    let value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
    (code, value)
}

/// An error answer's message.
fn error(answer: &serde_json::Value) -> &str {
    answer["error"].as_str().unwrap_or("")
}

/// A server's API as the page calls it: each answer's status and JSON.
struct Api {
    agent: ureq::Agent,
    url: String,
}

impl Api {
    fn new(server: &Server) -> Api {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        Api {
            agent,
            url: server.url.clone(),
        }
    }

    /// `method` on `path` (from `/api/`) with an empty body: the status and the JSON answer.
    fn call(&self, method: &str, path: &str) -> (u16, serde_json::Value) {
        self.send(method, path, "")
    }

    /// `method` on `path` with `body`.
    fn send(&self, method: &str, path: &str, body: &str) -> (u16, serde_json::Value) {
        let url = format!("{}/api/{path}", self.url);
        let mut r = match method {
            "GET" => self.agent.get(&url).call(),
            "DELETE" => self.agent.delete(&url).call(),
            "PUT" => self.agent.put(&url).send(body),
            _ => self.agent.post(&url).send(body),
        }
        .unwrap();
        let code = r.status().as_u16();
        let text = r.body_mut().read_to_string().unwrap();
        let value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
        (code, value)
    }

    /// A new run of `config` named `name`: its id.
    fn create(&self, name: &str, config: &str) -> String {
        let (code, s) = self.send("POST", &format!("runs?name={name}"), config);
        assert_eq!(code, 200, "{s}");
        s["id"].as_str().unwrap().to_string()
    }

    /// `action` on run `id` (`start?paused=true`, `resume`, …), which must answer 200.
    fn post(&self, id: &str, action: &str) -> serde_json::Value {
        let (code, s) = self.call("POST", &format!("runs/{id}/{action}"));
        assert_eq!(code, 200, "{action}: {s}");
        s
    }

    /// Run `id`'s status from the list of runs, which isn't a request about it, so it doesn't
    /// keep it; None once it is gone.
    fn listed(&self, id: &str) -> Option<serde_json::Value> {
        let (code, list) = self.call("GET", "runs");
        assert_eq!(code, 200, "{list}");
        list.as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .cloned()
    }
}

/// The wall clock, in seconds since 1970, as the server keeps a run's `seen`.
fn wall() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// [`CONFIG`] on a larger grid, without snapshots, for `duration` simulated seconds: a run
/// still going while a test pauses, resumes and looks at it (2 s take 5.4 s on 4 cores).
fn long_config(duration: f64) -> String {
    let text = CONFIG
        .replace("points = [24, 24, 20]", "points = [72, 72, 64]")
        .replace("duration = 0.05", &format!("duration = {duration}"));
    text[..text.find("[[snapshot]]").unwrap()].to_string()
}

/// [`CONFIG`] on a grid of `points` with its model in files under `dir` (vp from 2400 m/s,
/// vs from 1100, rho from 2000, each up to 12 more), and the form's parts that send them:
/// the configuration, then vp, vs and rho.
fn model_form(dir: &Path, points: [usize; 3]) -> (String, Vec<(String, Vec<u8>)>) {
    let [nx, ny, nz] = points;
    fs::create_dir_all(dir.join("model")).unwrap();
    let text = CONFIG
        .replace(
            "points = [24, 24, 20]",
            &format!("points = [{nx}, {ny}, {nz}]"),
        )
        .replace(
            "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1000.0\nrho = 2000.0",
            "[model.files]\nvp = \"model/vp.npy\"\nvs = \"model/vs.npy\"\nrho = \"model/rho.npy\"",
        );
    let mut parts = vec![("config".to_string(), text.clone().into_bytes())];
    for (name, v) in [("vp", 2400.0f32), ("vs", 1100.0), ("rho", 2000.0)] {
        let path = format!("model/{name}.npy");
        let values: Vec<f32> = (0..nx * ny * nz).map(|i| v + (i % 13) as f32).collect();
        npy::write(&dir.join(&path), &[nz, ny, nx], &values).unwrap();
        parts.push((path.clone(), fs::read(dir.join(&path)).unwrap()));
    }
    (text, parts)
}

/// A `multipart/form-data` body of `parts`, its boundary `b0undary`, as curl sends files.
fn form(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, bytes) in parts {
        body.extend_from_slice(
            format!(
                "--b0undary\r\nContent-Disposition: form-data; name=\"{name}\"; \
                 filename=\"blob\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--b0undary--\r\n");
    body
}

/// What the server at `url` answers a request of `head` alone, its request line and headers,
/// the body it announces never sent: the whole response, up to its JSON.
fn raw_request(url: &str, head: &str) -> String {
    let mut stream = TcpStream::connect(url.strip_prefix("http://").unwrap()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    stream.write_all(head.as_bytes()).unwrap();
    let mut answer = Vec::new();
    let mut byte = [0];
    while !answer.ends_with(b"}") {
        match stream.read(&mut byte) {
            Ok(1) => answer.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&answer).into_owned()
}

/// The page's files carry ETags, and a browser revalidating one it has (the server sends
/// `no-cache`) gets an empty 304, without a Content-Type a cache would take into the file it
/// keeps; a changed file gets a new tag and comes whole.
#[test]
fn the_page_is_revalidated_not_sent_again() {
    let dir = scratch("etag");
    let page = dir.join("page");
    fs::create_dir_all(&page).unwrap();
    fs::write(page.join("index.html"), "<!doctype html><title>t</title>").unwrap();
    fs::write(page.join("app.wasm"), vec![0u8; 4096]).unwrap();
    let server = Server::start(&dir.join("data"), Some(&page));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let url = format!("{}/app.wasm", server.url);
    let first = agent.get(&url).call().unwrap();
    assert_eq!(first.status().as_u16(), 200);
    assert_eq!(first.headers()["content-type"], "application/wasm");
    let tag = first.headers()["etag"].to_str().unwrap().to_string();
    assert!(tag.starts_with('"') && tag.ends_with('"'), "{tag}");
    // Revalidated: nothing but the tag.
    let mut again = agent
        .get(&url)
        .header("If-None-Match", &tag)
        .call()
        .unwrap();
    assert_eq!(again.status().as_u16(), 304);
    assert_eq!(again.headers()["etag"], tag.as_str());
    assert!(!again.headers().contains_key("content-type"));
    assert!(again.body_mut().read_to_vec().unwrap().is_empty());
    // Weak or listed among others, it still matches; another tag doesn't.
    for header in [format!("W/{tag}"), format!("\"x\", {tag}"), "*".to_string()] {
        let r = agent
            .get(&url)
            .header("If-None-Match", &header)
            .call()
            .unwrap();
        assert_eq!(r.status().as_u16(), 304, "{header}");
    }
    let r = agent
        .get(&url)
        .header("If-None-Match", "\"x\"")
        .call()
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    // A new build of the file: a new tag, and the file.
    fs::write(page.join("app.wasm"), vec![1u8; 5000]).unwrap();
    let mut changed = agent
        .get(&url)
        .header("If-None-Match", &tag)
        .call()
        .unwrap();
    assert_eq!(changed.status().as_u16(), 200);
    assert_ne!(changed.headers()["etag"], tag.as_str());
    assert_eq!(changed.body_mut().read_to_vec().unwrap().len(), 5000);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// The page asks `mode.json` whether `serve` served it, and a static host has the file the
/// page's build wrote, which says no: the server answers it itself, whatever its page holds or
/// without one, and never to be kept (`no-store`), so a browser that had the static host's at
/// the same address (`just serve` and a run server both on localhost:8088) asks again.
#[test]
fn says_it_is_a_server_whatever_its_page_holds() {
    let dir = scratch("mode");
    let page = dir.join("page");
    fs::create_dir_all(&page).unwrap();
    fs::write(page.join("index.html"), "<!doctype html><title>t</title>").unwrap();
    fs::write(page.join("mode.json"), "{\"server\": false}\n").unwrap();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    for page in [Some(page.as_path()), None] {
        let server = Server::start(&dir.join("data"), page);
        let url = format!("{}/mode.json", server.url);
        // As a browser revalidating the static host's file would ask it.
        let mut answer = agent
            .get(&url)
            .header("If-None-Match", "\"static\"")
            .header("If-Modified-Since", "Thu, 10 Dec 2026 00:00:00 GMT")
            .call()
            .unwrap();
        assert_eq!(answer.status().as_u16(), 200, "{page:?}");
        let headers = answer.headers().clone();
        assert_eq!(headers["content-type"], "application/json");
        let caching: Vec<_> = headers.get_all("cache-control").iter().collect();
        assert_eq!(caching, ["no-store"], "{page:?}");
        assert!(!headers.contains_key("etag"));
        let body = answer.body_mut().read_to_string().unwrap();
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body, serde_json::json!({ "server": true }));
    }
    fs::remove_dir_all(dir).unwrap();
}

/// A browser opens a page's connections at once, and each is answered at once. tiny_http runs
/// a connection on a pool thread for as long as it stays open, waking an idle thread for each
/// new one, and its pool counted a thread woken but not yet run as idle: a connection that
/// came meanwhile was queued with a wake-up that reached nobody, and waited until another
/// connection closed (`docs/notes/server.md`, "Remote runs"; `vendor/tiny_http`). A fresh server
/// has four idle threads, so a burst of 16 on one is the case: without the fix, 47 and 52 of
/// 60 bursts here left some unanswered (1 to 12 of 16); with it, every burst was answered
/// within 16 ms alone, 22–55 ms in the whole suite (beside its simulations), and 94 ms
/// beside eight busy loops on four cores.
#[test]
fn a_burst_of_new_connections_is_answered_at_once() {
    let dir = scratch("burst");
    let probes = 60;
    let mut late = Vec::new();
    let mut slowest = Duration::ZERO;
    for _ in 0..probes {
        let server = Server::start(&dir.join("data"), None);
        let address = server.url.strip_prefix("http://").unwrap();
        // All connected before any request is written, so that the server accepts them back to
        // back, faster than a woken thread runs.
        let start = Instant::now();
        let mut streams: Vec<TcpStream> = (0..16)
            .map(|_| TcpStream::connect(address).unwrap())
            .collect();
        for stream in &mut streams {
            stream
                .write_all(b"GET /api/info HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .unwrap();
        }
        // A stalled connection waits for another to close, and these stay open until all
        // are answered or the time is up, so a stall shows as no answer at all.
        let deadline = start + Duration::from_secs(2);
        let unanswered = streams
            .iter()
            .filter(|stream| !answers_by(stream, deadline))
            .count();
        if unanswered > 0 {
            late.push(unanswered);
        } else {
            slowest = slowest.max(start.elapsed());
        }
    }
    assert!(
        late.is_empty(),
        "{} of {probes} bursts of 16 connections left some unanswered for 2 s: {late:?}",
        late.len()
    );
    eprintln!("{probes} bursts of 16 answered, the slowest in {slowest:?}");
    fs::remove_dir_all(dir).unwrap();
}

/// Whether `stream` gets the head of a 200 before `deadline`.
fn answers_by(mut stream: &TcpStream, deadline: Instant) -> bool {
    let left = deadline.saturating_duration_since(Instant::now());
    // A zero timeout is an error, not "don't wait".
    stream
        .set_read_timeout(Some(left.max(Duration::from_millis(1))))
        .unwrap();
    let mut head = [0; 12];
    stream.read_exact(&mut head).is_ok() && &head == b"HTTP/1.1 200"
}

/// A body the server answers without reading (an upload to a run gone meanwhile, a request
/// refused) is read and thrown away by tiny_http as it drops the request, so that the
/// connection's next request starts where this one's body ends. 0.12.0 read it into one
/// buffer of the length the client declared: one request declaring more than the machine
/// could map aborted the server, and every run's wavefield with it (`vendor/tiny_http`,
/// VENDORED.md). Now it is read a few KiB at a time.
#[test]
fn a_body_declared_huge_and_never_read_aborts_nothing() {
    let dir = scratch("unread");
    let mut server = Server::start(&dir.join("data"), None);
    let address = server.url.strip_prefix("http://").unwrap().to_string();
    let mut stream = TcpStream::connect(&address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    // 2^62 bytes, past any machine's address space, so that allocating it fails however the
    // kernel overcommits. No body follows: over 1 KiB, tiny_http leaves it to the handler.
    let head = format!(
        "PUT /api/runs/gone/files/vp.npy HTTP/1.1\r\nHost: localhost\r\n\
         Content-Length: {}\r\n\r\n",
        1u64 << 62
    );
    stream.write_all(head.as_bytes()).unwrap();
    // Our end closed, a server that read what it could of the body closes the connection
    // too; one that aborted closed it as it went. Either way the body is behind it by then.
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
    assert!(
        TcpStream::connect(&address).is_ok(),
        "the server stopped: {:?}",
        server.child.wait().unwrap()
    );
    let info = raw_request(
        &server.url,
        "GET /api/info HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    assert!(info.starts_with("HTTP/1.1 200"), "{info}");
    // A body sent whole is read to its end and no further: the request after it on the same
    // connection is answered, neither cut into nor taken from the body.
    let mut stream = TcpStream::connect(&address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut requests = b"PUT /api/runs/gone/files/vp.npy HTTP/1.1\r\nHost: localhost\r\n\
        Content-Length: 10000\r\n\r\n"
        .to_vec();
    requests.extend([b'x'; 10_000]);
    requests.extend(b"GET /api/info HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(&requests).unwrap();
    let mut answers = String::new();
    stream.read_to_string(&mut answers).unwrap();
    let codes: Vec<&str> = answers
        .split("HTTP/1.1 ")
        .skip(1)
        .map(|r| &r[..3])
        .collect();
    assert_eq!(codes, ["404", "200"], "{answers}");
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// The next answer on a connection that stays open: its head, then a body as long as the
/// head says, and nothing past it.
fn next_answer(reader: &mut impl BufRead) -> String {
    let mut answer = String::new();
    let mut length = 0;
    loop {
        let from = answer.len();
        let read = reader.read_line(&mut answer).unwrap();
        let line = answer[from..].trim_end();
        if read == 0 || line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("Content-Length")
        {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    answer + &String::from_utf8_lossy(&body)
}

/// A body sent in chunks that the server answers without reading (an upload, refused for
/// saying no length) is read to its end and thrown away by tiny_http as it drops the
/// request, as a body with a length is (`vendor/tiny_http`, VENDORED.md). 0.12.0 left it
/// where it was. The connection then closed on what was unread, or under a client still
/// sending, and the system resets a connection closed so: a client slower than the answer
/// found its sending side gone ("Transport endpoint is not connected" in 4 of 800 runs of
/// `an_upload_says_how_long_it_is` beside busy loops), and a reset can cost a client the
/// answer itself (RFC 9112, section 9.6). On a connection kept open, the next request was
/// read from the middle of the body instead. A client refused now sends its body to the end,
/// however late and however long, hears the whole answer, and is answered again after it.
/// tiny_http 0.12.3 reads such a body out too, but closes the connection past 256 KiB: this
/// test's 16 MiB broke after 5 chunks with it, so the vendored copy reads without a limit.
#[test]
fn a_body_in_chunks_and_never_read_resets_nothing() {
    let dir = scratch("unread-chunks");
    let data = dir.join("data");
    let server = Server::start(&data, None);
    let api = Api::new(&server);
    let address = server.url.strip_prefix("http://").unwrap();
    let id = api.create("files.toml", &files_config());
    let put = format!(
        "PUT /api/runs/{id}/files/model/vp.npy HTTP/1.1\r\nHost: localhost\r\n\
         Transfer-Encoding: chunked\r\n"
    );
    let info = "GET /api/info HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let connect = || {
        let stream = TcpStream::connect(address).unwrap();
        // A server that stopped reading, or answering, fails the test rather than hold it.
        let wait = Some(Duration::from_secs(30));
        stream.set_read_timeout(wait).unwrap();
        stream.set_write_timeout(wait).unwrap();
        stream
    };
    let refused = |answer: &str| {
        assert!(answer.starts_with("HTTP/1.1 411"), "{answer}");
        assert!(answer.contains("Content-Length"), "{answer}");
    };

    // The whole answer first, to the connection's end, and the body only then: the order a
    // busy machine arrives at by itself, here every time. The body is more than a
    // connection's buffers hold (16 MiB, in chunks of 64 KiB), so that sending all of it
    // takes a server that reads it.
    let stream = connect();
    let (mut reader, mut writer) = (BufReader::new(&stream), &stream);
    write!(writer, "{put}Connection: close\r\n\r\n").unwrap();
    let mut answer = String::new();
    reader.read_to_string(&mut answer).unwrap();
    refused(&answer);
    let chunk = [&b"10000\r\n"[..], &[7; 1 << 16], b"\r\n"].concat();
    for sent in 0..256 {
        writer
            .write_all(&chunk)
            .unwrap_or_else(|e| panic!("after {sent} chunks of 64 KiB: {e}"));
    }
    writer.write_all(b"0\r\n\r\n").unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    // The connection has ended, as it had: a reset would be an error here.
    let mut more = Vec::new();
    reader.read_to_end(&mut more).unwrap();
    assert!(more.is_empty(), "{}", String::from_utf8_lossy(&more));

    // On a connection kept open the body is read to its end and no further, come when it
    // may: the request after it is answered, where it was read from the middle of the body
    // (a 400, and the connection closed). In chunks of a few bytes, of more than the server
    // reads at a time, and of one byte.
    let stream = connect();
    let (mut reader, mut writer) = (BufReader::new(&stream), &stream);
    write!(writer, "{put}\r\n").unwrap();
    refused(&next_answer(&mut reader));
    let body = [
        &b"5\r\nwhole\r\n2710\r\n"[..],
        &[7; 10_000],
        b"\r\n1\r\n.\r\n0\r\n\r\n",
    ]
    .concat();
    writer.write_all(&body).unwrap();
    writer.write_all(info.as_bytes()).unwrap();
    let mut answer = String::new();
    reader.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");

    // And with the body and the next request already there when the first is answered.
    let mut stream = connect();
    let requests = [put.as_bytes(), b"\r\n", &body, info.as_bytes()].concat();
    stream.write_all(&requests).unwrap();
    let mut answers = String::new();
    stream.read_to_string(&mut answers).unwrap();
    let codes: Vec<&str> = answers
        .split("HTTP/1.1 ")
        .skip(1)
        .map(|r| &r[..3])
        .collect();
    assert_eq!(codes, ["411", "200"], "{answers}");

    // Nothing of all that was taken for the file.
    let (_, status) = api.call("GET", &format!("runs/{id}"));
    let needs = status["needs"].as_array().unwrap();
    assert!(needs.iter().any(|n| n == "model/vp.npy"), "{status}");
    assert!(!data.join(&id).join("model/vp.npy").exists());
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A request whose body's end two readers could put in different places is refused, and its
/// connection closed: a `Transfer-Encoding` beside a `Content-Length`, one that doesn't end in
/// `chunked`, two lengths that differ. tiny_http 0.12.0 read any `Transfer-Encoding` as chunked
/// and ignored the length, so a proxy framing by the length saw one request where `serve`
/// answered two (CVE-2026-66752; `vendor/tiny_http`, VENDORED.md). 0.12.2 refuses them with a
/// 400, and a header with a bare CR or LF in it too (CVE-2026-66753).
#[test]
fn a_request_framed_two_ways_is_answered_once() {
    let dir = scratch("framing");
    let server = Server::start(&dir.join("data"), None);
    let address = server.url.strip_prefix("http://").unwrap();
    // The second request hides in the first's body, as a proxy framing by its length reads it.
    let hidden = "0\r\n\r\nGET /api/runs HTTP/1.1\r\nHost: localhost\r\n\r\n";
    let length = format!("Content-Length: {}\r\n", hidden.len());
    for (what, headers) in [
        (
            "not chunked, and a length",
            format!("Transfer-Encoding: identity\r\n{length}"),
        ),
        (
            "chunked, and a length",
            format!("Transfer-Encoding: chunked\r\n{length}"),
        ),
        (
            "chunked, then not",
            "Transfer-Encoding: chunked, identity\r\n".into(),
        ),
        ("two lengths", format!("{length}Content-Length: 5\r\n")),
        ("a bare LF in a value", "X-Note: a\nb\r\n".into()),
    ] {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        write!(
            stream,
            "GET /api/info HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\
             {headers}\r\n{hidden}"
        )
        .unwrap();
        // All of the answer, to the connection's end, which the server makes: after the
        // refusal, or (0.12.0) after the first request's answer, or the smuggled one's.
        let mut answers = String::new();
        stream.read_to_string(&mut answers).unwrap();
        let codes: Vec<&str> = answers
            .split("HTTP/1.1 ")
            .skip(1)
            .map(|r| &r[..3])
            .collect();
        assert_eq!(codes, ["400"], "{what}: {answers}");
    }
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// What the server at `url` answers a request of `line` (`GET / HTTP/1.1`) with `headers`
/// (each a whole field line) and `body`, on a connection of its own that it then closes: the
/// status code and the body.
fn ask(url: &str, line: &str, headers: &[String], body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(url.strip_prefix("http://").unwrap()).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut head = format!("{line}\r\n");
    for h in headers {
        head += &format!("{h}\r\n");
    }
    head += &format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let code = answer
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("{line}: {answer:?}"));
    let body = answer.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    (code, body.to_string())
}

/// The runs a server's data directory holds.
fn run_dirs(data: &Path) -> usize {
    fs::read_dir(data)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().path().is_dir())
        .count()
}

/// Another site's page can send a "simple" request (the Fetch standard's: a POST of a
/// text/plain body, with no preflight) to the server, blind, and a page on a name pointed at
/// 127.0.0.1 (DNS rebinding) is the server's own origin to the browser and reads every answer.
/// So the server answers only requests addressed to a name it is reached by (Host: localhost
/// and its subdomains, loopback addresses; compared as RFC 3986 compares hosts, at any port;
/// host.docker.internal only when allowed, as a name some DNS answers for), refuses a Host it
/// can't read or two of them (400, as RFC 9112 says),
/// and of requests that change something answers only those from its own page or from no
/// page (Origin). Before, it answered all of them: the GETs with a foreign Host (200, the
/// list and the page), and every POST, a run created for each.
#[test]
fn requests_for_other_names_or_from_other_sites_are_refused() {
    let dir = scratch("guard");
    let page = dir.join("page");
    fs::create_dir_all(&page).unwrap();
    fs::write(page.join("index.html"), "<!doctype html><title>t</title>").unwrap();
    let data = dir.join("data");
    let server = Server::start(&data, Some(&page));
    let url = server.url.as_str();
    let port = url.rsplit(':').next().unwrap();
    let ours = format!("127.0.0.1:{port}");
    let fields = |pairs: &[(&str, &str)]| -> Vec<String> {
        pairs.iter().map(|(k, v)| format!("{k}: {v}")).collect()
    };
    let api = Api::new(&server);
    let nothing_created = |after: &str| {
        assert_eq!(api.call("GET", "runs").1, serde_json::json!([]), "{after}");
        assert_eq!(run_dirs(&data), 0, "{after}");
    };
    let create = "POST /api/runs?name=evil.toml HTTP/1.1";

    // Names that don't reach the server here: a rebinding attacker's, one that merely starts
    // or ends like ours, an address that isn't loopback, none at all.
    for host in [
        "evil.example".to_string(),
        format!("evil.example:{port}"),
        format!("localhost.evil.example:{port}"),
        format!("127.0.0.1.evil.example:{port}"),
        format!("evillocalhost:{port}"),
        format!("host.docker.internal.evil.example:{port}"),
        format!("host.docker.internal:{port}"),
        format!("10.0.0.1:{port}"),
        format!("0.0.0.0:{port}"),
        format!("[::2]:{port}"),
        format!("[2001:db8::1]:{port}"),
        String::new(),
    ] {
        let headers = fields(&[("Host", &host)]);
        for line in [
            "GET / HTTP/1.1",
            "GET /api/runs HTTP/1.1",
            "GET /api/info HTTP/1.1",
        ] {
            let (code, body) = ask(url, line, &headers, "");
            assert_eq!(code, 403, "{line}, Host {host:?}: {body}");
            assert!(body.contains("--allow-host"), "{body}");
        }
        let (code, body) = ask(url, create, &headers, CONFIG);
        assert_eq!(code, 403, "POST, Host {host:?}: {body}");
        nothing_created(&host);
    }
    // A target in absolute form names the server itself, whatever Host says (RFC 9112).
    let (code, _) = ask(
        url,
        "GET http://evil.example/api/runs HTTP/1.1",
        &fields(&[("Host", &ours)]),
        "",
    );
    assert_eq!(code, 403);
    let (code, body) = ask(
        url,
        &format!("GET http://{ours}/api/runs HTTP/1.1"),
        &fields(&[("Host", "evil.example")]),
        "",
    );
    assert_eq!((code, body.as_str()), (200, "[]"));

    // Not a host at all, two of them, or none in HTTP/1.1: a bad request.
    for host in [
        format!("localhost:{port}:{port}"),
        format!("me@localhost:{port}"),
        format!("localhost:{port}/api"),
        "localhost:http".to_string(),
        "localhost:65536".to_string(),
        "[::1".to_string(),
        "[v1.fe80]".to_string(),
        "local host".to_string(),
        "local%6".to_string(),
    ] {
        let (code, body) = ask(
            url,
            "GET /api/runs HTTP/1.1",
            &fields(&[("Host", &host)]),
            "",
        );
        assert_eq!(code, 400, "Host {host:?}: {body}");
    }
    for headers in [
        fields(&[("Host", &ours), ("Host", &ours)]),
        fields(&[("Host", &ours), ("host", "evil.example")]),
        vec![],
    ] {
        let (code, body) = ask(url, "GET /api/runs HTTP/1.1", &headers, "");
        assert_eq!(code, 400, "{headers:?}: {body}");
        let (code, _) = ask(url, create, &headers, CONFIG);
        assert_eq!(code, 400, "{headers:?}");
    }
    nothing_created("bad Hosts");
    // HTTP/1.0 had no Host, and a browser always sends one: answered.
    let (code, body) = ask(url, "GET /api/runs HTTP/1.0", &[], "");
    assert_eq!((code, body.as_str()), (200, "[]"));

    // The names it is reached by, in any case, with a trailing dot, at any port or none.
    for host in [
        ours.clone(),
        format!("localhost:{port}"),
        "localhost".to_string(),
        "localhost:".to_string(),
        format!("LocalHost:{port}"),
        format!("localhost.:{port}"),
        format!("runs.localhost:{port}"),
        format!("127.0.0.2:{port}"),
        format!("[::1]:{port}"),
        "[0:0:0:0:0:0:0:1]".to_string(),
        format!("[::FFFF:127.0.0.1]:{port}"),
    ] {
        let (code, body) = ask(
            url,
            "GET /api/runs HTTP/1.1",
            &fields(&[("Host", &host)]),
            "",
        );
        assert_eq!((code, body.as_str()), (200, "[]"), "Host {host:?}");
        let (code, _) = ask(url, "GET / HTTP/1.1", &fields(&[("Host", &host)]), "");
        assert_eq!(code, 200, "Host {host:?}");
    }

    // A request that changes something, from another site's page: whatever it is, refused,
    // its body unread. A page served over https, or with no referrer, sends Origin: null.
    for origin in [
        "http://evil.example".to_string(),
        format!("http://evil.example:{port}"),
        "null".to_string(),
        format!("http://localhost:{port}"),
        format!("https://{ours}"),
        "http://127.0.0.1".to_string(),
        format!("http://127.0.0.1:{}", port.parse::<u16>().unwrap() ^ 1),
        format!("http://{ours}/"),
        format!("http://me@{ours}"),
        String::new(),
    ] {
        let headers = fields(&[("Host", &ours), ("Origin", &origin)]);
        let (code, body) = ask(url, create, &headers, CONFIG);
        assert_eq!(code, 403, "Origin {origin:?}: {body}");
        assert!(body.contains("page"), "{body}");
    }
    let two = fields(&[("Host", &ours), ("Origin", &format!("http://{ours}"))])
        .into_iter()
        .chain(fields(&[("Origin", "http://evil.example")]))
        .collect::<Vec<_>>();
    assert_eq!(ask(url, create, &two, CONFIG).0, 403);
    nothing_created("foreign Origins");

    // From its own page (the Host as sent, over http, the port 80 when none is said), or from
    // no page at all: answered.
    let mut ids = Vec::new();
    for (host, origin) in [
        (ours.clone(), Some(format!("http://{ours}"))),
        (ours.clone(), Some(format!("HTTP://{ours}"))),
        (
            format!("localhost:{port}"),
            Some(format!("http://localhost:{port}")),
        ),
        (
            format!("localhost.:{port}"),
            Some(format!("http://localhost.:{port}")),
        ),
        (
            "localhost".to_string(),
            Some("http://localhost:80".to_string()),
        ),
        (
            "localhost:80".to_string(),
            Some("http://localhost".to_string()),
        ),
        (
            format!("[::1]:{port}"),
            Some(format!("http://[::1]:{port}")),
        ),
        (ours.clone(), None),
    ] {
        let mut headers = fields(&[("Host", &host)]);
        headers.extend(origin.iter().map(|o| format!("Origin: {o}")));
        let (code, body) = ask(url, create, &headers, CONFIG);
        assert_eq!(code, 200, "Host {host:?}, Origin {origin:?}: {body}");
        let status: serde_json::Value = serde_json::from_str(&body).unwrap();
        ids.push(status["id"].as_str().unwrap().to_string());
    }
    assert_eq!(run_dirs(&data), ids.len());
    // Every method but GET and HEAD is checked: a foreign page can neither upload, nor
    // delete, nor forget; a GET from one is answered (it can't read it: no CORS header).
    let id = &ids[0];
    let evil = fields(&[("Host", &ours), ("Origin", "http://evil.example")]);
    for line in [
        format!("PUT /api/runs/{id}/files/model/vp.npy HTTP/1.1"),
        format!("DELETE /api/runs/{id} HTTP/1.1"),
        format!("POST /api/runs/{id}/forget HTTP/1.1"),
        format!("POST /api/runs/{id}/start HTTP/1.1"),
        format!("OPTIONS /api/runs/{id} HTTP/1.1"),
    ] {
        let (code, body) = ask(url, &line, &evil, "x");
        assert_eq!(code, 403, "{line}: {body}");
    }
    assert_eq!(api.call("GET", &format!("runs/{id}")).1["phase"], "created");
    let answer = raw_request(
        url,
        &format!(
            "GET /api/runs/{id} HTTP/1.1\r\nHost: {ours}\r\nOrigin: http://evil.example\r\n\
             Connection: close\r\n\r\n"
        ),
    );
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(
        !answer.to_ascii_lowercase().contains("access-control"),
        "{answer}"
    );
    let own = fields(&[("Host", &ours), ("Origin", &format!("http://{ours}"))]);
    let (code, body) = ask(
        url,
        &format!("POST /api/runs/{id}/forget HTTP/1.1"),
        &own,
        "",
    );
    assert_eq!(code, 200, "{body}");
    assert_eq!(run_dirs(&data), ids.len() - 1);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A name given to `serve --allow-host` (host.docker.internal, as the solver image gives it,
/// say) is answered as localhost is, at any port, in any case, as an address too; another
/// isn't, nor one under it. A port given with it is refused, since any port is allowed. A
/// page reached by it over https (a proxy's) is still refused its changes: its Origin isn't
/// the server's own.
#[test]
fn names_allowed_by_hand_are_answered() {
    let dir = scratch("allow-host");
    let data = dir.join("data");
    let server = Server::start_with(
        &data,
        None,
        &[
            "--allow-host",
            "Runs.Example",
            "--allow-host",
            "192.0.2.7",
            "--allow-host",
            "2001:db8::7",
            "--allow-host",
            "[2001:db8::8]",
            "--allow-host",
            "host.docker.internal",
        ],
    );
    let url = server.url.as_str();
    let get = |host: &str| {
        ask(
            url,
            "GET /api/runs HTTP/1.1",
            &[format!("Host: {host}")],
            "",
        )
        .0
    };
    for host in [
        "runs.example",
        "runs.example:8088",
        "RUNS.EXAMPLE.:443",
        "192.0.2.7:8088",
        "[2001:db8::7]",
        "[2001:DB8:0::8]:1",
        "localhost:8089",
        "HOST.DOCKER.INTERNAL.:8089",
    ] {
        assert_eq!(get(host), 200, "Host {host:?}");
    }
    for host in [
        "other.example",
        "a.runs.example",
        "192.0.2.8",
        "[2001:db8::9]",
    ] {
        assert_eq!(get(host), 403, "Host {host:?}");
    }
    let (code, body) = ask(
        url,
        "POST /api/runs?name=proxied.toml HTTP/1.1",
        &[
            "Host: runs.example:8088".to_string(),
            "Origin: http://runs.example:8088".to_string(),
        ],
        CONFIG,
    );
    assert_eq!(code, 200, "{body}");
    let (code, body) = ask(
        url,
        "POST /api/runs?name=proxied.toml HTTP/1.1",
        &[
            "Host: runs.example".to_string(),
            "Origin: https://runs.example".to_string(),
        ],
        CONFIG,
    );
    assert_eq!(code, 403, "{body}");
    drop(server);
    for bad in ["runs.example:8088", "http://runs.example", "a b", ""] {
        let out = Command::new(BIN)
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--allow-host",
                bad,
                "--data",
            ])
            .arg(&data)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{bad:?}: {said}");
        assert!(said.contains("--allow-host"), "{bad:?}: {said}");
    }
    fs::remove_dir_all(dir).unwrap();
}

/// A server listening on IPv6's loopback is reached at it (where the machine has one: the
/// dev container hasn't).
#[test]
fn a_server_on_ipv6_loopback_is_reached_there() {
    if std::net::TcpListener::bind("[::1]:0").is_err() {
        eprintln!("no IPv6 loopback here: skipped");
        return;
    }
    let dir = scratch("ipv6");
    let mut child = Command::new(BIN)
        .args(["serve", "--listen", "[::1]:0", "--data"])
        .arg(dir.join("data"))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    // "serving on http://[::1]:PORT: …"
    let url = line
        .strip_prefix("serving on ")
        .and_then(|rest| rest.split_once("]:"))
        .map(|(host, rest)| format!("{host}]:{}", rest.split(':').next().unwrap()))
        .unwrap_or_else(|| panic!("the server said {line:?}"));
    let reply = remote::connect(&url, 0).and_then(|r| r.runs());
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(reply.unwrap().len(), 0);
    fs::remove_dir_all(dir).unwrap();
}

/// A server listening on every address (as in its container: 0.0.0.0) says where it is
/// reached here, an address it answers: not 0.0.0.0, which a client sends as its Host and
/// the server refuses (403).
#[test]
fn a_server_on_every_address_says_an_address_it_answers() {
    let dir = scratch("every-address");
    let mut child = Command::new(BIN)
        .args(["serve", "--listen", "0.0.0.0:0", "--data"])
        .arg(dir.join("data"))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line
        .strip_prefix("serving on ")
        .and_then(|rest| rest.split(':').take(3).collect::<Vec<_>>().join(":").into())
        .unwrap_or_else(|| panic!("the server said {line:?}"));
    let reply = remote::connect(&url, 0).and_then(|r| r.runs());
    let _ = child.kill();
    let _ = child.wait();
    let runs = reply.unwrap_or_else(|e| panic!("{line}: {e:#}"));
    assert!(runs.is_empty(), "{line}");
    assert!(url.starts_with("http://127.0.0.1:"), "{line}");
    assert!(line.contains("every address (0.0.0.0:"), "{line}");
    fs::remove_dir_all(dir).unwrap();
}

/// What the page does: create a run held at step 0, look at it, run it, pause and resume it,
/// and pick it up again from another connection; and what a restart leaves.
#[test]
fn runs_outlast_their_clients_and_the_server() {
    let dir = scratch("outlast");
    let page = dir.join("page");
    fs::create_dir_all(&page).unwrap();
    fs::write(page.join("index.html"), "<!doctype html><title>t</title>").unwrap();
    let data = dir.join("data");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let call = |method: &str, url: &str, body: &str| -> (u16, String) {
        let mut r = match method {
            "GET" => agent.get(url).call(),
            "DELETE" => agent.delete(url).call(),
            "PUT" => agent.put(url).send(body),
            _ => agent.post(url).send(body),
        }
        .unwrap();
        let code = r.status().as_u16();
        (code, r.body_mut().read_to_string().unwrap_or_default())
    };
    let (held, deleted);
    {
        let server = Server::start(&data, Some(&page));
        let u = &server.url;
        // The page, with the headers its threads need.
        let page_reply = agent.get(u).call().unwrap();
        assert_eq!(
            page_reply.headers()["cross-origin-embedder-policy"],
            "require-corp"
        );
        assert_eq!(call("GET", &format!("{u}/../etc/passwd"), "").0, 400);
        // Created, held at step 0, pictured.
        let (code, body) = call("POST", &format!("{u}/api/runs?name=tiny.toml"), CONFIG);
        assert_eq!(code, 200, "{body}");
        let id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (code, body) = call("POST", &format!("{u}/api/runs/{id}/start?paused=true"), "");
        assert_eq!(code, 200, "{body}");
        assert!(body.contains("\"phase\":\"paused\""), "{body}");
        // Nobody has asked for a picture yet: headless.
        assert!(body.contains("\"headless\":true"), "{body}");
        let png = agent
            .get(&format!(
                "{u}/api/runs/{id}/section?field=vz&plane=xz&index=12&gain=1"
            ))
            .call()
            .unwrap();
        assert!(png.headers().contains_key("x-clip"));
        // Asked for a picture: watched.
        let (_, body) = call("GET", &format!("{u}/api/runs/{id}"), "");
        assert!(body.contains("\"headless\":false"), "{body}");
        assert_eq!(call("POST", &format!("{u}/api/runs/{id}/start"), "").0, 409);
        // Run, then follow from a second connection to the end.
        assert_eq!(
            call("POST", &format!("{u}/api/runs/{id}/resume"), "").0,
            200
        );
        let other = server.client();
        assert_eq!(other.follow(&id, false).unwrap().phase, Phase::Done);
        let (code, gather) = call(
            "GET",
            &format!("{u}/api/runs/{id}/gather?component=p&rows=50"),
            "",
        );
        assert_eq!(code, 200, "{gather}");
        // Another run held at step 0, and one deleted.
        let (_, body) = call("POST", &format!("{u}/api/runs?name=held.toml"), CONFIG);
        held = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        call(
            "POST",
            &format!("{u}/api/runs/{held}/start?paused=true"),
            "",
        );
        let (_, body) = call("POST", &format!("{u}/api/runs?name=gone.toml"), CONFIG);
        deleted = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (code, body) = call("DELETE", &format!("{u}/api/runs/{deleted}"), "");
        assert_eq!(code, 200, "{body}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap()["deleted"],
            deleted.as_str()
        );
        assert!(!data.join(&deleted).exists());
        assert_eq!(call("GET", &format!("{u}/api/runs/nonesuch"), "").0, 404);
        // A file the configuration doesn't name, or one outside the run, is refused.
        let (_, body) = call("POST", &format!("{u}/api/runs?name=x.toml"), CONFIG);
        let x = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            call(
                "PUT",
                &format!("{u}/api/runs/{x}/files/..%2F..%2Fevil"),
                "x"
            )
            .0,
            409
        );
    }
    // After a restart: the finished run's results are still there, the held one is gone.
    let server = Server::start(&data, None);
    let r = server.client();
    let runs = r.runs().unwrap();
    assert_eq!(runs.len(), 3, "{runs:?}");
    let done = runs.iter().find(|s| s.name == "tiny.toml").unwrap();
    assert_eq!(done.phase, Phase::Done);
    assert!(!done.live);
    assert!(r.download(&done.id, &dir.join("after")).unwrap() >= 6);
    assert_eq!(r.status(&held).unwrap().phase, Phase::Interrupted);
    fs::remove_dir_all(dir).unwrap();
}

/// Pausing a paused run, or resuming a running one, is no error (a request sent again through
/// a dropped connection, or by a second client): it answers the run's status and changes
/// nothing. A run that hasn't been set up, or has finished, can't be paused or resumed.
#[test]
fn pausing_or_resuming_twice_changes_nothing() {
    let dir = scratch("twice");
    let server = Server::start(&dir.join("data"), None);
    let api = Api::new(&server);
    let id = api.create("long.toml", &long_config(4.0));
    let run = |action: &str| api.call("POST", &format!("runs/{id}/{action}"));
    for action in ["pause", "resume"] {
        let (code, e) = run(action);
        assert_eq!(code, 409, "{action}: {e}");
        assert!(error(&e).contains("the run is created"), "{e}");
    }
    assert_eq!(run("start?paused=true").0, 200);
    let (code, s) = run("pause");
    assert_eq!(code, 200, "{s}");
    assert_eq!(
        (s["phase"].as_str(), s["step"].as_u64()),
        (Some("paused"), Some(0))
    );
    for _ in 0..2 {
        let (code, s) = run("resume");
        assert_eq!(code, 200, "{s}");
        assert_eq!(s["phase"], "running");
    }
    std::thread::sleep(Duration::from_millis(300));
    let (code, paused) = run("pause");
    assert_eq!((code, paused["phase"].as_str()), (200, Some("paused")));
    // The chunk under way when it paused (2 s, headless) ends first. A picture waits for it,
    // since the chunk holds the wavefield.
    let section = format!("{}/api/runs/{id}/section?format=f32", server.url);
    assert_eq!(
        api.agent.get(&section).call().unwrap().status().as_u16(),
        200
    );
    let step = || api.call("GET", &format!("runs/{id}")).1["step"].clone();
    let held = step();
    let (code, again) = run("pause");
    assert_eq!(code, 200, "{again}");
    assert_eq!(again["phase"], "paused");
    assert_eq!(again["step"], held);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(step(), held);
    assert_eq!(api.call("DELETE", &format!("runs/{id}")).0, 200);
    // Finished: neither.
    let done = api.create("tiny.toml", CONFIG);
    assert_eq!(api.call("POST", &format!("runs/{done}/start")).0, 200);
    assert_eq!(
        server.client().follow(&done, false).unwrap().phase,
        Phase::Done
    );
    for action in ["pause", "resume"] {
        let (code, e) = api.call("POST", &format!("runs/{done}/{action}"));
        assert_eq!(code, 409, "{action}: {e}");
        assert!(error(&e).contains("the run is done"), "{e}");
    }
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A run paused while a chunk is under way stops where that chunk ends, after the pause has
/// answered, and a restart finds it there: the pause's own save said the step before the
/// chunk, so a restart put the run back by up to a chunk (8 of 8 runs paused mid-chunk; on
/// the page, 40 of 534 steps before the restart, 37 after).
#[test]
fn a_run_paused_mid_chunk_is_found_where_it_stopped_after_a_restart() {
    let dir = scratch("paused-step");
    let data = dir.join("data");
    let (id, held);
    {
        let server = Server::start(&data, None);
        let api = Api::new(&server);
        id = api.create("long.toml", &long_config(4.0));
        let run = |action: &str| api.call("POST", &format!("runs/{id}/{action}"));
        assert_eq!(run("start").0, 200);
        // Nobody has asked for its pictures: after a first step, its chunks take 2 s.
        std::thread::sleep(Duration::from_millis(300));
        let (code, paused) = run("pause");
        assert_eq!((code, paused["phase"].as_str()), (200, Some("paused")));
        // A picture waits for the chunk under way to end, since it holds the wavefield.
        let section = format!("{}/api/runs/{id}/section?format=f32", server.url);
        assert_eq!(
            api.agent.get(&section).call().unwrap().status().as_u16(),
            200
        );
        held = api.call("GET", &format!("runs/{id}")).1["step"].clone();
        assert!(
            held.as_u64() > paused["step"].as_u64(),
            "paused between chunks, at {held}: nothing to test"
        );
    }
    let server = Server::start(&data, None);
    let (_, s) = Api::new(&server).call("GET", &format!("runs/{id}"));
    assert_eq!(s["phase"], "interrupted");
    assert_eq!(s["step"], held);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A running run's status is saved as it goes, at the end of a chunk once
/// `server::SAVE_EVERY` (5 s) has passed since it last was, so that a server killed and
/// started again finds the run about where it got to (its snapshots that far). Before, it
/// found the step the run was started at (0 here), or where the sweep had found it after a
/// request (once a minute): restarted within a minute of its start, a run at steps 433–716
/// read step 0.
#[test]
fn a_running_run_is_found_near_where_it_got_to_after_a_restart() {
    let dir = scratch("running-step");
    let data = dir.join("data");
    let (id, reached);
    {
        let server = Server::start(&data, None);
        let api = Api::new(&server);
        // Far longer than the test: still running when the server is killed.
        id = api.create("long.toml", &long_config(40.0));
        assert_eq!(api.post(&id, "start")["phase"], "running");
        let status = || api.call("GET", &format!("runs/{id}")).1;
        let start = Instant::now();
        // Past its first chunk, of one step, which times the next.
        reached = loop {
            let step = status()["step"].as_u64().unwrap();
            if step > 1 {
                break step;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "no step in a minute"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        // Saved at the end of the first chunk SAVE_EVERY after the save before, which may
        // have come just before `reached`: nobody asks for its pictures, so its chunks take
        // about 2 s, and 5 s leave room for one slowed by the tests beside it.
        std::thread::sleep(server::SAVE_EVERY + Duration::from_secs(5));
        let s = status();
        assert_eq!(
            s["phase"], "running",
            "it ended before the server was stopped: {s}"
        );
        assert!(s["step"].as_u64() > Some(reached), "{s}");
        // Dropped, the server is killed (SIGKILL): nothing is saved on the way out.
    }
    let server = Server::start(&data, None);
    let (_, s) = Api::new(&server).call("GET", &format!("runs/{id}"));
    assert_eq!(s["phase"], "interrupted");
    let found = s["step"].as_u64().unwrap();
    assert!(
        found >= reached,
        "a restart found step {found} of a run seen at {reached} more than {:?} before",
        server::SAVE_EVERY
    );
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// Runs nobody asks about are forgotten in their time, counted from the last request about
/// each: never started (created, or set up paused), after `--forget-unstarted`, their
/// directories with them; started and paused, after `--forget-paused`, or that long after a
/// request meanwhile. A request under way holds it off, however long it takes (an upload), and
/// counts from its end. A running run and a finished one are kept.
#[test]
fn runs_nobody_asks_about_are_forgotten_in_their_time() {
    let dir = scratch("forget");
    let data = dir.join("data");
    let (unstarted, paused) = (1.5, 4.0);
    let options = [
        "--threads",
        "1",
        "--forget-unstarted",
        "1.5",
        "--forget-paused",
        "4",
    ];
    let server = Server::start_with(&data, None, &options);
    let api = Api::new(&server);
    // The runs that take longest to set up first, so that the rest are watched from the start:
    // those kept, then the paused one, whose time is the longest.
    let running = api.create("running.toml", &long_config(60.0));
    api.post(&running, "start");
    let done = api.create("done.toml", CONFIG);
    api.post(&done, "start");
    let stopped = api.create("paused.toml", &long_config(30.0));
    api.post(&stopped, "start?paused=true");
    api.post(&stopped, "resume");
    assert_eq!(api.post(&stopped, "pause")["phase"], "paused");
    // A model file sent slowly, over longer than a run never started is kept.
    let uploading = api.create("files.toml", &files_config());
    let address = server.url.strip_prefix("http://").unwrap().to_string();
    // Half of it, then the rest: tiny_http reads a body under 1 KiB before it hands the
    // request on, so this one is larger.
    let head = format!(
        "PUT /api/runs/{uploading}/files/model/vp.npy HTTP/1.1\r\nHost: localhost\r\n\
         Content-Length: 4096\r\n\r\n"
    );
    let slow = std::thread::spawn(move || {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&[0; 2048]).unwrap();
        std::thread::sleep(Duration::from_millis(2500));
        stream.write_all(&[0; 2048]).unwrap();
        let mut answer = [0; 12];
        stream.read_exact(&mut answer).unwrap();
        (
            String::from_utf8_lossy(&answer).into_owned(),
            Instant::now(),
        )
    });
    let created = api.create("created.toml", CONFIG);
    let created_at = Instant::now();
    let held = api.create("held.toml", CONFIG);
    api.post(&held, "start?paused=true");
    let held_at = Instant::now();
    // The paused run's time from a request about it now: counted from its pause, setting the
    // rest up took more than all of it beside 14 busy loops on 4 cores (3 of 3 runs).
    assert_eq!(api.call("GET", &format!("runs/{stopped}")).0, 200);
    let stopped_at = Instant::now();
    // Watch them go, asking about the paused run once more, before its time.
    let mut gone = std::collections::HashMap::new();
    let mut asked = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    while gone.len() < 4 && Instant::now() < deadline {
        if asked.is_none() && stopped_at.elapsed() > Duration::from_millis(2500) {
            assert_eq!(api.call("GET", &format!("runs/{stopped}")).0, 200);
            asked = Some(Instant::now());
        }
        for id in [&created, &held, &stopped, &uploading, &running, &done] {
            if !gone.contains_key(id) && api.listed(id).is_none() {
                gone.insert(id.clone(), Instant::now());
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        server.client().follow(&done, false).unwrap().phase,
        Phase::Done
    );
    let (answer, uploaded_at) = slow.join().unwrap();
    assert_eq!(
        answer, "HTTP/1.1 200",
        "the upload outlasted the time it was kept for"
    );
    let went = |id: &String, from: Instant, time: f64| {
        let after = gone
            .get(id)
            .unwrap_or_else(|| panic!("{id} wasn't forgotten"))
            .saturating_duration_since(from)
            .as_secs_f64();
        // Never before its time, and in it give or take a busy machine.
        assert!(
            after > time - 0.2 && after < time + 2.5,
            "{id} went {after:.2} s after its last request, not {time} s"
        );
    };
    went(&created, created_at, unstarted);
    went(&held, held_at, unstarted);
    went(&uploading, uploaded_at, unstarted);
    went(&stopped, asked.unwrap(), paused);
    for id in [&created, &held, &stopped, &uploading] {
        removed(&data.join(id));
    }
    assert_eq!(api.listed(&running).unwrap()["phase"], "running");
    assert_eq!(api.listed(&done).unwrap()["phase"], "done");
    assert!(data.join(&done).join("out/vz.npy").exists());
    assert_eq!(gone.len(), 4, "{gone:?}");
    assert_eq!(api.call("DELETE", &format!("runs/{running}")).0, 200);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// [`CONFIG`] with its model in files to upload, `model/vp.npy` and the rest.
fn files_config() -> String {
    CONFIG.replace(
        "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1000.0\nrho = 2000.0",
        "[model.files]\nvp = \"model/vp.npy\"\nvs = \"model/vs.npy\"\nrho = \"model/rho.npy\"",
    )
}

/// A run's files come back as data, never as a page of the server's origin: a model file
/// named `.html` or `.svg` (a configuration may name any) holding a script was served as
/// text/html or image/svg+xml from the server's own origin, where its script could do what
/// the page does (start, delete, read every run). Now every file of a run, and every output,
/// is `application/octet-stream` (a TOML file plain text), sandboxed (CSP) and to be saved.
#[test]
fn a_runs_files_are_served_as_data_not_as_pages() {
    let dir = scratch("passive");
    let server = Server::start(&dir.join("data"), None);
    let api = Api::new(&server);
    let config = files_config()
        .replace("model/vp.npy", "model/vp.html")
        .replace("model/vs.npy", "model/vs.svg");
    let id = api.create("pages.toml", &config);
    let script = "<script>fetch('/api/runs', {method: 'POST', body: 'x'})</script>";
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\">{script}</svg>");
    for (name, body) in [("model/vp.html", script.to_string()), ("model/vs.svg", svg)] {
        let (code, s) = api.send("PUT", &format!("runs/{id}/files/{name}"), &body);
        assert_eq!(code, 200, "{name}: {s}");
        let mut r = ureq::get(&format!("{}/api/runs/{id}/files/{name}", server.url))
            .call()
            .unwrap();
        let header = |h: &str| r.headers().get(h).map(|v| v.to_str().unwrap().to_string());
        assert_eq!(
            header("content-type").as_deref(),
            Some("application/octet-stream"),
            "{name}"
        );
        assert_eq!(
            header("content-security-policy").as_deref(),
            Some("sandbox"),
            "{name}"
        );
        assert_eq!(
            header("content-disposition").as_deref(),
            Some("attachment"),
            "{name}"
        );
        assert_eq!(header("x-content-type-options").as_deref(), Some("nosniff"));
        assert_eq!(r.body_mut().read_to_string().unwrap(), body, "{name}");
    }
    // A finished run's outputs likewise, its pictures included.
    let done = api.create("done.toml", CONFIG);
    api.post(&done, "start");
    assert_eq!(
        server.client().follow(&done, false).unwrap().phase,
        Phase::Done
    );
    let (_, listed) = api.call("GET", &format!("runs/{done}/outputs"));
    let png = listed
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["path"].as_str())
        .find(|p| p.ends_with(".png"))
        .unwrap_or_else(|| panic!("no picture in {listed}"))
        .to_string();
    for output in ["run.json", png.as_str()] {
        let r = ureq::get(&format!("{}/api/runs/{done}/outputs/{output}", server.url))
            .call()
            .unwrap();
        let header = |h: &str| r.headers().get(h).map(|v| v.to_str().unwrap().to_string());
        assert_eq!(
            header("content-type").as_deref(),
            Some("application/octet-stream"),
            "{output}"
        );
        assert_eq!(
            header("content-security-policy").as_deref(),
            Some("sandbox"),
            "{output}"
        );
        assert_eq!(
            header("content-disposition").as_deref(),
            Some("attachment"),
            "{output}"
        );
    }
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// DELETE and `forget` answer at once while a model file of the run is still on its way,
/// however slowly (a laptop's lid shut, a tunnel hung): the upload holds no lock they wait
/// for while its body comes. They waited for as long as the client held the connection, the
/// run already off the list and its directory still on disk. The upload, ended, is answered
/// 404, and leaves nothing behind.
#[test]
fn deleting_a_run_waits_for_no_upload() {
    let dir = scratch("delete-uploading");
    let data = dir.join("data");
    let server = Server::start(&data, None);
    let api = Api::new(&server);
    let address = server.url.strip_prefix("http://").unwrap();
    for (how, path) in [("DELETE", ""), ("POST", "/forget")] {
        let id = api.create("files.toml", &files_config());
        // 4 KiB of 64, then nothing: tiny_http hands the request on once it has 1 KiB.
        let mut stream = TcpStream::connect(address).unwrap();
        write!(
            stream,
            "PUT /api/runs/{id}/files/model/vp.npy HTTP/1.1\r\nHost: localhost\r\n\
             Content-Length: 65536\r\n\r\n"
        )
        .unwrap();
        stream.write_all(&[0; 4096]).unwrap();
        let file = data.join(&id).join("model/vp.npy");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !file.exists() {
            assert!(Instant::now() < deadline, "the upload didn't begin");
            std::thread::sleep(Duration::from_millis(10));
        }
        let asked = Instant::now();
        let (code, answer) = std::thread::scope(|s| {
            let request = s.spawn(|| api.call(how, &format!("runs/{id}{path}")));
            while !request.is_finished() && asked.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(10));
            }
            // Unanswered: the upload ends, failed, which lets the request through.
            if !request.is_finished() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            request.join().unwrap()
        });
        let took = asked.elapsed();
        assert!(
            took < Duration::from_secs(2),
            "{how} runs/{id}{path} waited {took:?} for the upload"
        );
        assert_eq!((code, &answer["deleted"]), (200, &serde_json::json!(id)));
        assert_eq!(api.call("GET", &format!("runs/{id}")).0, 404);
        removed(&data.join(&id));
        // The rest of the file: answered as the run is, gone, and written nowhere.
        stream.write_all(&[0; 65536 - 4096]).unwrap();
        let mut head = [0; 12];
        stream.read_exact(&mut head).unwrap();
        assert_eq!(String::from_utf8_lossy(&head), "HTTP/1.1 404");
        assert!(!data.join(&id).exists());
    }
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A model file is the run's once an upload of it has ended well, and served from then: one
/// broken off (the client gone mid-body) ended with no error, so the part that came was
/// taken for the file, the run ready to start on it, and sent to whoever asked.
#[test]
fn a_file_is_the_runs_once_its_upload_has_ended_well() {
    let dir = scratch("upload-broken");
    let data = dir.join("data");
    let server = Server::start(&data, None);
    let api = Api::new(&server);
    let address = server.url.strip_prefix("http://").unwrap();
    let id = api.create("files.toml", &files_config());
    let get = |name: &str| {
        let url = format!("{}/api/runs/{id}/files/{name}", server.url);
        let mut r = api.agent.get(&url).call().unwrap();
        (r.status().as_u16(), r.body_mut().read_to_vec().unwrap())
    };
    assert_eq!(get("model/vp.npy").0, 404);
    // 4 KiB of 64: tiny_http hands the request on once it has 1 KiB.
    let mut stream = TcpStream::connect(address).unwrap();
    write!(
        stream,
        "PUT /api/runs/{id}/files/model/vp.npy HTTP/1.1\r\nHost: localhost\r\n\
         Content-Length: 65536\r\n\r\n"
    )
    .unwrap();
    stream.write_all(&[7; 4096]).unwrap();
    let file = data.join(&id).join("model/vp.npy");
    let deadline = Instant::now() + Duration::from_secs(5);
    while fs::metadata(&file).map_or(0, |m| m.len()) < 4096 {
        assert!(Instant::now() < deadline, "the upload didn't begin");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(get("model/vp.npy").0, 404, "served while on its way");
    // Broken off: answered 400 to nobody, the run needing the file as before.
    stream.shutdown(std::net::Shutdown::Both).unwrap();
    let needs = |file: &str| {
        let (_, status) = api.call("GET", &format!("runs/{id}"));
        let needs = status["needs"].as_array().unwrap();
        needs.iter().any(|n| n == file)
    };
    for _ in 0..20 {
        assert!(needs("model/vp.npy"), "a part taken for the file");
        assert_eq!(get("model/vp.npy").0, 404, "served though broken off");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fs::metadata(&file).unwrap().len(), 4096);
    let (code, s) = api.call("POST", &format!("runs/{id}/start"));
    assert!(code == 409 && error(&s).contains("model/vp.npy"), "{s}");
    // Sent whole, it is the run's and served.
    let (code, s) = api.send("PUT", &format!("runs/{id}/files/model/vp.npy"), "whole");
    assert_eq!(code, 200, "{s}");
    assert!(!needs("model/vp.npy") && needs("model/vs.npy"));
    assert_eq!(get("model/vp.npy"), (200, b"whole".to_vec()));
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// An upload says how long it is. A body sent in chunks ends, for all the server can tell,
/// wherever its connection does, so a file cut off inside a chunk was taken for the whole;
/// and a body with no length at all is empty, taken for an empty file. Both are refused
/// before anything is written, the run needing the file as before. A length that isn't one
/// is tiny_http's to refuse (400, since 0.12.2: a body's end must be certain), before
/// `serve` sees the request; `serve` refused it with 411 before.
#[test]
fn an_upload_says_how_long_it_is() {
    let dir = scratch("upload-length");
    let data = dir.join("data");
    let server = Server::start(&data, None);
    let api = Api::new(&server);
    let address = server.url.strip_prefix("http://").unwrap();
    let id = api.create("files.toml", &files_config());
    let needs = |file: &str| {
        let (_, status) = api.call("GET", &format!("runs/{id}"));
        let needs = status["needs"].as_array().unwrap();
        needs.iter().any(|n| n == file)
    };
    // What the server answers to a request written out by hand, the connection's sending
    // side then closed: all of it, to the end.
    let answer = |headers: &str, body: &[u8]| {
        let mut stream = TcpStream::connect(address).unwrap();
        write!(
            stream,
            "PUT /api/runs/{id}/files/model/vp.npy HTTP/1.1\r\nHost: localhost\r\n\
             Connection: close\r\n{headers}\r\n"
        )
        .unwrap();
        stream.write_all(body).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        String::from_utf8_lossy(&answer).into_owned()
    };
    let file = data.join(&id).join("model/vp.npy");
    for (what, headers, body, refusal) in [
        // 4 KiB of a chunk declared 64 KiB long, then nothing.
        (
            "cut off inside a chunk",
            "Transfer-Encoding: chunked\r\n",
            [&b"10000\r\n"[..], &[7; 4096]].concat(),
            "411",
        ),
        // Whole, as far as its chunks say: refused alike, since the one above read the same.
        (
            "in chunks, whole",
            "Transfer-Encoding: chunked\r\n",
            b"5\r\nwhole\r\n0\r\n\r\n".to_vec(),
            "411",
        ),
        ("with no length", "", Vec::new(), "411"),
        (
            "with a length that isn't one",
            "Content-Length: some\r\n",
            Vec::new(),
            "400",
        ),
    ] {
        let answer = answer(headers, &body);
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {refusal}")),
            "{what}: {answer}"
        );
        // `serve`'s refusal says why; tiny_http's is empty.
        if refusal == "411" {
            assert!(answer.contains("Content-Length"), "{what}: {answer}");
        }
        assert!(needs("model/vp.npy"), "{what}: taken for the file");
        assert!(!file.exists(), "{what}: written");
        let (code, s) = api.call("POST", &format!("runs/{id}/start"));
        assert!(
            code == 409 && error(&s).contains("model/vp.npy"),
            "{what}: {s}"
        );
    }
    // With its length it is the run's, as before.
    let (code, s) = api.send("PUT", &format!("runs/{id}/files/model/vp.npy"), "whole");
    assert_eq!(code, 200, "{s}");
    assert!(!needs("model/vp.npy") && needs("model/vs.npy"));
    assert_eq!(fs::read(&file).unwrap(), b"whole");
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A plus sign in a file's name is a plus, sent as it is or escaped: it was read as the
/// space a form writes as one, so the run "didn't need" the file and never got it.
#[test]
fn a_plus_sign_in_a_files_name_is_a_plus() {
    let dir = scratch("plus");
    let server = Server::start(&dir.join("data"), None);
    let api = Api::new(&server);
    let config = files_config().replace("model/vp.npy", "model/vp+1.npy");
    let id = api.create("files.toml", &config);
    let (code, s) = api.send("PUT", &format!("runs/{id}/files/model/vp+1.npy"), "vp");
    assert_eq!(code, 200, "{s}");
    let needs = s["needs"].as_array().unwrap();
    assert!(!needs.iter().any(|n| n == "model/vp+1.npy"), "{s}");
    for (name, found) in [
        ("model/vp+1.npy", true),
        ("model/vp%2B1.npy", true),
        ("model/vp%201.npy", false),
    ] {
        let url = format!("{}/api/runs/{id}/files/{name}", server.url);
        let mut r = api.agent.get(&url).call().unwrap();
        let answer = (r.status().as_u16(), r.body_mut().read_to_vec().unwrap());
        if found {
            assert_eq!(answer, (200, b"vp".to_vec()), "{name}");
        } else {
            assert_eq!(answer.0, 404, "{name}");
        }
    }
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A plane's index, a gather's rows and first sample and a volume's blocks are whole numbers
/// from 0, and anything else is refused in words: `-1`, `1.5` and `nan` were read as 0, 1 and
/// 0, and drew another plane than the one asked for.
#[test]
fn counts_and_indices_must_be_whole_numbers() {
    let dir = scratch("whole");
    let server = Server::start(&dir.join("data"), None);
    let api = Api::new(&server);
    let id = api.create("run.toml", CONFIG);
    api.post(&id, "start?paused=true");
    for (path, key) in [
        ("section?field=vz&plane=xz", "index"),
        ("underlay?plane=xz", "index"),
        ("gather?component=vz", "rows"),
        ("gather?component=vz&format=f32", "from"),
        ("volume?", "blocks"),
    ] {
        for bad in ["-1", "1.5", "nan", "1e2", "", "+3"] {
            let (code, answer) = api.call("GET", &format!("runs/{id}/{path}&{key}={bad}"));
            assert_eq!(code, 400, "{path} with {key}={bad:?}: {answer}");
            let wanted = format!("{key} must be a whole number");
            assert!(error(&answer).contains(&wanted), "{answer}");
        }
        let url = format!("{}/api/runs/{id}/{path}&{key}=3", server.url);
        let good = api.agent.get(&url).call().unwrap();
        assert_eq!(good.status().as_u16(), 200, "{path} with {key}=3");
    }
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// Waits for `dir` to be removed: a run forgotten is taken off the list first.
fn removed(dir: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while dir.exists() {
        assert!(Instant::now() < deadline, "{} is left", dir.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `forget`, which the page sends as it leaves: a run never started (created, or set up paused,
/// an inversion too) is deleted with its directory, answered as DELETE answers; a run started,
/// whether running, paused or done, is kept and answered 409; an unknown run 404.
#[test]
fn forget_deletes_only_a_run_never_started() {
    let dir = scratch("forget-call");
    let data = dir.join("data");
    let server = Server::start(&data, None);
    let api = Api::new(&server);
    let forget = |id: &str| api.call("POST", &format!("runs/{id}/forget"));
    let forgotten = |id: &str| {
        let (code, answer) = forget(id);
        assert_eq!(
            (code, &answer["deleted"]),
            (200, &serde_json::json!(id)),
            "{answer}"
        );
        assert_eq!(api.call("GET", &format!("runs/{id}")).0, 404);
        assert!(!data.join(id).exists());
    };
    let created = api.create("created.toml", CONFIG);
    forgotten(&created);
    assert_eq!(forget(&created).0, 404);
    let held = api.create("held.toml", CONFIG);
    api.post(&held, "start?paused=true");
    forgotten(&held);
    // An inversion set up paused: its thread, waiting to be resumed, writes nothing after.
    let (start, truth) = inversion_pair();
    let (code, s) = api.send("POST", "runs?name=sphere.toml&kind=inversion", &start);
    assert_eq!(code, 200, "{s}");
    let inversion = s["id"].as_str().unwrap().to_string();
    let (code, s) = api.send("PUT", &format!("runs/{inversion}/files/truth.toml"), &truth);
    assert_eq!(code, 200, "{s}");
    api.post(&inversion, "start?paused=true");
    forgotten(&inversion);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!data.join(&inversion).exists());

    // Started: kept, whatever it is doing.
    let running = api.create("running.toml", &long_config(30.0));
    api.post(&running, "start");
    let paused = api.create("paused.toml", &long_config(30.0));
    api.post(&paused, "start?paused=true");
    api.post(&paused, "resume");
    api.post(&paused, "pause");
    let done = api.create("done.toml", CONFIG);
    api.post(&done, "start");
    assert_eq!(
        server.client().follow(&done, false).unwrap().phase,
        Phase::Done
    );
    for (id, phase) in [(&running, "running"), (&paused, "paused"), (&done, "done")] {
        let (code, e) = forget(id);
        assert_eq!(code, 409, "{e}");
        assert!(error(&e).contains("the run has been started"), "{e}");
        assert_eq!(api.listed(id).unwrap()["phase"], phase);
        assert!(data.join(id).exists());
    }
    assert_eq!(forget("nonesuch").0, 404);
    assert_eq!(api.call("DELETE", &format!("runs/{running}")).0, 200);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A run made with a key (`POST /api/runs?key=`, the page's Run) is made once: the request
/// sent again with the key, as after an answer lost on its way, is answered the run it made,
/// as it is now, and makes no other; another key or none makes another. Once the run is gone
/// its key makes a new one. A key that isn't 1 to 64 letters, digits, `-` or `_` is refused.
#[test]
fn a_run_made_with_a_key_is_made_once() {
    let dir = scratch("keyed");
    let data = dir.join("data");
    let server = Server::start(&data, None);
    let api = Api::new(&server);
    let make = |query: &str| {
        let (code, s) = api.send("POST", &format!("runs?name=keyed.toml{query}"), CONFIG);
        assert_eq!(code, 200, "{s}");
        s["id"].as_str().unwrap().to_string()
    };
    let first = make("&key=0123456789abcdef");
    // Sent again, before and after the run has moved on: the same run, as it is.
    assert_eq!(make("&key=0123456789abcdef"), first);
    api.post(&first, "start?paused=true");
    let (code, again) = api.send("POST", "runs?name=keyed.toml&key=0123456789abcdef", CONFIG);
    assert_eq!(
        (code, again["id"].as_str(), again["phase"].as_str()),
        (200, Some(first.as_str()), Some("paused"))
    );
    let listed = |name: &str| {
        let (_, list) = api.call("GET", "runs");
        list.as_array()
            .unwrap()
            .iter()
            .filter(|r| r["name"] == name)
            .count()
    };
    assert_eq!(listed("keyed.toml"), 1);
    // Another key, or none, is another run.
    let other = make("&key=another_key-2");
    let unkeyed = make("");
    assert_eq!(listed("keyed.toml"), 3);
    assert!(other != first && unkeyed != first && other != unkeyed);
    // Gone, its key makes a run anew.
    assert_eq!(api.call("POST", &format!("runs/{first}/forget")).0, 200);
    let anew = make("&key=0123456789abcdef");
    assert_ne!(anew, first);
    for bad in ["", "a%20b", "%C3%A9", &"k".repeat(65)] {
        let (code, e) = api.send("POST", &format!("runs?name=keyed.toml&key={bad}"), CONFIG);
        assert_eq!(code, 400, "{bad}: {e}");
        assert!(error(&e).contains("key"), "{e}");
    }
    assert_eq!(listed("keyed.toml"), 3);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// When each run was last asked about, read from `status.json` in `data`.
fn seen_on_disk(data: &Path, id: &str) -> Option<f64> {
    let text = fs::read_to_string(data.join(id).join("status.json")).ok()?;
    serde_json::from_str::<serde_json::Value>(&text).ok()?["seen"].as_f64()
}

/// Whether a run started, and when it was last asked about, outlast a restart, which the time
/// until it is forgotten goes on through. Interrupted by the restart, a run never started is
/// forgotten in its time, and one that started is kept, as a failed run is.
#[test]
fn forgetting_goes_on_from_the_last_request_across_a_restart() {
    let dir = scratch("forget-restart");
    let data = dir.join("data");
    let (long_ago, lately, ran, ahead);
    let (asked_long_ago, asked_lately);
    {
        // Long enough to keep them all, short enough to write `seen` down within a second.
        let options = ["--forget-unstarted", "60", "--forget-paused", "60"];
        let server = Server::start_with(&data, None, &options);
        let api = Api::new(&server);
        // Written down once it has moved: within a second.
        let written = |id: &str, seen: f64| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while seen_on_disk(&data, id) != Some(seen) {
                assert!(
                    Instant::now() < deadline,
                    "{id}'s seen {seen} isn't written"
                );
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        ran = api.create("ran.toml", &long_config(30.0));
        api.post(&ran, "start?paused=true");
        api.post(&ran, "resume");
        api.post(&ran, "pause");
        long_ago = api.create("long-ago.toml", CONFIG);
        api.post(&long_ago, "start?paused=true");
        assert_eq!(api.call("GET", &format!("runs/{long_ago}")).0, 200);
        asked_long_ago = api.listed(&long_ago).unwrap()["seen"].as_f64().unwrap();
        written(&long_ago, asked_long_ago);
        std::thread::sleep(Duration::from_secs(3));
        lately = api.create("lately.toml", CONFIG);
        api.post(&lately, "start?paused=true");
        let created = api.listed(&lately).unwrap()["seen"].as_f64().unwrap();
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(api.call("GET", &format!("runs/{lately}")).0, 200);
        asked_lately = api.listed(&lately).unwrap()["seen"].as_f64().unwrap();
        assert!(
            asked_lately > created + 1.0,
            "{asked_lately} after {created}"
        );
        written(&lately, asked_lately);
        ahead = api.create("ahead.toml", CONFIG);
        api.post(&ahead, "start?paused=true");
    }
    // Last asked about, says its status, ten days from now: written while the clock was ahead,
    // which has been stepped back since.
    let path = data.join(&ahead).join("status.json");
    let mut status: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    status["seen"] = serde_json::json!(wall() + 864_000.0);
    fs::write(&path, status.to_string()).unwrap();
    // A server that forgets a run never started 4 s after it was last asked about: more than
    // that since the run asked about long ago, less since the one asked about lately.
    let restarted = Instant::now();
    let options = ["--forget-unstarted", "4", "--forget-paused", "4"];
    let server = Server::start_with(&data, None, &options);
    let api = Api::new(&server);
    assert!(wall() - asked_long_ago > 4.0 && wall() - asked_lately < 3.0);
    let s = api.listed(&lately).unwrap();
    assert_eq!(s["phase"], "interrupted");
    assert_eq!(
        (s["started"].as_bool(), s["seen"].as_f64()),
        (Some(false), Some(asked_lately))
    );
    let s = api.listed(&ran).unwrap();
    assert_eq!(
        (s["phase"].as_str(), s["started"].as_bool()),
        (Some("interrupted"), Some(true))
    );
    // The one asked about long ago goes at once, as it would have without the restart (counted
    // from the restart, it would stay 4 s).
    while api.listed(&long_ago).is_some() {
        assert!(
            restarted.elapsed() < Duration::from_secs(2),
            "{long_ago} is kept"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // The one asked about lately goes 4 s after it was.
    while api.listed(&lately).is_some() {
        assert!(wall() - asked_lately < 6.5, "{lately} is kept");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(wall() - asked_lately > 3.8, "{lately} went early");
    // The one asked about in the future goes as one asked about as the server loaded it, not
    // ten days and 4 s from now.
    while api.listed(&ahead).is_some() {
        assert!(restarted.elapsed().as_secs_f64() < 6.5, "{ahead} is kept");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        restarted.elapsed().as_secs_f64() > 3.8,
        "{ahead} went early"
    );
    removed(&data.join(&ahead));
    removed(&data.join(&lately));
    removed(&data.join(&long_ago));
    // The one that started is kept, though nobody has asked about it for longer than either.
    assert_eq!(api.listed(&ran).unwrap()["phase"], "interrupted");
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// An LD_PRELOAD shim that puts the wall clock (CLOCK_REALTIME) ahead by the whole seconds in
/// the file `CLOCKSHIFT_FILE` names, read at each call, as NTP or settimeofday would step it,
/// and leaves the monotonic clock as it is.
#[cfg(target_os = "linux")]
const CLOCK_SHIFT: &str = r#"
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
static int (*real)(clockid_t, struct timespec *);
int clock_gettime(clockid_t id, struct timespec *ts) {
    if (!real) real = dlsym(RTLD_NEXT, "clock_gettime");
    int r = real(id, ts);
    const char *path = getenv("CLOCKSHIFT_FILE");
    FILE *f = r == 0 && id == CLOCK_REALTIME && path ? fopen(path, "r") : NULL;
    if (f) {
        long seconds = 0;
        if (fscanf(f, "%ld", &seconds) == 1) ts->tv_sec += seconds;
        fclose(f);
    }
    return r;
}
"#;

/// A step of the wall clock while the server runs (NTP or chrony correcting it, settimeofday,
/// a virtual machine restored from a snapshot) brings no run nearer being forgotten, since the
/// server counts the time since a request on the monotonic clock. Counted on the wall clock, a
/// step of 25 h forgot a paused run that had started, and one never started, at the next
/// sweep. On Linux, where LD_PRELOAD steps the server's clock alone, and where `cc` builds the
/// shim that does it.
#[cfg(target_os = "linux")]
#[test]
fn a_step_of_the_wall_clock_forgets_nothing() {
    let dir = scratch("clock-step");
    let (source, shim) = (dir.join("shift.c"), dir.join("shift.so"));
    fs::write(&source, CLOCK_SHIFT).unwrap();
    let built = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .arg(&shim)
        .arg(&source)
        .arg("-ldl")
        .status();
    if !built.is_ok_and(|s| s.success()) {
        eprintln!("skipped: cc didn't build the shim that steps the clock");
        return;
    }
    let shift = dir.join("shift");
    fs::write(&shift, "0").unwrap();
    let data = dir.join("data");
    let options = [
        "--threads",
        "1",
        "--forget-unstarted",
        "4",
        "--forget-paused",
        "60",
    ];
    let env = [("LD_PRELOAD", shim.as_path()), ("CLOCKSHIFT_FILE", &shift)];
    let server = Server::start_in(&data, None, &options, &env);
    let api = Api::new(&server);
    let stopped = api.create("paused.toml", &long_config(30.0));
    api.post(&stopped, "start?paused=true");
    api.post(&stopped, "resume");
    assert_eq!(api.post(&stopped, "pause")["phase"], "paused");
    let held = api.create("held.toml", CONFIG);
    api.post(&held, "start?paused=true");
    let held_at = Instant::now();
    let before = api.listed(&held).unwrap()["seen"].as_f64().unwrap();
    fs::write(&shift, "90000").unwrap();
    // The sweep looks every 67 ms.
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        api.listed(&stopped).is_some(),
        "the paused run is forgotten"
    );
    assert!(api.listed(&held).is_some(), "the run held is forgotten");
    // Its time goes on all the same, and a request is seen at the clock's time.
    while api.listed(&held).is_some() {
        assert!(held_at.elapsed() < Duration::from_secs(7), "{held} is kept");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(held_at.elapsed().as_secs_f64() > 3.8, "{held} went early");
    assert_eq!(api.call("GET", &format!("runs/{stopped}")).0, 200);
    let seen = api.listed(&stopped).unwrap()["seen"].as_f64().unwrap();
    assert!(seen > before + 90_000.0, "seen {seen}, before {before}");
    assert_eq!(api.call("DELETE", &format!("runs/{stopped}")).0, 200);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A 2D run (one node across y) with no snapshots.
const CONFIG_2D: &str = r#"
[grid]
points = [40, 1, 30]
spacing = 10.0
[time]
duration = 0.05
[boundary]
pml_width = 6
[[model.layer]]
top = 0.0
vp = 2000.0
vs = 1000.0
rho = 2000.0
[[source]]
position = [200.0, 0.0, 100.0]
explosion = 1e12
wavelet = { kind = "ricker", frequency = 10.0 }
[receivers]
components = ["vz", "p"]
[[receivers.line]]
from = [100.0, 0.0, 0.0]
to = [300.0, 0.0, 0.0]
count = 4
"#;

/// A 2D run's planes one node thick draw, and the run carries on. Their pictures once panicked
/// the request, and the panic poisoned the run's lock: it never stepped again and every later
/// picture of it failed.
#[test]
fn a_2d_run_draws_its_thin_planes_and_carries_on() {
    let dir = scratch("thin");
    let server = Server::start(&dir.join("data"), None);
    let u = &server.url;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut created = agent
        .post(&format!("{u}/api/runs?name=2d.toml"))
        .send(CONFIG_2D)
        .unwrap();
    let body = created.body_mut().read_to_string().unwrap();
    let id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let started = agent
        .post(&format!("{u}/api/runs/{id}/start?paused=true"))
        .send("")
        .unwrap();
    assert_eq!(started.status().as_u16(), 200);
    let section = |plane: &str, index: usize| {
        let mut r = agent
            .get(&format!(
                "{u}/api/runs/{id}/section?field=vz&plane={plane}&index={index}"
            ))
            .call()
            .unwrap();
        let code = r.status().as_u16();
        (code, r.body_mut().read_to_vec().unwrap())
    };
    for (plane, index) in [("xy", 5), ("yz", 20), ("xz", 0)] {
        let (code, png) = section(plane, index);
        assert_eq!(code, 200, "{plane}: {}", String::from_utf8_lossy(&png));
        assert!(png.starts_with(b"\x89PNG"), "{plane}");
    }
    let r = server.client();
    assert_eq!(r.status(&id).unwrap().phase, Phase::Paused);
    let resumed = agent
        .post(&format!("{u}/api/runs/{id}/resume"))
        .send("")
        .unwrap();
    assert_eq!(resumed.status().as_u16(), 200);
    let end = r.follow(&id, false).unwrap();
    assert_eq!(end.phase, Phase::Done, "{:?}", end.error);
    assert_eq!(end.step, end.total_steps);
    assert_eq!(section("xy", 5).0, 200);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// Sections and gathers come in the colour map asked for (`map`): classic by default, dark
/// or grey, and nothing else.
#[test]
fn pictures_come_in_the_colour_map_asked_for() {
    let dir = scratch("maps");
    let server = Server::start(&dir.join("data"), None);
    let u = &server.url;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut created = agent
        .post(&format!("{u}/api/runs?name=2d.toml"))
        .send(CONFIG_2D)
        .unwrap();
    let body = created.body_mut().read_to_string().unwrap();
    let id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    agent
        .post(&format!("{u}/api/runs/{id}/start"))
        .send("")
        .unwrap();
    let end = server.client().follow(&id, false).unwrap();
    assert_eq!(end.phase, Phase::Done, "{:?}", end.error);
    let picture = |what: &str| {
        let mut r = agent
            .get(&format!("{u}/api/runs/{id}/{what}"))
            .call()
            .unwrap();
        let code = r.status().as_u16();
        (code, r.body_mut().read_to_vec().unwrap())
    };
    for what in [
        "section?field=vz&plane=xz&index=0",
        "gather?component=vz&rows=20",
    ] {
        let classic = picture(what);
        assert_eq!(classic.0, 200, "{what}");
        assert_eq!(picture(&format!("{what}&map=classic")), classic, "{what}");
        for map in ["dark", "grey"] {
            let (code, png) = picture(&format!("{what}&map={map}"));
            assert_eq!(code, 200, "{what} {map}");
            assert!(
                png.starts_with(b"\x89PNG") && png != classic.1,
                "{what} {map}"
            );
        }
        let (code, body) = picture(&format!("{what}&map=rainbow"));
        assert_eq!(code, 400, "{what}");
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("unknown colour map rainbow"), "{body}");
    }
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// Asked for as values (`format=f32`), a section, the model under it and the traces are what
/// a run of the same configuration here holds, to the bit; the traces from a sample on are
/// those samples of each trace, and a format the server doesn't know is refused.
#[test]
fn values_come_as_the_runs_own_floats() {
    let dir = scratch("values");
    let server = Server::start(&dir.join("data"), None);
    let u = &server.url;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut created = agent
        .post(&format!("{u}/api/runs?name=values.toml"))
        .send(CONFIG)
        .unwrap();
    let body = created.body_mut().read_to_string().unwrap();
    let id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    agent
        .post(&format!("{u}/api/runs/{id}/start"))
        .send("")
        .unwrap();
    let end = server.client().follow(&id, false).unwrap();
    assert_eq!(end.phase, Phase::Done, "{:?}", end.error);
    // The same run here, to its end.
    let cfg = Config::from_toml(CONFIG).unwrap();
    let mut here = vibe_rations::view::View::new(
        vibe_rations::simulation::Simulation::new(&cfg, &dir).unwrap(),
    );
    while here.advance(1000, None).unwrap() > 0 {}
    let get = |what: &str| {
        let mut r = agent
            .get(&format!("{u}/api/runs/{id}/{what}"))
            .call()
            .unwrap();
        let code = r.status().as_u16();
        let header = |name: &str| -> usize {
            r.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<f64>().ok())
                .map_or(usize::MAX, |v| v as usize)
        };
        let shape = [header("X-Width"), header("X-Height")];
        let counts = [
            header("X-Receivers"),
            header("X-Samples"),
            header("X-Recorded"),
            header("X-From"),
        ];
        let clip = r
            .headers()
            .get("X-Clip")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<f32>().ok());
        let bytes = r.body_mut().read_to_vec().unwrap();
        let floats: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| f32::from_le_bytes(b))
            .collect();
        (code, shape, counts, clip, floats)
    };
    let (code, shape, _, clip, values) = get("section?field=p&plane=xz&index=12&format=f32");
    assert_eq!(code, 200);
    let want = here.section_values("p", "xz", 12).unwrap();
    assert_eq!(shape, [want.slice.width, want.slice.height]);
    assert_eq!(clip, Some(want.clip));
    assert_eq!(values, want.slice.values);
    let (code, shape, _, _, model) = get("underlay?plane=xz&index=12");
    assert_eq!(code, 200);
    let underlay = here.underlay("xz", 12).unwrap();
    assert_eq!(shape, [underlay.width, underlay.height]);
    assert_eq!(
        model,
        [
            underlay.shade.clone(),
            underlay.vp.clone(),
            underlay.vs.clone(),
            underlay.rho.clone()
        ]
        .concat()
    );
    let (receivers, samples, recorded, traces) = here.traces("vz").unwrap();
    let (code, _, counts, _, all) = get("gather?component=vz&format=f32");
    assert_eq!(code, 200);
    assert_eq!(counts, [receivers, samples, recorded, 0]);
    assert_eq!(all, traces);
    let (_, _, counts, _, tail) = get("gather?component=vz&format=f32&from=7");
    assert_eq!(counts[3], 7);
    let want: Vec<f32> = traces
        .chunks(samples)
        .flat_map(|t| &t[7..recorded])
        .copied()
        .collect();
    assert_eq!(tail, want);
    let (code, ..) = get("section?field=p&plane=xz&index=12&format=rgb");
    assert_eq!(code, 400);
    // The traces as a file and the configuration the run was made from, as the page asks
    // for them.
    let file = |what: &str| {
        let mut r = agent
            .get(&format!("{u}/api/runs/{id}/{what}"))
            .call()
            .unwrap();
        (r.status().as_u16(), r.body_mut().read_to_vec().unwrap())
    };
    assert_eq!(file("traces/vz.npy"), (200, here.traces_npy("vz").unwrap()));
    assert_eq!(file("traces/vz"), (200, here.traces_npy("vz").unwrap()));
    assert_eq!(file("traces/vw.npy").0, 400);
    assert_eq!(file("config"), (200, CONFIG.as_bytes().to_vec()));
    assert_eq!(file("configuration").0, 404);
    // |v| in a volume, a byte a block, with its shape and scale.
    let mut r = agent
        .get(&format!("{u}/api/runs/{id}/volume?blocks=1000"))
        .call()
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let header = |name: &str| r.headers().get(name).unwrap().to_str().unwrap().to_string();
    let want = here.volume(1000).unwrap();
    let shape = ["X-Width", "X-Height", "X-Depth"].map(|n| header(n).parse::<usize>().unwrap());
    assert_eq!(shape, want.shape);
    assert_eq!(header("X-Stride").parse::<usize>().unwrap(), want.stride);
    assert_eq!(header("X-Max").parse::<f32>().unwrap(), want.max);
    assert_eq!(header("X-Clip").parse::<f32>().unwrap(), want.clip);
    assert_eq!(r.body_mut().read_to_vec().unwrap(), want.values);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A headless run steps in long chunks, but its status answers at once throughout: std's
/// Mutex isn't fair, and with the status under the wavefield's lock a request once waited out
/// a whole run.
#[test]
fn status_answers_promptly_during_a_headless_run() {
    let dir = scratch("prompt");
    let config = dir.join("long.toml");
    let text = CONFIG
        .replace("points = [24, 24, 20]", "points = [72, 72, 64]")
        .replace("duration = 0.05", "duration = 2.0")
        .replace("[[snapshot]]", "[[snapshot.ignored]]");
    // No snapshots: just a run long enough for several headless chunks.
    let text = text[..text.find("[[snapshot.ignored]]").unwrap()].to_string();
    fs::write(&config, text).unwrap();
    let server = Server::start(&dir.join("data"), None);
    let r = server.client();
    let id = r.submit(&config).unwrap().id;
    let mut steps = Vec::new();
    for _ in 0..6 {
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        let s = r.status(&id).unwrap();
        let waited = start.elapsed();
        assert!(
            waited < Duration::from_millis(300),
            "status took {waited:?}"
        );
        if s.phase == Phase::Running {
            assert!(s.headless, "nobody asked for pictures");
            steps.push(s.step);
        }
    }
    assert!(steps.len() >= 2, "the run should still be going: {steps:?}");
    assert_eq!(r.follow(&id, false).unwrap().phase, Phase::Done);
    fs::remove_dir_all(dir).unwrap();
}

/// The start of a small synthetic inversion (two shots, the top held fixed) and its truth, with
/// a faster sphere, sampled alike: what the web page sends.
fn inversion_pair() -> (String, String) {
    let config = |sphere: &str, inversion: &str| {
        format!(
            r#"
[grid]
points = [24, 20, 18]
spacing = 10.0
[time]
duration = 0.15
dt = 5e-4
[boundary]
pml_width = 4
pml_vp_max = 2700.0
[scheme]
coefficients = "taylor"
[[model.layer]]
top = 0.0
vp = 2400.0
vs = 1300.0
rho = 2100.0
{sphere}
[[source]]
position = [80.0, 90.0, 30.0]
force = [0.0, 0.0, 1e9]
wavelet = {{ kind = "ricker", frequency = 15.0 }}
[[source]]
position = [150.0, 100.0, 30.0]
force = [1e9, 0.0, 0.0]
wavelet = {{ kind = "ricker", frequency = 15.0 }}
[receivers]
components = ["vx", "vz"]
[[receivers.line]]
from = [60.0, 70.0, 0.0]
to = [170.0, 70.0, 0.0]
count = 12
{inversion}
"#
        )
    };
    let sphere = "[[model.sphere]]\ncenter = [115.0, 95.0, 100.0]\nradius = 25.0\n\
                  vp = 2600.0\nvs = 1450.0\nrho = 2100.0";
    (
        config(
            "",
            "[inversion]\nobserved = \"observed\"\niterations = 2\nfixed_above = 40.0",
        ),
        config(sphere, ""),
    )
}

/// An inversion on the server ends where the same inversion here does, bit for bit; it
/// pictures and writes what the page and `invert` expect, and lists as one.
#[test]
fn an_inversion_on_the_server_gives_what_one_here_does() {
    use vibe_rations::config::Config;
    use vibe_rations::server::Kind;
    use vibe_rations::view::InversionView;

    let dir = scratch("inversion");
    let (start, truth) = inversion_pair();
    let server = Server::start(&dir.join("data"), None);
    let u = &server.url;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let post = |path: &str, body: &str| {
        let mut r = agent.post(&format!("{u}{path}")).send(body).unwrap();
        (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
    };
    // Its memory, more than a forward run's; and no [inversion], no inversion.
    let peak = |body: &str| {
        serde_json::from_str::<serde_json::Value>(body).unwrap()["peak"]
            .as_u64()
            .unwrap()
    };
    let (code, inversion) = post("/api/estimate?kind=inversion", &start);
    assert_eq!(code, 200, "{inversion}");
    assert!(peak(&inversion) > peak(&post("/api/estimate", &start).1));
    assert_eq!(post("/api/runs?kind=inversion", &truth).0, 400);

    let r = server.client();
    let s = r.submit_inversion("sphere.toml", &start, &truth).unwrap();
    assert_eq!((s.kind, s.total_steps), (Kind::Inversion, 5));
    let end = r.follow(&s.id, false).unwrap();
    assert_eq!(end.phase, Phase::Done, "{:?}", end.error);
    let status = end.inversion.unwrap();
    assert_eq!(status["history"].as_array().unwrap().len(), 2);
    assert_eq!(end.step, 5);
    assert!(remote::progress_line(&r.status(&s.id).unwrap()).contains("5/5 units"));

    // The same here.
    let base = Path::new(".");
    let (start_cfg, truth_cfg) = (
        Config::from_toml(&start).unwrap(),
        Config::from_toml(&truth).unwrap(),
    );
    let mut here = InversionView::new(&start_cfg, &truth_cfg, base).unwrap();
    while here.advance().unwrap() {}
    assert_eq!(here.status()["misfit"], status["misfit"]);
    let out = dir.join("out");
    assert!(r.download(&s.id, &out).unwrap() >= 4);
    assert_eq!(
        fs::read(out.join("vs.npy")).unwrap(),
        here.pictures.npy("vs").unwrap()
    );
    let summary: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(out.join("inversion.json")).unwrap()).unwrap();
    assert_eq!(summary["iterations"].as_array().unwrap().len(), 2);
    // How fast its runs went, as `invert` records it: more than its gradients' worth of
    // forward runs, at a speed that is their work over its time.
    let runs = summary["forward_runs"].as_f64().unwrap();
    let wall = summary["wall_seconds"].as_f64().unwrap();
    let cells = summary["cell_updates"].as_f64().unwrap();
    assert!(runs > 4.0 && wall > 0.0 && cells > 0.0, "{summary}");
    let speed = summary["mcells_per_second"].as_f64().unwrap();
    assert!(
        (speed - runs * cells / wall / 1e6).abs() <= 1e-9 * speed,
        "{summary}"
    );
    // The server lists that speed among its machine's.
    let speeds = r.info().unwrap()["speeds"].clone();
    let listed = &speeds[0];
    assert_eq!(
        (&listed["kind"], &listed["device"]),
        (&"inversion".into(), &"cpu".into()),
        "{speeds}"
    );
    assert_eq!(listed["mcells_per_second"], summary["mcells_per_second"]);

    // Its pictures, and its true model back; nothing else of the run's.
    let picture = agent
        .get(&format!(
            "{u}/api/runs/{}/model?parameter=vs&show=update&plane=xz&index=9&gain=1",
            s.id
        ))
        .call()
        .unwrap();
    assert_eq!(picture.status().as_u16(), 200);
    assert!(picture.headers().contains_key("x-low"));
    let mut t = agent
        .get(&format!("{u}/api/runs/{}/files/truth.toml", s.id))
        .call()
        .unwrap();
    assert_eq!(t.body_mut().read_to_string().unwrap(), truth);
    for other in ["status.json", "config.toml", "out/vs.npy"] {
        let code = agent
            .get(&format!("{u}/api/runs/{}/files/{other}", s.id))
            .call()
            .unwrap()
            .status()
            .as_u16();
        assert_eq!(code, 404, "{other}");
    }
    let list = Command::new(BIN)
        .args(["remote", u, "list"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&list.stdout).contains("sphere.toml (inversion)"));
    fs::remove_dir_all(dir).unwrap();
}

/// `GET /api/info` once the drivers have been asked for their GPUs, which happens in the
/// background as the server starts: until then, `gpu_search` says it isn't over.
fn info_searched(r: &Remote) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let info = r.info().unwrap();
        if info["gpu_search"]["finished"] == true || Instant::now() > deadline {
            return info;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The names of an object's fields, in order.
fn keys(value: &serde_json::Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

/// The machine, as `GET /api/info` describes it: its CPU, memory and kernels, and its GPUs or
/// what each driver found instead, in fields of their own and nothing else, so that nothing
/// names the machine or anyone on it.
#[test]
fn info_describes_the_machine_and_names_nobody() {
    let dir = scratch("info");
    let data = dir.join("data");
    let server = Server::start(&data, None);
    let info = info_searched(&server.client());
    assert_eq!(info["gpu_search"]["finished"], true, "{info}");
    let m = &info["machine"];
    assert_eq!(
        keys(m),
        ["arch", "cores", "cpu", "kernels", "memory", "os", "threads"]
    );
    let threads = m["threads"].as_u64().unwrap();
    assert!(threads >= 1, "{m}");
    if let Some(cores) = m["cores"].as_u64() {
        assert!((1..=threads).contains(&cores), "{m}");
    }
    assert!(
        ["avx2", "plain", "fma"].contains(&m["kernels"].as_str().unwrap()),
        "{m}"
    );
    assert_eq!(m["os"], std::env::consts::OS);
    if cfg!(target_os = "linux") {
        assert!(!m["cpu"].as_str().unwrap().is_empty(), "{m}");
        let memory = m["memory"].as_u64().unwrap();
        assert!(memory > 1 << 20, "{m}");
    }
    // The GPUs, or none and why: here there is no driver.
    let search = &info["gpu_search"];
    let gpus = info["gpus"].as_array().unwrap();
    for driver in ["cuda", "opencl"] {
        let found = search[driver].as_str().unwrap();
        assert!(
            ["gpus", "no_driver", "no_gpu", "failed"].contains(&found),
            "{search}"
        );
        let listed = gpus.iter().any(|g| g["kind"] == driver);
        assert_eq!(listed, found == "gpus", "{info}");
    }
    for g in gpus {
        assert_eq!(
            keys(g),
            ["checked", "doubles", "free", "kind", "memory", "name"]
        );
        let memory = g["memory"].as_u64().unwrap();
        assert!(memory > 0 && !g["name"].as_str().unwrap().is_empty(), "{g}");
        if let Some(free) = g["free"].as_u64() {
            assert!(free <= memory && g["checked"].as_u64().is_some(), "{g}");
        }
    }
    // Nothing names the machine, its user or a path on it.
    let text = info.to_string();
    let host = Command::new("hostname")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let user = std::env::var("USER").unwrap_or_default();
    // A name of a letter or two may be part of any word.
    for name in [host, user].iter().filter(|n| n.len() >= 3) {
        assert!(!text.contains(name.as_str()), "{name} in {text}");
    }
    let home = std::env::var("HOME").unwrap_or_default();
    for path in [data.to_string_lossy().into_owned(), home] {
        assert!(path.len() < 2 || !text.contains(&path), "{path} in {text}");
    }
    fs::remove_dir_all(dir).unwrap();
}

/// A library standing in for a GPU's driver, built with the system's C compiler (`cc`, or
/// what `CC` names) into `path`, that does `body` as it is loaded: whatever asks it for its
/// GPUs meets that first.
fn driver_that(path: &Path, body: &str) {
    let source = path.with_extension("c");
    fs::write(
        &source,
        format!(
            "#include <stdlib.h>\n#include <unistd.h>\n\
             __attribute__((constructor)) static void load(void) {{ {body} }}\n"
        ),
    )
    .unwrap();
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let built = Command::new(&compiler)
        .args(["-shared", "-fPIC", "-o"])
        .arg(path)
        .arg(&source)
        .status()
        .unwrap_or_else(|e| panic!("running the C compiler, {compiler}: {e}"));
    assert!(built.success(), "{compiler} built no {}", path.display());
}

/// A GPU's driver that faults or aborts as it is asked for its GPUs takes down the process
/// that asks, which is not the server: it asks each driver in one of its own (`vibe-rations
/// gpus`). Asked in the server's, either ended it at every start (SIGSEGV, exit 139; abort,
/// 134), before it answered anything, where `run` on the CPU went on working.
#[test]
fn a_gpu_driver_that_crashes_leaves_the_server_running() {
    let dir = scratch("crashing-drivers");
    let data = dir.join("data");
    // CUDA's found by the system's loader, OpenCL's where the variable says.
    let cuda = dir.join("cuda");
    fs::create_dir_all(&cuda).unwrap();
    driver_that(&cuda.join("libcuda.so.1"), "*(volatile int *)0 = 0;");
    let opencl = dir.join("libOpenCL.so.1");
    driver_that(&opencl, "abort();");
    let server = Server::start_in(
        &data,
        None,
        &[],
        &[("LD_LIBRARY_PATH", &cuda), ("VIBE_RATIONS_OPENCL", &opencl)],
    );
    let info = info_searched(&server.client());
    assert_eq!(
        info["gpu_search"],
        serde_json::json!({ "finished": true, "cuda": "failed", "opencl": "failed" }),
        "{info}"
    );
    assert_eq!(info["gpus"], serde_json::json!([]));
    // And it runs runs as before.
    let config = dir.join("tiny.toml");
    fs::write(&config, CONFIG).unwrap();
    let r = server.client();
    let s = r.submit(&config).unwrap();
    assert_eq!(r.follow(&s.id, false).unwrap().phase, Phase::Done);
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A driver that never answers keeps no other from being asked: each is asked apart. A CUDA
/// that hung as it was loaded (a wedged card, say) kept OpenCL from being asked for the
/// server's life, and a GPU OpenCL offers unlisted.
#[test]
fn a_gpu_driver_that_hangs_keeps_no_other_from_being_asked() {
    let dir = scratch("hanging-driver");
    let data = dir.join("data");
    let cuda = dir.join("cuda");
    fs::create_dir_all(&cuda).unwrap();
    driver_that(&cuda.join("libcuda.so.1"), "for (;;) pause();");
    // No library at all where the variable points: no OpenCL driver, as OpenCL answers.
    let opencl = dir.join("none.so");
    let server = Server::start_in(
        &data,
        None,
        &[],
        &[("LD_LIBRARY_PATH", &cuda), ("VIBE_RATIONS_OPENCL", &opencl)],
    );
    // Asked with a time limit: a driver hung as it is loaded holds the loader's lock, and
    // a server that loaded it itself answered nothing more.
    let host = ["Host: localhost".to_string()];
    let deadline = Instant::now() + Duration::from_secs(30);
    let info = loop {
        let (code, body) = ask(&server.url, "GET /api/info HTTP/1.1", &host, "");
        assert_eq!(code, 200, "{body}");
        let info: serde_json::Value = serde_json::from_str(&body).unwrap();
        if !info["gpu_search"]["opencl"].is_null() || Instant::now() > deadline {
            break info;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(
        info["gpu_search"],
        serde_json::json!({ "finished": false, "cuda": null, "opencl": "no_driver" }),
        "{info}"
    );
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// A run whose chunks stepped beside an inversion's units, and the inversion, shared the
/// CPU: their speeds aren't the machine's, so neither is listed, and their files say why
/// (`"shared": true`). A run alone after them is listed. Before, both were, each at about half
/// the machine's speed, and would have timed runs planned for the server twice too long.
#[test]
fn runs_that_shared_the_cpu_keep_no_speed() {
    let dir = scratch("shared-cpu");
    let server = Server::start(&dir.join("data"), None);
    let r = server.client();
    let config = dir.join("tiny.toml");
    fs::write(&config, CONFIG).unwrap();
    let speeds = || r.info().unwrap()["speeds"].clone();
    let read = |id: &str, file: &str| -> serde_json::Value {
        let out = dir.join(format!("out-{id}"));
        r.download(id, &out).unwrap();
        serde_json::from_slice(&fs::read(out.join(file)).unwrap()).unwrap()
    };
    // An inversion long enough to run through the run beside it.
    let (start, truth) = inversion_pair();
    let start = start.replace("iterations = 2", "iterations = 6");
    let inversion = r.submit_inversion("sphere.toml", &start, &truth).unwrap();
    let beside = r.submit(&config).unwrap();
    assert_eq!(r.follow(&beside.id, false).unwrap().phase, Phase::Done);
    assert_eq!(
        r.status(&inversion.id).unwrap().phase,
        Phase::Running,
        "over too soon"
    );
    let recorded = read(&beside.id, "run.json");
    assert_eq!(recorded["shared"], true, "{recorded}");
    assert!(recorded["mcells_per_second"].as_f64().unwrap() > 0.0);
    assert_eq!(speeds(), serde_json::json!([]));
    let end = r.follow(&inversion.id, false).unwrap();
    assert_eq!(end.phase, Phase::Done, "{:?}", end.error);
    assert_eq!(read(&inversion.id, "inversion.json")["shared"], true);
    assert_eq!(speeds(), serde_json::json!([]));
    // Alone: the machine's speed, and its file says nothing of sharing.
    let alone = r.submit(&config).unwrap();
    assert_eq!(r.follow(&alone.id, false).unwrap().phase, Phase::Done);
    assert_eq!(read(&alone.id, "run.json").get("shared"), None);
    let listed = speeds();
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
    drop(server);
    fs::remove_dir_all(dir).unwrap();
}

/// How fast the runs a server finished went: listed by `GET /api/info` as they finish, each
/// as its `run.json` recorded it, kept across a restart and the run's deletion, and found
/// again in finished runs' outputs when the list is lost; `remote … info` says them in words.
#[test]
fn speeds_of_finished_runs_outlast_the_runs_and_the_server() {
    let dir = scratch("speeds");
    let data = dir.join("data");
    let config = dir.join("tiny.toml");
    fs::write(&config, CONFIG).unwrap();
    let speeds = |server: &Server| server.client().info().unwrap()["speeds"].clone();
    let recorded = |out: &Path| -> serde_json::Value {
        let info: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("run.json")).unwrap()).unwrap();
        let mut ran = serde_json::json!({ "kind": "run", "device": "cpu" });
        for key in [
            "mcells_per_second",
            "wall_seconds",
            "forward_runs",
            "cell_updates",
            "order",
            "points",
            "threads",
            "kernels",
            "finished",
        ] {
            ran[key] = info[key].clone();
        }
        ran
    };
    let (listed, kept);
    {
        let server = Server::start(&data, None);
        assert_eq!(speeds(&server), serde_json::json!([]));
        let r = server.client();
        let mut runs = Vec::new();
        for i in 0..2 {
            let s = r.submit(&config).unwrap();
            assert_eq!(r.follow(&s.id, false).unwrap().phase, Phase::Done);
            let out = dir.join(format!("out-{i}"));
            r.download(&s.id, &out).unwrap();
            runs.push((s.id, recorded(&out)));
        }
        listed = speeds(&server);
        let list = listed.as_array().unwrap();
        assert_eq!(list.len(), 2, "{listed}");
        for (_, ran) in &runs {
            assert!(list.contains(ran), "{ran} not in {listed}");
        }
        assert!(list[0]["finished"].as_u64() >= list[1]["finished"].as_u64());
        // In words.
        let words = Command::new(BIN)
            .args(["remote", &server.url, "info"])
            .output()
            .unwrap();
        assert!(words.status.success());
        let words = String::from_utf8(words.stdout).unwrap();
        let speed = list[0]["mcells_per_second"].as_f64().unwrap();
        assert!(
            words.contains(&format!(
                "Recent speeds, newest first:\n  run on the CPU: {speed:.1} Mcell/s at order 8, \
                 24×24×20 nodes"
            )),
            "{words}"
        );
        assert!(
            words.contains("\nRuns use ") && words.contains("\nGPUs: "),
            "{words}"
        );
        // A run deleted keeps its speed listed.
        let (gone, _) = &runs[0];
        r.delete(gone).unwrap();
        assert_eq!(speeds(&server), listed);
        kept = runs[1].1.clone();
    }
    let server = Server::start(&data, None);
    assert_eq!(speeds(&server), listed);
    drop(server);
    // The list lost, the finished run's outputs give its speed again; the deleted run's is gone.
    fs::remove_file(data.join("speeds.json")).unwrap();
    let server = Server::start(&data, None);
    assert_eq!(speeds(&server), serde_json::json!([kept]));
    fs::remove_dir_all(dir).unwrap();
}
