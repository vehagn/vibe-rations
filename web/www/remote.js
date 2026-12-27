// @ts-check
// The solver on the server that served this page (`vibe-rations serve`), behind the same
// messages as worker.js, so the page drives either the same way. Runs live on the server: they
// carry on when the page is closed, and the page can attach to them again. So do inversions,
// which are runs of their own (kind=inversion) that the server steps a unit at a time. A
// configuration is planned on the page (config.js's `planned`) and shown as a set-up would
// show it before its first step, with nothing on the server; the first Run makes its run
// there (`create`). The messages: protocol.js.

import { files } from "./files.js";
import { cuts, gathered, showsVolume } from "./scheduler.js";

const POLL_MS = 200;
// With live pictures off: progress only, and seldom. The server sees nobody asking for
// pictures and runs the run headless, in longer chunks.
const HEADLESS_POLL_MS = 2000;
// Following a run through a lost connection: tries again after 0.5, 1, 2, 4, 8, then every
// 10 s, for as long as it takes; an answer the server gives ends it.
const RETRY_MS = 500;
const MAX_RETRY_MS = 10_000;
// How long a request that follows a run (a status, a picture, a Run or Pause) waits for the
// server to begin its answer before it is given up and tried again, as through a lost
// connection. The server answers a status at once and a picture after the chunk it is
// stepping (about 0.1 s watched, 2 s headless), so this is only ever reached by a request
// nobody answers: a tunnel that died between two polls, whose connection the browser
// still thinks open (TCP gives up on it after minutes), or one the browser never sends.
// Without it, one such request held the page at "Reconnecting…" for good, since a run's
// frames go one after the other (`frames`).
export const PATIENCE_MS = 20_000;
// Run's model files said one by one once sending them has taken this long.
const SENDING_SAID_MS = 1000;
// The most nodes a plane planned on the page has a model under (planned.rs's MOST_NODES):
// 4096 × 4096.
const MOST_NODES = 2 ** 24;

/// A request; an answer other than 2xx throws an Error with the server's message and `status`.
/// With `patience`, a request not answered within that many milliseconds throws a
/// TimeoutError (a DOMException), which `transient` takes for a lost connection. The time is
/// to the answer's headers: its body may take longer to come through a slow line (a gather's
/// traces, a large section), and does. With `signal`, the request is given up when it aborts
/// (an AbortError, not transient).
/**
 * @param {string} method
 * @param {string} path
 * @param {BodyInit | null} [body]
 * @param {{ patience?: number, signal?: AbortSignal }} [options]
 */
async function call(method, path, body, { patience, signal } = {}) {
  let response;
  if (patience) {
    const giveUp = new AbortController();
    const timer = setTimeout(
      () => giveUp.abort(new DOMException(`no answer from the server within ${patience / 1000} s`, "TimeoutError")),
      patience,
    );
    try {
      response = await fetch(path, { method, body, signal: signal ? AbortSignal.any([giveUp.signal, signal]) : giveUp.signal });
    } finally {
      clearTimeout(timer);
    }
  } else {
    response = await fetch(path, { method, body, signal });
  }
  if (!response.ok) {
    const text = await response.text();
    let message = text;
    try {
      message = JSON.parse(text).error ?? text;
    } catch {}
    throw Object.assign(new Error(message || `${response.status} ${response.statusText}`), { status: response.status });
  }
  return response;
}

/// Whether a request failed for want of a connection (fetch's TypeError), went unanswered
/// for longer than its patience (`call`), or got a gateway's (a tunnel's) answer for one,
/// rather than the server's answer: worth trying again.
export const transient = (e) => e instanceof TypeError || e?.name === "TimeoutError" || [502, 503, 504].includes(e?.status);

/// How long to wait before the `n`th try again (from 1).
export const backoff = (n) => Math.min(MAX_RETRY_MS, RETRY_MS * 2 ** (n - 1));

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const json = async (method, path, body) => (await call(method, path, body)).json();

/// A key for the run a Run makes (`POST /api/runs?key=`), the same for each try of the request
/// that makes it: the server answers a key it has made a run for with that run. Random, as
/// nothing names the run before it is made; from `getRandomValues`, which a page served over
/// plain HTTP from another machine has (`randomUUID` is for secure contexts alone).
const runKey = () => Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join("");
const run = (id, rest = "") => `/api/runs/${encodeURIComponent(id)}${rest}`;
/// Asks the server to forget run `id`, which it does only if nobody ever started it: a run
/// started since, by anyone, it keeps (409). Without waiting, and with fetch's keepalive, so
/// that the request goes even as the page does; nothing follows from the answer, which is
/// read all the same, so the browser doesn't drop the request on its way.
const forgetRun = (id) =>
  fetch(run(id, "/forget"), { method: "POST", keepalive: true })
    .then((response) => response.text())
    .catch(() => {});

/** @typedef {import("./protocol.js").Solver} Solver */
/** @typedef {import("./protocol.js").FromSolver} FromSolver */
/** @typedef {import("./protocol.js").View} View */

/** @implements {Solver} */
export class RemoteSolver {
  /// `planned(toml, {abandoned})`: the run of `toml` planned on the page, with the model files
  /// it names (config.js's `planned`, which app.js gives them to): {info, underlay(plane,
  /// index), tracesNpy(), free()}; it throws as a set-up would refuse the configuration, and
  /// with `fallback` set where only the server can show it (`load`), and gives up once
  /// `abandoned()` says another configuration has taken its place.
  constructor({ planned = null } = {}) {
    this.onmessage = null;
    this.onerror = null;
    this.planned = planned;
    // The run the page follows on the server: none before the first Run of a configuration.
    this.id = null;
    // The configuration planned and shown, not yet a run on the server ({toml, name, info,
    // planned}): the first Run makes its run (`create`).
    this.config = null;
    // Run making that run ({generation, id, startSent, forgotten, request, stop}): `id` once
    // the server has made it, `startSent` from the moment its start is sent. Until then it is
    // the page's to call off (a load, Pause, the page going), and the server is asked to forget
    // what it made; after, the run is the visitor's, started, and outlives the page (D7). `stop`
    // (an AbortController) gives up what Run waits for when it is called off or replaced.
    this.making = null;
    // Renewed by everything that puts another run or configuration in place of the one shown
    // (`renew`: load, attach, a delete of it, the solver ended; not an inversion, which runs
    // beside it): Run making a run, and a request pressed before, find their generation gone
    // and do nothing more of it.
    this.generation = 0;
    // What the server said of itself (GET /api/info): its kernels go in a planned run's info.
    this.server = null;
    // Whether this page set the run up and nobody has started it since: the server is asked to
    // forget such a run when the page replaces it or goes (`forget`, `leave`). Only a run set
    // up to show a configuration the page couldn't plan (`load`'s fallback) is one.
    this.unstarted = false;
    // The latest Run asked for and not yet answered ({run, …}): the server may start that run
    // any moment, so it is not the page's to forget meanwhile (`forgettable`).
    this.starting = null;
    // Whether the run attached has its results only: the server no longer holds its wavefield.
    this.resultsOnly = false;
    this.polling = false;
    this.stopped = false;
    // What the section and gather show (protocol.js's View): the page colours them.
    /** @type {View} */
    this.view = { field: "vz", plane: "xz", index: 0, at: [0, 0, 0], show: "slices", gather: null };
    // The run, and the planes and positions whose model the page last had ("xz 3"); and the
    // traces kept of a run followed.
    this.underlaysSent = { run: null, keys: new Set() };
    this.kept = null;
    this.live = true;
    // The inversion this page follows, whether the server holds it (`live`: else it has its
    // results only, and no pictures), and how the page looks at it.
    this.inversion = null;
    this.inversionLive = true;
    // Its status as last reported: whether it has a gradient to show.
    this.inversionStatus = null;
    this.following = false;
    this.inversionView = { parameter: "vs", show: "update", plane: "xz", index: 0, gain: 1, map: "classic" };
    // Run and pause requests, one after the other, so that the server sees them in the
    // page's order: quick presses would otherwise cross on the way and be refused.
    this.controls = Promise.resolve();
    // Frames, one after the other: each knows then which models the one before sent. A
    // status a run or pause request answers and the poll's next one could otherwise both
    // find the model missing and ask for it twice.
    this.frames = Promise.resolve();
    // Run, pause and load requests begun or ended so far, and those on their way: a status
    // asked for while one was on its way, or answered after one began, may say what the run
    // was before it, and is not reported (`fresh`).
    this.changes = 0;
    this.pending = 0;
    // A poll asked for while one was ending: it polls once more.
    this.pollAgain = false;
    // How long a request that follows a run waits for an answer (`patient`): PATIENCE_MS,
    // shorter in the tests.
    this.patience = PATIENCE_MS;
    // Answered once the server has said what it is (or failed to).
    this.known = this.ready();
  }

  /// A request with no body that follows a run or inversion (a status, a picture, a Run or
  /// Pause): given up as unanswered after `patience` (`call`), as through a lost connection.
  patient(method, path) {
    return call(method, path, undefined, { patience: this.patience });
  }

  async patientJson(method, path) {
    return (await this.patient(method, path)).json();
  }

  /** @param {FromSolver} data */
  send(data) {
    if (!this.stopped) this.onmessage?.({ data });
  }

  fail(during, e) {
    this.send({ type: "error", during, message: String(e?.message ?? e) });
  }

  postMessage(message) {
    const handler = {
      load: this.load,
      attach: this.attach,
      run: this.resume,
      pause: this.pause,
      view: this.setView,
      live: this.setLive,
      npy: this.npy,
      estimate: this.estimate,
      invert: this.invert,
      stopInversion: this.stopInversion,
      resumeInversion: this.resumeInversion,
      inversionView: this.setInversionView,
      modelNpy: this.modelNpy,
      delete: this.delete,
    }[message.type];
    if (message.type === "run" || message.type === "pause") {
      // For the run there is when the page asks, and for what it shows then (`load`, the
      // generation): a load or an attach meanwhile replaces either, and a request pressed before
      // the first Run made its run does nothing to what is shown after.
      const request = { ...message, run: this.id, load: this.generation };
      if (message.type === "run") {
        // The first Run of the configuration shown makes its run.
        if (!this.id && this.config) request.create = this.config;
        // From the press on, even while it waits its turn: the visitor started the run.
        this.starting = request;
      } else {
        // Pause before Run's start is sent calls Run off, at once; after, the run is paused
        // once it has started.
        this.callOff();
      }
      this.controls = this.controls.then(() => handler.call(this, request));
    } else {
      handler?.call(this, message);
    }
  }

  terminate() {
    this.stopped = true;
    this.renew();
    this.forget();
    this.release();
  }

  /// A new generation: another run or configuration takes the place of the one shown. Run
  /// making a run stops waiting for what it waits for (`making.stop`), so that the requests
  /// after it, which wait their turn behind it (`controls`), are answered at once.
  renew() {
    this.generation += 1;
    this.making?.stop.abort(new DOMException("another run or configuration took its place", "AbortError"));
  }

  /// Calls off the first Run of the configuration shown, if its start isn't sent yet (Pause, the
  /// page going): what it made is forgotten at once, the request on its way given up (a model
  /// file still going up, which the server would refuse once the run is forgotten), the rest of
  /// its files and its start aren't sent, and nothing more is said of it but the answer to its
  /// request, at once. Whether it did.
  callOff() {
    const run = this.starting;
    if (!run?.create || run.startSent) return false;
    run.cancelled = true;
    const m = this.making;
    if (m?.request === run) {
      m.stop.abort(new DOMException("Run was called off", "AbortError"));
      if (m.id && !m.forgotten) {
        m.forgotten = true;
        forgetRun(m.id);
      }
    }
    return true;
  }

  /// Lets the configuration planned go, its WebAssembly with it: once, when a run, another
  /// configuration or nothing takes its place.
  release() {
    const c = this.config;
    this.config = null;
    c?.planned.free();
  }

  /// Sends a run or pause request, counted in `changes` and `pending` while it is on its way.
  async changing(request) {
    this.changes += 1;
    this.pending += 1;
    try {
      return await request();
    } finally {
      this.pending -= 1;
      this.changes += 1;
    }
  }

  /// A mark to take before asking for a status, for `fresh`: none while a run or pause
  /// request is on its way, since the server may answer either side of it.
  mark() {
    return this.pending ? null : this.changes;
  }

  /// Whether a status of run `id`, asked for at `mark`, is still the latest word on it: this
  /// solver still follows that run, and no run, pause or load request began or ended since.
  fresh(id, mark) {
    return !this.stopped && this.id === id && mark !== null && mark === this.changes;
  }

  /// Tries `request` again, saying "reconnecting" and backing off, while the connection is
  /// lost and `going()`; the server's own answers, and other errors, throw.
  async retrying(request, going) {
    for (let failures = 1; ; failures++) {
      try {
        return await request();
      } catch (e) {
        if (!transient(e) || !going()) throw e;
        this.send({ type: "reconnecting", message: String(e?.message ?? e), attempt: failures });
        await sleep(backoff(failures));
        if (!going()) throw e;
      }
    }
  }

  async ready() {
    try {
      const info = await json("GET", "/api/info");
      this.server = info;
      this.send({ type: "ready", threads: info.threads, isolated: true, server: info });
    } catch (e) {
      this.fail("init", e);
    }
  }

  /// Whether the server may be asked to forget a run of this page's: one Run made and hasn't
  /// sent its start yet, or one set up to show a configuration (`load`'s fallback) that nobody
  /// has started and no Run of is on its way. A forget sent after a start or Run can reach the
  /// server first (another connection, a request retried or waiting its turn) and delete the
  /// run the visitor started; if that never arrives, the server forgets the run in its time.
  forgettable() {
    const m = this.making;
    if (m?.id && !m.startSent && !m.forgotten) return true;
    return Boolean(this.id && this.unstarted && this.starting?.run !== this.id);
  }

  /// Has the server forget what this page made and never ran, so trying configurations leaves
  /// nothing; the server keeps a run if anyone has started it meanwhile. A run set up to show a
  /// configuration is asked for once the pictures of it already on their way are in, which
  /// would find it gone (404s), or, as the page goes (`now`), at once; one Run made isn't drawn
  /// before it starts, and is asked for at once.
  forget(now = false) {
    const m = this.making;
    if (m?.id && !m.startSent && !m.forgotten) {
      m.forgotten = true;
      forgetRun(m.id);
    }
    if (this.id && this.unstarted && this.starting?.run !== this.id) {
      const id = this.id;
      if (now) forgetRun(id);
      else this.frames.then(() => forgetRun(id));
    }
    this.id = null;
    this.unstarted = this.resultsOnly = false;
  }

  /// The page is going (pagehide): Run, if its start isn't sent yet, is called off, and the
  /// server is asked to forget what this page made and never started, and nothing else. A
  /// started run, running or paused, outlives the page: a long run on another machine is what
  /// the server is for, and the solver goes on following it, for a page the browser brings
  /// back (its back-forward cache). Whether it let anything go: a page brought back then sets
  /// its configuration up again (app.js), and the configuration planned goes with Run.
  leave() {
    // Inside the event: a request sent later may not be sent at all.
    const calledOff = this.callOff();
    if (calledOff) this.release();
    else if (!this.forgettable()) return false;
    this.forget(true);
    return true;
  }

  /// Plans `toml` on the page and shows it: its info (`loaded`, with no run) and, when the page
  /// asks for its view, a planned frame (`redraw`), asking the server nothing. Run makes the
  /// run (`create`). A configuration the page can't plan though it may run (`fallback`: model
  /// files too large for its WebAssembly, or layers that are unphysical under spheres that may
  /// hide them) is set up on the server, paused, to show it, as it was before the page planned
  /// (`setUpToShow`), and the info list says why.
  async load({ toml, name }) {
    this.forget();
    this.renew();
    this.release();
    this.changes += 1;
    // The page keeps the model under each plane for a run, from its set-up on.
    this.underlaysSent = { run: null, keys: new Set() };
    // A newer load, or anything else put in its place, replaces this one: nothing is reported
    // for it, and what it planned or set up goes.
    const generation = this.generation;
    const replaced = () => this.stopped || generation !== this.generation;
    let planned;
    try {
      planned = await this.planned(toml, { abandoned: replaced });
    } catch (e) {
      if (replaced()) return;
      if (e?.fallback) return this.setUpToShow({ toml, name }, generation, FALLBACK[e.fallback] ?? FALLBACK.large);
      this.send({ type: "state", running: false });
      return this.fail("load", e);
    }
    await this.known;
    if (replaced()) return planned.free();
    // What only the server's set-up says, its kernels, is what the server says of itself.
    const info = { ...planned.info, kernels: this.server?.machine?.kernels ?? null };
    this.config = { toml, name, info, planned };
    this.send({ type: "loaded", info, id: null, ...withNote(tooLargeForModel(info)) });
    this.send({ type: "state", running: false });
  }

  /// Sets `toml` up on the server, paused, to show it (a configuration the page couldn't plan,
  /// said in the info list as `note`), as `load` did before it planned: a run, its model files,
  /// its set-up. Left to the server to forget if the page sets another up, goes, or Run finds it
  /// forgotten (`resuming`).
  async setUpToShow({ toml, name }, generation, note) {
    const replaced = () => this.stopped || generation !== this.generation;
    try {
      const created = await json("POST", `/api/runs?name=${encodeURIComponent(name ?? "page.toml")}`, toml);
      if (replaced()) return forgetRun(created.id);
      this.id = created.id;
      this.unstarted = true;
      // The model files it names, as the browser's solver takes them (files.js: the
      // visitor's, or fetched from beside the examples).
      for (const name of created.needs) {
        const bytes = await files.get(name);
        await call("PUT", run(created.id, `/files/${filePath(name)}`), bytes);
      }
      const s = await json("POST", run(created.id, "/start?paused=true"));
      if (replaced()) return;
      this.send({ type: "loaded", info: s.info, id: s.id, note });
      this.send({ type: "state", running: false });
    } catch (e) {
      if (replaced()) return;
      this.send({ type: "state", running: false });
      this.fail("load", e);
    }
  }

  /// Picks up a run already on the server.
  async attach({ id }) {
    try {
      const s = await json("GET", run(id));
      if (!s.info) throw new Error("that run hasn't been set up yet");
      if (s.kind === "inversion") return await this.attachInversion(s);
      this.forget();
      this.renew();
      this.release();
      this.changes += 1;
      this.underlaysSent = { run: null, keys: new Set() };
      this.id = id;
      // A run whose wavefield the server no longer holds (finished, then let go for memory or
      // by a restart) has its results only: its progress, its files, nothing to draw.
      this.resultsOnly = !s.live;
      const toml = await (await call("GET", run(id, "/config"))).text();
      if (this.id !== id) return;
      this.send({ type: "loaded", info: s.info, id, toml, name: s.name, live: s.live });
      await this.report(s, { run: id });
      if (s.phase === "running") this.poll();
    } catch (e) {
      this.fail("load", e);
    }
  }

  /// Deletes run `id` on the server, results and all (the visitor asked, and confirmed),
  /// answering `deleted`. The run this page follows, or its inversion, is let go first, so that
  /// nothing asks after it; one the server no longer has (404) is as good as deleted.
  async delete({ id }) {
    // The run shown, or the one Run is making: what it was is gone.
    if (this.id === id || this.making?.id === id) this.renew();
    if (this.id === id) {
      this.id = null;
      this.unstarted = this.resultsOnly = false;
    }
    if (this.inversion === id) this.inversion = null;
    try {
      // Once the pictures of it already on their way are in, which would find it gone.
      await this.frames;
      await json("DELETE", run(id));
    } catch (e) {
      if (e.status !== 404) return this.fail("delete", e);
    }
    this.send({ type: "deleted", id });
  }

  // `id` comes back on the state that answers, as from worker.js; `run` is the run there was
  // when the page asked. Through a lost connection the request waits and tries again: the
  // page shows "Reconnecting…" meanwhile, and the answer once the server has it.
  async resume(request) {
    try {
      await this.resuming(request);
    } finally {
      // Answered, or never sent: the server's word decides from now on.
      if (this.starting === request) this.starting = null;
    }
  }

  async resuming(request) {
    const { id } = request;
    let of = request.run;
    // Pressed before the configuration shown had a run: its first Run makes it; one pressed
    // again once Run has (Run, then Pause after its start was sent, then Run) runs that.
    if (!of && request.load === this.generation) {
      if (!this.id && request.create && request.create === this.config) return this.create(request);
      of = this.id;
    }
    const replaced = () => this.stopped || this.id !== of;
    if (!of || replaced()) return this.send({ type: "state", running: false, id });
    try {
      await this.changing(() => this.retrying(() => this.patientJson("POST", run(of, "/resume")), () => !replaced()));
      if (replaced()) return this.send({ type: "state", running: false, id });
      this.unstarted = false;
      this.send({ type: "state", running: true, id });
      this.poll();
    } catch (e) {
      // A run replaced meanwhile isn't running.
      if (replaced()) return this.send({ type: "state", running: false, id });
      // The run this page set up and never started is gone (404): the server forgot it, as
      // nobody had asked about it for an hour (decision D7).
      if (e.status === 404 && this.unstarted) return this.remake(id, of, { forget: false });
      // A run already running answers as one resumed (the server takes a resume twice
      // alike: another client's, or ours sent again through a dropped connection), so a
      // 409 says it has ended: done, failed or interrupted. Say how it is.
      if (e.status === 409) return this.answer(id, of, { resume: true });
      this.send({ type: "state", running: false, id });
      this.fail("run", e);
    }
  }

  /// The first Run of the configuration shown (`request.create`): the server makes its run, takes
  /// its model files and starts it, not paused (`started`, with the server's info), and the page
  /// follows it from then on. Each request through a lost connection waits and tries again.
  /// Run replaced (a load, an attach…: the generation), called off (Pause, the page going) or
  /// gone stops waiting at once (`making.stop`) and sends nothing more of it but the answer to
  /// its request: before its start is sent, what it made is forgotten (a run whose making is
  /// still on its way, once it is made) and a model file on its way is given up; after, it is
  /// the visitor's started run, and the server keeps it (D7). A run the server refuses to make
  /// or start (507: not the memory now; 400: the set-up's words; 409: a file it still needs) is
  /// forgotten and said in words; the picture planned stays, and Run can be pressed again.
  async create(request) {
    const { id } = request;
    const c = request.create;
    const generation = this.generation;
    const stop = new AbortController();
    const making = (this.making = { generation, id: null, startSent: false, forgotten: false, request, stop });
    const replaced = () => this.stopped || generation !== this.generation;
    const off = () => replaced() || request.cancelled || making.forgotten;
    // What Run waits for, unless it is stopped first: then it is waited for no more. Requests
    // that follow it in `controls` (a Pause, the next configuration's Run) would otherwise wait
    // for a request nobody answers (a tunnel that died) or the rest of a file on a slow line.
    const stopped = new Promise((_, reject) => stop.signal.addEventListener("abort", () => reject(stop.signal.reason), { once: true }));
    stopped.catch(() => {});
    const unlessStopped = (promise) => Promise.race([promise, stopped]);
    // What it made, unless its start was sent (or answered, `answered`): the server forgets it.
    const giveUp = (answered = false) => {
      if (making.id && (!making.startSent || answered) && !making.forgotten) forgetRun(making.id);
      making.forgotten = true;
    };
    try {
      if (off()) return this.send({ type: "state", running: false, id });
      // The request that makes the run carries a key of its own (`runKey`), so that a try
      // again, after an answer lost on its way or none within its patience, is answered the run
      // the first made rather than making a second. Its model files' requests have no patience
      // (`patient`): it counts to the answer's headers, which come once the whole body is up,
      // and a model file may take longer than that to go up a slow line.
      const path = `/api/runs?name=${encodeURIComponent(c.name ?? "page.toml")}&key=${runKey()}`;
      const make = async () => (await call("POST", path, c.toml, { patience: this.patience })).json();
      /** @type {Promise<{ id: string }> | undefined} */
      let asking;
      let made;
      try {
        made = await this.changing(() => unlessStopped((asking = this.retrying(make, () => !off()))));
      } catch (e) {
        // Stopped with the run still being made: the server forgets it once it is.
        if (stop.signal.aborted) asking?.then((m) => forgetRun(m.id), () => {});
        throw e;
      }
      making.id = made.id;
      if (!off()) await this.sendFiles(made, off, stop.signal, unlessStopped);
      if (off()) {
        giveUp();
        return this.send({ type: "state", running: false, id });
      }
      // From here on the run is the visitor's, started: it outlives the page. Replaced, the
      // page stops waiting for the start's answer; the start goes on.
      making.startSent = request.startSent = true;
      const s = await this.changing(() => unlessStopped(this.startMade(made.id, () => !replaced())));
      if (replaced()) return this.send({ type: "state", running: false, id });
      this.id = made.id;
      this.unstarted = this.resultsOnly = false;
      this.underlaysSent = { run: null, keys: new Set() };
      if (this.config === c) this.release();
      this.send({ type: "started", id: made.id, info: s.info });
      this.send({ type: "state", running: true, id });
      this.poll();
    } catch (e) {
      const said = !off();
      // Refused (the server answered), or called off while the connection was down: it never
      // started. A start sent and never answered may have: it is left to the server.
      if (!making.startSent || (e?.status && !transient(e))) giveUp(true);
      this.send({ type: "state", running: false, id });
      if (said) this.fail("start", startWords(e));
    } finally {
      if (this.making === making) this.making = null;
    }
  }

  /// Sends the model files run `made` needs, as the browser's solver takes them (files.js: the
  /// visitor's, or fetched from beside the examples), until `off()`; `signal` gives a file on its
  /// way up, and `unlessStopped` the wait for one, up. Once they have taken a second, the page is
  /// told which is on its way (`sending`), and when they are all there.
  async sendFiles(made, off, signal, unlessStopped) {
    const needs = made.needs;
    let at = 0;
    let said = false;
    const say = () => {
      said = true;
      this.send({ type: "sending", file: needs[at].split("/").at(-1), index: at + 1, count: needs.length });
    };
    const timer = needs.length ? setTimeout(() => !off() && say(), SENDING_SAID_MS) : null;
    try {
      for (at = 0; at < needs.length && !off(); at++) {
        if (said) say();
        const bytes = await unlessStopped(files.get(needs[at]));
        if (off()) return;
        const path = run(made.id, `/files/${filePath(needs[at])}`);
        await this.changing(() => unlessStopped(this.retrying(() => call("PUT", path, bytes, { signal }), () => !off())));
      }
    } finally {
      clearTimeout(timer);
    }
    if (said && !off()) this.send({ type: "sending", file: null });
  }

  /// Starts run `id`, made and given its files, not paused: its status. Through a lost connection
  /// it tries again while `going()`, and a start that reached the server before the connection
  /// went, which the next finds started (409), is answered by the run's status. The start and
  /// that status follow a run, as Run and Pause do, and are given up after `patience` with no
  /// answer (`patient`). The server answers a start once it has set the run up: one that takes
  /// longer reads as a lost connection, and the start sent again is answered by the status.
  async startMade(id, going) {
    let tries = 0;
    try {
      return await this.retrying(() => {
        tries += 1;
        return this.patientJson("POST", run(id, "/start"));
      }, going);
    } catch (e) {
      if (e?.status !== 409 || tries < 2) throw e;
      const s = await this.retrying(() => this.patientJson("GET", run(id)), going);
      if (!s.started) throw e;
      return s;
    }
  }

  /// Lets go of run `of`, never started, which can't be run: the server forgot it, or a restart
  /// interrupted it. Run request `id` is answered with `forgotten`: the page sets its
  /// configuration up again and runs that. The server is asked to forget it too (`forget`), once
  /// the pictures of it on their way are in, if this page set it up: it has nothing to keep.
  remake(id, of, { forget }) {
    if (forget) this.frames.then(() => forgetRun(of));
    this.id = null;
    this.unstarted = this.resultsOnly = false;
    this.send({ type: "state", running: false, id, forgotten: true });
  }

  async pause({ id, run: of, load }) {
    // Pressed before the configuration shown had a run: Run, if its start was sent, has made
    // it by now (this waited for Run's answer), and it is paused; called off before, there is
    // none.
    if (!of && load === this.generation) of = this.id;
    const replaced = () => this.stopped || this.id !== of;
    if (!of || replaced()) return this.send({ type: "state", running: false, id });
    try {
      await this.changing(() => this.retrying(() => this.patientJson("POST", run(of, "/pause")), () => !replaced()));
      this.send({ type: "state", running: false, id });
    } catch (e) {
      if (replaced()) return this.send({ type: "state", running: false, id });
      // Neither running nor paused (409: it has ended; a paused run answers as one paused),
      // or no answer: say how it is.
      await this.answer(id, of);
    }
  }

  /// Answers run or pause request `id` with the state of run `of` on the server; a Run
  /// (`resume`) of a run a restart interrupted before anyone started it, as one the server
  /// forgot (`remake`): the visitor asked to run a configuration, not to hear that a run of it
  /// which never ran has stopped. Attached from the list, another page's (which the list calls
  /// "not started"), it is set up again all the same, as this page's, and left to that page to
  /// forget, or to the server in its time.
  async answer(id, of, { resume = false } = {}) {
    try {
      const s = await this.retrying(() => this.patientJson("GET", run(of)), () => !this.stopped && this.id === of);
      if (resume && this.id === of && interruptedUnstarted(s)) return this.remake(id, of, { forget: this.unstarted });
      await this.report(s, { request: id, run: of });
      if (s.phase === "running") this.poll();
    } catch (e) {
      this.send({ type: "state", running: false, id });
      if (!this.stopped && this.id === of) this.fail("run", e);
    }
  }

  async setView({ view }) {
    this.view = { ...this.view, ...view };
    await this.redraw();
  }

  async setLive({ on }) {
    this.live = on;
    if (on) await this.redraw();
  }

  /// Draws the run as it is now, unless the poll does; before the first Run of the configuration
  /// shown has made its run (and while Run makes it), the run planned, asking the server nothing.
  async redraw() {
    const id = this.id;
    if (!id && this.config) return this.plannedFrame(this.config);
    if (!id || this.polling) return;
    const current = () => !this.stopped && this.id === id;
    try {
      const s = await this.patientJson("GET", run(id));
      // Let go while its status was on its way (the page went, or set another run up): the
      // frame would ask for pictures of a run forgotten, or, of `this.id` by then, of none.
      if (current()) await this.frame(s, current, id);
    } catch (e) {
      // The connection went while a poll has begun following the run (it was resumed): the
      // poll says it is reconnecting, and its next picture draws the view.
      if (transient(e) && this.polling) return;
      // The run this page set up and never started, forgotten by the server: nothing to draw
      // of it, and Run sets it up again.
      if (e.status === 404 && this.unstarted) return;
      if (!this.stopped && this.id === id) this.fail("view", e);
    }
  }

  async npy({ component }) {
    const id = this.id;
    // Before the first Run made a run: the planned run's traces, none recorded, as a run set
    // up has them.
    if (!id && this.config) {
      try {
        return this.send({ type: "npy", component, bytes: this.config.planned.tracesNpy() });
      } catch (e) {
        return this.fail("download", e);
      }
    }
    const written = () => call("GET", run(id, `/outputs/${component}.npy`));
    try {
      // A run's traces as they are, or, once its wavefield is gone (results only, or let go
      // since: 409), as it wrote them when it ended.
      const response = this.resultsOnly
        ? await written()
        : await call("GET", run(id, `/traces/${component}.npy`)).catch((e) => {
            if (e.status === 409) return written();
            throw e;
          });
      this.send({ type: "npy", component, bytes: new Uint8Array(await response.arrayBuffer()) });
    } catch (e) {
      this.fail("download", e);
    }
  }

  async estimate({ toml, id, kind }) {
    try {
      const memory = await json("POST", `/api/estimate${kind ? `?kind=${kind}` : ""}`, toml);
      this.send({ type: "estimate", id, memory: { ...memory, where: "server" } });
    } catch (e) {
      this.send({ type: "estimate", id, error: String(e?.message ?? e) });
    }
  }

  /// Starts an inversion on the server: the start's configuration, then its true model. It runs
  /// beside the run (app.js pauses nothing for it on a run server), so it leaves the run, the
  /// configuration shown and Run making its run be: no new generation.
  async invert({ start, truth, name }) {
    try {
      const created = await json("POST", `/api/runs?name=${encodeURIComponent(name ?? "inversion.toml")}&kind=inversion`, start);
      await call("PUT", run(created.id, "/files/truth.toml"), truth);
      const s = await json("POST", run(created.id, "/start"));
      this.inversion = s.id;
      this.reportInversion(s);
      this.followInversion();
    } catch (e) {
      this.send({ type: "inversion", status: null, running: false });
      this.fail("invert", e);
    }
  }

  /// Picks up an inversion already on the server: its start, its truth, where it is. Beside the
  /// run, as `invert`: its start goes in the editor (app.js), not in place of what is shown.
  async attachInversion(s) {
    const start = await (await call("GET", run(s.id, "/config"))).text();
    const truth = await (await call("GET", run(s.id, "/files/truth.toml"))).text();
    this.inversion = s.id;
    // Before the page hears of it: it asks for a picture as it does (fwi.js's `attached`).
    this.inversionLive = s.live;
    this.inversionStatus = s.inversion;
    this.send({ type: "inversionAttached", id: s.id, start, truth, name: s.name });
    await this.reportInversion(s);
    if (s.phase === "running") this.followInversion();
  }

  async stopInversion() {
    if (!this.inversion) return;
    try {
      await json("POST", run(this.inversion, "/pause"));
    } catch {}
  }

  async resumeInversion() {
    if (!this.inversion) return;
    try {
      await json("POST", run(this.inversion, "/resume"));
      this.followInversion();
    } catch (e) {
      this.fail("invert", e);
    }
  }

  async setInversionView({ view }) {
    this.inversionView = { ...this.inversionView, ...view };
    if (this.inversion && !this.following && this.inversionLive) await this.inversionFrame(this.inversion);
  }

  async modelNpy({ parameter }) {
    try {
      const response = await call("GET", run(this.inversion, `/outputs/${parameter}.npy`));
      this.send({ type: "modelNpy", parameter, bytes: new Uint8Array(await response.arrayBuffer()) });
    } catch (e) {
      this.fail("download", e);
    }
  }

  /// Follows the inversion while it runs: its status and a picture after each poll.
  async followInversion() {
    if (this.following) return;
    this.following = true;
    const id = this.inversion;
    try {
      await this.follow(
        () => !this.stopped && this.inversion === id,
        async () => this.reportInversion(await this.patientJson("GET", run(id))),
        () => 1000,
      );
    } catch (e) {
      this.fail("invert", e);
    } finally {
      this.following = false;
    }
  }

  /// Calls `report` (which says whether to go on) every `wait()` ms while `going()`, through
  /// a lost connection: it says "reconnecting" and tries again, backing off, until the server
  /// answers. Any other error ends it.
  async follow(going, report, wait) {
    let failures = 0;
    while (going()) {
      try {
        const ongoing = await report();
        failures = 0;
        if (!ongoing) return;
        await sleep(wait());
      } catch (e) {
        if (!transient(e)) throw e;
        failures += 1;
        this.send({ type: "reconnecting", message: String(e?.message ?? e), attempt: failures });
        await sleep(backoff(failures));
      }
    }
  }

  /// Sends an inversion's status and picture; whether it is still running. One the server no
  /// longer holds (after a restart) has its results only: a note, and no picture asked for,
  /// which would be a 409.
  async reportInversion(s) {
    const running = s.phase === "running";
    this.send({ type: "inversion", id: s.id, status: s.inversion, running });
    this.inversionLive = s.live;
    this.inversionStatus = s.inversion;
    if (s.live) await this.inversionFrame(s.id);
    else if (this.inversion === s.id) this.send({ type: "inversionFrame", section: null, note: RESULTS_ONLY });
    if (s.phase === "failed" || s.phase === "interrupted") this.fail("invert", s.error ?? s.phase);
    return running;
  }

  /// A picture of inversion `id`, unless another has replaced it meanwhile. The gradient,
  /// before the inversion has one for the parameter (its traces still being made, or a
  /// parameter it doesn't invert), isn't asked for: the server would refuse it (400), an
  /// error in the console every second the inversion is followed; the note says what its
  /// refusal and the browser's solver say.
  async inversionFrame(id) {
    const v = this.inversionView;
    const s = this.inversionStatus;
    if (v.show === "descent" && !(s?.unknowns != null && s.parameters?.includes(v.parameter))) {
      if (this.inversion === id) this.send({ type: "inversionFrame", section: null, note: `there is no gradient for ${v.parameter} (yet)` });
      return;
    }
    const query = new URLSearchParams({ parameter: v.parameter, show: v.show, plane: v.plane, index: String(v.index), gain: String(v.gain), map: v.map });
    try {
      const response = await this.patient("GET", run(id, `/model?${query}`));
      const clip = Number(response.headers.get("X-Clip"));
      const low = Number(response.headers.get("X-Low"));
      const section = await bitmap(response);
      if (this.inversion !== id) return close([section]);
      this.send({ type: "inversionFrame", section, clip, low });
    } catch (e) {
      if (this.inversion === id) this.send({ type: "inversionFrame", section: null, note: String(e?.message ?? e) });
    }
  }

  /// Follows the run while it runs, a picture at a time. Asked while it is ending (a run
  /// resumed as the status it had read said paused), it follows the run once more.
  async poll() {
    if (this.polling) {
      this.pollAgain = true;
      return;
    }
    this.polling = true;
    let id;
    try {
      do {
        this.pollAgain = false;
        id = this.id;
        await this.follow(
          () => !this.stopped && this.id === id,
          async () => {
            const mark = this.mark();
            return this.report(await this.patientJson("GET", run(id)), { run: id, mark });
          },
          () => (this.live ? POLL_MS : HEADLESS_POLL_MS),
        );
      } while (this.pollAgain && !this.stopped && this.id);
    } catch (e) {
      if (!this.stopped && this.id === id) this.fail("run", e);
    } finally {
      this.polling = false;
    }
  }

  /// Sends the progress (and pictures) and the state for status `s` of run `run`, answering
  /// request `request` if given; whether it is still going. A status that is no longer the
  /// latest word (`mark`, as `fresh` takes it), or of a run since replaced, sends nothing:
  /// following goes on, and the next status says how the run is.
  /**
   * @param {any} s
   * @param {{ request?: number, run?: string | null, mark?: number }} [options]
   */
  async report(s, { request, run: of = this.id, mark } = {}) {
    const current = () => (mark === undefined ? !this.stopped && this.id === of : this.fresh(of, mark));
    if (!current()) return true;
    // Started by anyone (another page, the command line), the run is no longer this page's to
    // forget.
    this.unstarted &&= !s.started;
    // Its progress at least: with nothing to draw (live pictures off, or a run whose wavefield
    // the server no longer holds), nothing else.
    await this.frame(s, current, of);
    if (!current()) return true;
    const running = s.phase === "running";
    this.send({ type: "state", running, done: s.phase === "done", ...(request === undefined ? {} : { id: request }) });
    // One a restart interrupted before anyone started it never ran, so nothing stopped: it
    // reads as not started, as the list says, and Run sets it up again (`answer`).
    if (s.phase === "failed" || (s.phase === "interrupted" && s.started)) this.fail("run", s.error ?? s.phase);
    return running;
  }

  /// Sends status `s`'s progress, and, if pictures are live, the section's values (or a 3D
  /// view's three slices', and |v| in its volume when it shows it), the model under each the
  /// last frame didn't show and the gather's traces (protocol.js's Frame), of run `of`, while
  /// `current()`: checked after every request,
  /// so a frame of a run replaced meanwhile, or of a status since out of date, isn't sent. The
  /// requests go one at a time, chosen while a burst of new connections could stall
  /// `vibe-rations serve`, before its pool was fixed (docs/notes/server.md, "Remote runs");
  /// asking at once would gain little, as the server draws them one at a time under the run's
  /// lock, and a frame of a run replaced stops after one request. So do frames, each after the
  /// one before.
  frame(s, current, of = this.id) {
    const turn = this.frames.then(() => this.drawFrame(s, current, of));
    this.frames = turn.catch(() => {});
    return turn;
  }

  async drawFrame(s, current, of) {
    const progress = { type: /** @type {"frame"} */ ("frame"), step: s.step, totalSteps: s.total_steps, time: s.time, speed: s.speed };
    if (!this.live || !s.live) return current() && this.send({ ...progress, section: null, slices: null, volume: null, underlays: [], gather: null });
    const { field, plane, index, at, show, gather: component } = this.view;
    /** @type {View} */
    const v = { field, plane, index, at: /** @type {[number, number, number]} */ ([...at]), show, gather: component };
    const sections = [];
    const underlays = [];
    // The largest velocity anywhere, as the server's last answer has it (none from a server
    // from before it said).
    let peak;
    const peakOf = (response) => {
      const p = response.headers.get("X-Peak");
      if (p !== null && Number.isFinite(Number(p))) peak = Number(p);
    };
    const sent = this.underlaysSent.run === of ? this.underlaysSent.keys : new Set();
    const keys = [];
    for (const [plane, index] of cuts(v)) {
      const query = new URLSearchParams({ field: v.field, plane, index, format: "f32" });
      const response = await this.patient("GET", run(of, `/section?${query}`));
      if (!current()) return;
      peakOf(response);
      sections.push({
        width: Number(response.headers.get("X-Width")),
        height: Number(response.headers.get("X-Height")),
        clip: Number(response.headers.get("X-Clip")),
        values: await floats(response),
      });
      // The model under it, unless the last frame had it: the page keeps the last few.
      const key = `${plane} ${index}`;
      keys.push(key);
      if (sent.has(key)) continue;
      const model = await this.patient("GET", run(of, `/underlay?${new URLSearchParams({ plane, index })}`));
      if (!current()) return;
      underlays.push(underlayOf(key, Number(model.headers.get("X-Width")), Number(model.headers.get("X-Height")), await floats(model)));
    }
    let volume = null;
    if (showsVolume(v)) {
      const response = await this.patient("GET", run(of, `/volume?${new URLSearchParams({ blocks: String(VOLUME_BLOCKS) })}`));
      if (!current()) return;
      peakOf(response);
      const [width, height, depth, stride, max, clip] = ["X-Width", "X-Height", "X-Depth", "X-Stride", "X-Max", "X-Clip"].map((h) =>
        Number(response.headers.get(h)),
      );
      volume = { width, height, depth, stride, max, clip, values: new Uint8Array(await response.arrayBuffer()) };
    }
    const gather = v.gather && current() ? await this.traces(of, v.gather, s) : null;
    if (!current()) return;
    this.underlaysSent = { run: of, keys: new Set(keys) };
    const { section, slices, clip } = gathered(v, sections, volume);
    this.send({ ...progress, ...(peak === undefined ? {} : { peak }), view: v, section, slices, volume, clip, underlays, gather });
  }

  /// The frame a run of configuration `c` set up and not yet stepped would send, planned on the
  /// page: its progress at step 0 and, if pictures are live, the wavefield's zero sections (a
  /// 3D view's three, |v| in a volume of one block that holds nothing), the model under each
  /// the last frame didn't show, but a plane of more than MOST_NODES nodes', which has none
  /// until Run (the info list says so), and the traces, none recorded. One after the other with
  /// the frames, and only while `c` is still the configuration shown and has no run.
  plannedFrame(c) {
    const turn = this.frames.then(() => {
      const current = () => !this.stopped && !this.id && this.config === c;
      if (!current()) return;
      const progress = { type: /** @type {"frame"} */ ("frame"), step: 0, totalSteps: c.info.steps, time: 0, speed: 0 };
      if (!this.live) return this.send({ ...progress, section: null, slices: null, volume: null, underlays: [], gather: null });
      const { field, plane, index, at, show, gather: component } = this.view;
      /** @type {View} */
      const v = { field, plane, index, at: /** @type {[number, number, number]} */ ([...at]), show, gather: component };
      const [nx, ny, nz] = c.info.points;
      const size = { xy: [nx, ny], xz: [nx, nz], yz: [ny, nz] };
      const sections = [];
      const underlays = [];
      const sent = this.underlaysSent.run === c ? this.underlaysSent.keys : new Set();
      const keys = [];
      for (const [plane, index] of cuts(v)) {
        const [width, height] = size[plane];
        sections.push({ width, height, clip: 0, values: new Float32Array(width * height) });
        const key = `${plane} ${index}`;
        keys.push(key);
        if (sent.has(key)) continue;
        const model = c.planned.underlay(plane, index);
        if (model) underlays.push(underlayOf(key, model.width, model.height, model.values));
      }
      const volume = showsVolume(v) ? { width: 1, height: 1, depth: 1, stride: Math.max(nx, ny, nz), max: 0, clip: 0, values: new Uint8Array(1) } : null;
      const { receivers, samples } = c.info;
      const gather = v.gather ? { component: v.gather, receivers, samples, recorded: 0, values: new Float32Array(receivers * samples) } : null;
      this.underlaysSent = { run: c, keys: new Set(keys) };
      const { section, slices, clip } = gathered(v, sections, volume);
      this.send({ ...progress, peak: 0, view: v, section, slices, volume, clip, underlays, gather });
    });
    this.frames = turn.catch(() => {});
    return turn.catch((e) => {
      if (!this.stopped && this.config === c) this.fail("view", e);
    });
  }

  /// The traces of `component` of run `of` as status `s` has them, fetching only the samples
  /// recorded since the last time, unless the run has ended (its traces are un-warped then,
  /// every sample changed) or the run or component is another: a copy of what is kept, for the
  /// page.
  async traces(of, component, s) {
    const kept = this.kept?.run === of && this.kept.component === component ? this.kept : null;
    const ended = s.phase === "done" || s.step >= s.total_steps;
    const from = kept && !ended ? kept.recorded : 0;
    const response = await this.patient("GET", run(of, `/gather?${new URLSearchParams({ component, format: "f32", from })}`));
    const [receivers, samples, recorded, start] = ["X-Receivers", "X-Samples", "X-Recorded", "X-From"].map((h) =>
      Number(response.headers.get(h)),
    );
    const fresh = await floats(response);
    const sameShape = kept && kept.receivers === receivers && kept.samples === samples;
    const values = sameShape && start > 0 ? kept.values : new Float32Array(receivers * samples);
    const span = recorded - start;
    for (let r = 0; r < receivers && span > 0; r++) values.set(fresh.subarray(r * span, (r + 1) * span), r * samples + start);
    this.kept = { run: of, component, receivers, samples, recorded, values };
    return { component, receivers, samples, recorded, values: values.slice() };
  }
}

/// Why a configuration the page couldn't plan is set up on the server to show it (`load`), by
/// config.js's `fallback`, for the info list.
const FALLBACK = {
  large: "These model files are too large for this page to plan; the server sets the run up to show it.",
  spheres: "Its layers alone are unphysical, and only setting it up can say whether its spheres cover them; the server sets the run up to show it.",
};

/// What the info list says of planes the page planned no model under (more than MOST_NODES
/// nodes), or null: nor the absorbing layers' band, which the key names (app.js's draw path,
/// from the info) and the model's shade draws.
function tooLargeForModel(info) {
  const [nx, ny, nz] = info.points;
  const over = /** @type {[string, number][]} */ ([
    ["x–y", nx * ny],
    ["x–z", nx * nz],
    ["y–z", ny * nz],
  ]).filter(([, nodes]) => nodes > MOST_NODES);
  if (!over.length) return null;
  const names = over.map(([name]) => name);
  const planes = names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)} planes` : `${names[0]} plane`;
  if (info.pml_width > 0) return `The model under the ${planes}, more than 4096 × 4096 nodes, and the absorbing layers' band the key names are drawn once Run sets the run up.`;
  return `The model under the ${planes}, more than 4096 × 4096 nodes, is drawn once Run sets the run up.`;
}

const withNote = (note) => (note ? { note } : {});

/// Why the server didn't make or start a run, in words: short of memory now (507), or what
/// setting it up found (400); else as it says.
function startWords(e) {
  const message = String(e?.message ?? e);
  if (e?.status === 507) return `the server hasn't the memory for it now (${message}); finished runs it holds can be deleted from the list of runs`;
  if (e?.status === 400) return `the configuration has a problem: ${message}`;
  return message;
}

/// A model file's name as a path under a run's `files/`.
const filePath = (name) => name.split("/").map(encodeURIComponent).join("/");

/// The note for an inversion the server no longer holds.
const RESULTS_ONLY =
  "Results only: the server no longer holds this inversion, so there is nothing to draw. Model (.npy) takes its model as it last wrote it.";

/// A response's body as little-endian 32-bit floats.
/// A volume of |v| from a server at most this many blocks, 80³: half a MiB a frame, which
/// may come through a tunnel.
const VOLUME_BLOCKS = 1 << 19;

async function floats(response) {
  return new Float32Array(await response.arrayBuffer());
}

/// Closes the bitmaps of pictures that won't be sent.
function close(pictures) {
  for (const p of pictures) p?.bitmap.close();
}

async function bitmap(response) {
  const image = await createImageBitmap(await response.blob());
  return { width: image.width, height: image.height, bitmap: image };
}

/// Whether `vibe-rations serve` served this page, as `mode.json` beside it says: the page's build
/// writes `{"server": false}` for a static host, and the run server answers `{"server": true}`
/// itself. Any other answer (none, an error, something else) is a static host, and nothing is
/// said of it: only a run server is asked anything under /api/, which a static host would
/// answer 404, an error in the console on every visit. Beside the page, like its other files,
/// so a static host may serve it under a path of its own; the run server serves it at /.
/// Revalidated whatever the host says: one address may serve the static page one day and a
/// run server the next (localhost:8088, `just serve` and the solver's image).
export async function served(get = fetch) {
  try {
    const response = await get("mode.json", { cache: "no-cache" });
    if (!response.ok) return false;
    return (await response.json())?.server === true;
  } catch {
    return false;
  }
}

/// What the run server says of itself and its machine (GET /api/info): { threads, available,
/// machine, gpus, speeds, … }; null if it doesn't answer.
export async function serverInfo(get = fetch) {
  try {
    const response = await get("/api/info");
    return response.ok ? await response.json() : null;
  } catch {
    return null;
  }
}

/// The server that served this page, if it is `vibe-rations serve`: what it says of itself
/// (serverInfo), or null for a static host, which is asked nothing more than `mode.json`.
export async function findServer(get = fetch) {
  return (await served(get)) ? serverInfo(get) : null;
}

/// The runs on that server, newest first.
export const listRuns = () => json("GET", "/api/runs");

/// The files run `id` has written, [{path, bytes}], and where each is fetched from.
export const listOutputs = (id) => json("GET", run(id, "/outputs"));
export const outputUrl = (id, path) => run(id, `/outputs/${path.split("/").map(encodeURIComponent).join("/")}`);

/// The phases a run goes no further from: what it has then is what it keeps.
export const ENDED = new Set(["done", "failed", "interrupted"]);

/// Whether run `s` (a status) was interrupted by a restart of the server before anyone started
/// it: it never ran, has no results or files, and can't be run, so the page treats it as a
/// configuration not started (`runLabel`), which Run sets up again.
const interruptedUnstarted = (s) => s.phase === "interrupted" && !s.started;

/// Run `r` (a status) in words, for the list of the server's runs: its name, "FWI" if an
/// inversion (the tab's name), how far it is, and "results only" once the server no longer holds
/// the wavefield of a run done or failed (an interrupted run never holds it, which its word
/// says; one interrupted before anyone started it has no results, and is "not started" as
/// before). The name is cut short (…) where the words would be wider than `room` by `width` (a
/// canvas's measureText in the list's font), so that the rest stays in view. The words beside
/// a name cut to three letters fit the narrowest list, a laptop's sidebar, 248 px in DejaVu
/// Sans: with "inversion", and "results only" after "interrupted", some didn't (303 px).
export function runLabel(r, room = Infinity, width = (text) => text.length) {
  const share = `${r.total_steps ? Math.floor((100 * r.step) / r.total_steps) : 0}%`;
  const phase =
    {
      running: `running, ${share}`,
      // Set up to be shown and never run, or run and paused.
      paused: r.started ? `paused, ${share}` : "not started",
      created: "being set up",
      // Stopped by a restart of the server: a run never started has nothing to show for it,
      // results or files, and is as it was.
      interrupted: r.started ? "interrupted" : "not started",
    }[r.phase] ?? r.phase;
  const resultsOnly = (r.phase === "done" || r.phase === "failed") && !r.live;
  const rest = [r.kind === "inversion" ? "FWI" : null, phase, resultsOnly ? "results only" : null]
    .filter(Boolean)
    .join(" · ");
  const whole = r.name.replace(/\.toml$/, "");
  let label = `${whole} · ${rest}`;
  for (let keep = whole.length - 1; keep >= 3 && width(label) > room; keep--) label = `${whole.slice(0, keep)}… · ${rest}`;
  return label;
}

/// What the status line says of Run's model file `file` on its way to the server, the `index`th
/// of `count` (a `sending` message): "Sending vp.npy, 2 of 3", the name cut short from its start
/// (…, its end kept: the visitor's files tend to differ there) where the words would be wider
/// than `room` by `width` (a canvas's measureText in the status line's font), but to no fewer
/// than `KEPT_OF_NAME` characters; then "Sending 2 of 3"; and null where that is too wide as
/// well (a phone's header, the room beside the page's name).
export function sendingWords({ file, index, count }, room = Infinity, width = (text) => text.length) {
  const words = (name) => `Sending ${name}, ${index} of ${count}`;
  if (width(words(file)) <= room) return words(file);
  for (let keep = file.length - 1; keep >= KEPT_OF_NAME; keep--) {
    const said = words(`…${file.slice(file.length - keep)}`);
    if (width(said) <= room) return said;
  }
  const counted = `Sending ${index} of ${count}`;
  return width(counted) <= room ? counted : null;
}

/// The fewest characters of a model file's name worth saying: "-rho.npy" tells it from
/// "-vp.npy", and fewer ("…y") say nothing of it.
const KEPT_OF_NAME = 8;

/// An Underlay from the server's `/underlay` answer, `all` its floats: the shade, then vp, vs
/// and ρ, each width × height; a server from before vs and ρ were sent answers the first two,
/// and the model view then has vp alone. Exported for the tests.
export function underlayOf(key, width, height, all) {
  const n = width * height;
  const part = (i) => (all.length >= (i + 1) * n ? all.slice(i * n, (i + 1) * n) : null);
  return { key, width, height, shade: part(0), vp: part(1), vs: part(2), rho: part(3) };
}
