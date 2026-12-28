// @ts-check
// When the worker's solver works, apart from WebAssembly and the browser, so that Node can test
// it (web/test/scheduler.test.mjs): the handlers of the page's messages, the run loop that
// steps a simulation in chunks of about CHUNK_MS with its section's values after each, and the inversion
// loop that steps an inversion a unit at a time.
//
// One loop at a time. Every message that starts or stops one (load, run, pause, invert,
// stopInversion, resumeInversion) bumps `generation`, and a loop carries on only while the
// generation and the object it steps are the ones it started with, checked after every
// await: a pause and a run in quick succession leave one loop, not two, and a loop never
// touches a simulation that a load has freed. Requests for pictures while nothing runs are
// coalesced: the latest view is drawn once, after the picture in progress.

export const CHUNK_MS = 50;
// With live pictures off, longer chunks and progress only: more of the machine for the run.
export const HEADLESS_CHUNK_MS = 500;
// With live pictures, a run plays over PACE_MS at least, a picture every FRAME_MS at most: a
// small one (a 2D example steps in a few chunks) would otherwise be over before it could be
// watched. Each picture takes the steps that are the run's share of the time the picture
// before took, so slow pictures don't slow it further; a run that would take longer than
// PACE_MS anyway takes more steps a picture than that, and isn't slowed at all.
export const PACE_MS = 8000;
export const FRAME_MS = 1000 / 60;
// A frame says the run is paced once this many pictures in a row were, and no longer once as
// many weren't: a run about as long as PACE_MS by itself has the odd quick picture whose chunk
// the pace cuts short, which said "paced to watch" for that one picture, then not.
export const PACED_RUN = 3;
// The speed is the run's own pace, pictures and pauses for messages included, over about the
// last few seconds, so the time left it implies is honest.
const SPEED_WINDOW_MS = 4000;

/// What only a broken WebAssembly instance throws (a panic, an out-of-bounds access): nothing
/// in it can be trusted afterwards.
export const isFatal = (e) => typeof WebAssembly !== "undefined" && e instanceof WebAssembly.RuntimeError;

const message = (e) => String(e?.message ?? e);

/// A volume of |v| at most this many blocks (the solver's own most, 128³: 2 MiB a frame).
export const VOLUME_BLOCKS = 1 << 21;

/**
 * What a [`Scheduler`] works with (its constructor says what each is).
 * @typedef {object} Hooks
 * @property {any} Simulator
 * @property {any} Inverter
 * @property {(toml: string) => Promise<any>} files
 * @property {(frame: any) => Promise<{ width: number, height: number, bitmap: ImageBitmap }>} picture
 * @property {(message: import("./protocol.js").FromSolver, transfer?: Transferable[]) => void} send
 * @property {() => Promise<void>} tick
 * @property {() => number} now
 * @property {(ms: number) => Promise<void>} [sleep]
 */

export class Scheduler {
  /// `Simulator` and `Inverter` are the WebAssembly classes (or fakes); `files(toml)` resolves
  /// to the model files a configuration names, freed after use; `picture(frame)` takes an
  /// inversion's Frame's pixels at once and resolves to { width, height, bitmap } (a run's
  /// sections go as values, which the page colours); `send(message,
  /// transfer)` posts to the page; `tick()` resolves after the messages waiting have been
  /// handled; `now()` reads a clock in milliseconds; `sleep(ms)` resolves after `ms` (without
  /// it, the pace of small runs isn't kept).
  /** @param {Hooks} hooks */
  constructor({ Simulator, Inverter, files, picture, send, tick, now, sleep = async () => {} }) {
    this.Simulator = Simulator;
    this.Inverter = Inverter;
    this.files = files;
    this.picture = picture;
    this.send = send;
    this.tick = tick;
    this.now = now;
    this.sleep = sleep;
    this.generation = 0;
    this.sim = null;
    this.running = false;
    // What the section and gather show (protocol.js's View); the page colours them.
    /** @type {import("./protocol.js").View} */
    this.view = { field: "vz", plane: "xz", index: 0, at: [0, 0, 0], show: "slices", gather: null };
    // The planes and positions ("xz 3") whose model the last frame sent or the page had: the
    // page keeps the last few, and a frame sends the rest.
    this.underlaysSent = new Set();
    this.live = true;
    // An inversion of synthetic data, stepped a unit at a time (a shot, the start, an
    // iteration) while `inverting`; the run waits meanwhile, and the other way round.
    this.inv = null;
    this.inverting = false;
    this.inversionView = { parameter: "vs", show: "update", plane: "xz", index: 0, gain: 1, map: "classic" };
    // Steps per chunk, adapted to the machine, and whether the pace cut the last one short,
    // how many in a row it did or didn't, and what the frames say (PACED_RUN); and the steps
    // and time behind the speed figure.
    this.chunk = 1;
    this.paced = false;
    this.pacedRun = 0;
    this.saysPaced = false;
    this.work = { steps: 0, ms: 0 };
    // Loads so far: fetching model files lets a newer one start before an older one is done,
    // and only the newest may set up.
    this.loads = 0;
    // Pictures asked for while nothing runs: one drawn at a time, the latest after it.
    this.redraws = { run: { drawing: false, stale: false }, inversion: { drawing: false, stale: false } };
  }

  /// Handles a message from the page; resolves when the handler is done (not the loops it
  /// starts). Never rejects: what fails is reported to the page.
  async handle(data) {
    const handler = Scheduler.handlers[data?.type];
    if (!handler) return;
    try {
      await handler.call(this, data);
    } catch (e) {
      this.fail(data.type, e);
    }
  }

  /// Reports an error; a fatal one also drops what WebAssembly holds, unfreed (freeing could
  /// fail too), and stops both loops: the page starts a new worker.
  fail(during, e) {
    const fatal = isFatal(e);
    if (fatal) {
      this.generation += 1;
      this.sim = this.inv = null;
      this.running = this.inverting = false;
    }
    this.send({ type: "error", during, message: message(e), fatal });
  }

  /// Whether a loop started at `generation` on `object` (a simulation or an inversion) may
  /// carry on.
  current(generation, object) {
    return generation === this.generation && (object === this.sim || object === this.inv);
  }

  /** @param {{ id?: number, [more: string]: unknown }} [state] */
  sendState({ id, ...extra } = {}) {
    this.send({ type: "state", running: this.running, ...extra, ...(id === undefined ? {} : { id }) });
  }

  /// Mcells per second over the recent past.
  speed(sim) {
    return this.work.ms > 0 ? (sim.cells * this.work.steps) / (this.work.ms * 1e3) : 0;
  }

  /// The run's progress, and, if pictures are live, the section's values (or a 3D view's
  /// three slices', and |v| in its volume), the model under each the last frame didn't show,
  /// and the gather's traces, for the page to colour (protocol.js's Frame). Every call into WebAssembly happens
  /// at once, before anything is awaited, so a load can't pull the simulation from under it.
  async frame(sim) {
    const progress = {
      type: /** @type {"frame"} */ ("frame"),
      step: sim.step,
      totalSteps: sim.totalSteps,
      time: sim.time,
      speed: this.speed(sim),
      paced: this.saysPaced,
      peak: sim.peak,
      section: null,
      slices: null,
      volume: null,
      underlays: [],
      gather: null,
    };
    if (!this.live) return this.send(progress);
    const v = this.view;
    const planes = cuts(v);
    const sections = planes.map(([plane, index]) => values(sim.sectionValues(v.field, plane, index)));
    const keys = planes.map(([plane, index]) => `${plane} ${index}`);
    const underlays = planes
      .map(([plane, index], i) => (this.underlaysSent.has(keys[i]) ? null : model(sim.underlay(plane, index), keys[i])))
      .filter(Boolean);
    const volume = showsVolume(v) ? blocks(sim.volume(VOLUME_BLOCKS)) : null;
    const gather = v.gather ? traces(sim.traces(v.gather), v.gather) : null;
    this.underlaysSent = new Set(keys);
    const transfer = sections.map((s) => s.values.buffer);
    for (const u of underlays) transfer.push(u.shade.buffer, u.vp.buffer, u.vs.buffer, u.rho.buffer);
    if (volume) transfer.push(volume.values.buffer);
    if (gather) transfer.push(gather.values.buffer);
    const { section, slices, clip } = gathered(v, sections, volume);
    // With the view they are of: the page's replay keeps one view's sections.
    this.send({ ...progress, view: { ...v }, clip, section, slices, volume, underlays, gather }, transfer);
  }

  /// What `use(files)` returns for the model files `toml` names, which are freed afterwards,
  /// unless WebAssembly broke meanwhile: a trap leaves them borrowed, so freeing them would
  /// throw an error of its own, which would hide the one that says the solver is broken.
  async withFiles(toml, use) {
    const files = await this.files(toml);
    let result;
    try {
      result = use(files);
    } catch (e) {
      if (!isFatal(e)) files.free();
      throw e;
    }
    files.free();
    return result;
  }

  /// A Frame's picture, the Frame freed.
  take(frame) {
    try {
      return this.picture(frame);
    } finally {
      frame.free();
    }
  }

  /// Steps `sim` until its end, or until step `until` if that comes first, and pauses there.
  async loop(generation, sim, until = Infinity) {
    // How long the last picture took, its chunk, its drawing and the messages after it.
    let last = FRAME_MS;
    const end = () => Math.min(sim.totalSteps, until);
    while (this.running && this.current(generation, sim) && sim.step < end()) {
      const t0 = this.now();
      // Watched, a picture takes no more than the run's share of PACE_MS for the time a
      // picture takes; `paced` when that is fewer steps than a chunk: the pace slows the run.
      const pace = this.live ? Math.max(1, Math.ceil((sim.totalSteps * Math.max(FRAME_MS, last)) / PACE_MS)) : Infinity;
      const paced = pace < this.chunk;
      this.pacedRun = paced === this.paced ? this.pacedRun + 1 : 1;
      this.paced = paced;
      if (this.pacedRun >= PACED_RUN || !this.live) this.saysPaced = paced;
      let taken;
      try {
        taken = sim.advance(Math.min(this.chunk, pace, end() - sim.step));
      } catch (e) {
        return this.stop("run", e);
      }
      const ms = this.now() - t0;
      const target = this.live ? CHUNK_MS : HEADLESS_CHUNK_MS;
      this.chunk = Math.max(1, Math.min(5000, Math.round((Math.max(taken, 1) * target) / Math.max(ms, 1))));
      try {
        await this.frame(sim);
      } catch (e) {
        // A picture that fails (a view the run can't draw) pauses the run: the page says why.
        if (this.current(generation, sim)) return this.stop("view", e);
        return;
      }
      if (this.paced) {
        const wait = t0 + FRAME_MS - this.now();
        if (wait > 0) await this.sleep(wait);
      }
      // Let messages (pause, view changes) in before the next chunk.
      await this.tick();
      last = this.now() - t0;
      this.count(taken, last);
    }
    if (this.running && this.current(generation, sim)) {
      this.running = false;
      this.sendState(sim.step < sim.totalSteps ? {} : { done: true });
    }
  }

  /// Adds a chunk to the speed figure, forgetting the distant past.
  count(steps, ms) {
    this.work.steps += steps;
    this.work.ms += ms;
    if (this.work.ms > SPEED_WINDOW_MS) {
      this.work.steps /= 2;
      this.work.ms /= 2;
    }
  }

  /// Stops the run after an error in it.
  stop(during, e) {
    this.generation += 1;
    this.running = false;
    this.sendState();
    this.fail(during, e);
  }

  sendInversion(extra = {}) {
    let status = null;
    try {
      status = this.inv ? JSON.parse(this.inv.status()) : null;
    } catch {}
    this.send({ type: "inversion", status, running: this.inverting, ...extra });
  }

  /// A picture of the inversion, or why there is none (no gradient yet, say).
  async inversionFrame(inv) {
    const v = this.inversionView;
    let f;
    try {
      f = inv.picture(v.parameter, v.show, v.plane, v.index, v.gain, v.map);
    } catch (e) {
      if (isFatal(e)) throw e;
      return this.send({ type: "inversionFrame", section: null, note: message(e) });
    }
    const { clip, low } = f;
    const section = await this.take(f);
    if (inv !== this.inv) return close([section]);
    this.send({ type: "inversionFrame", section, clip, low }, [section.bitmap]);
  }

  async invertLoop(generation, inv) {
    while (this.inverting && this.current(generation, inv)) {
      let more;
      try {
        // Blocks until the unit is done: a forward or gradient run per shot.
        more = inv.advance();
      } catch (e) {
        this.generation += 1;
        this.inverting = false;
        // A panic leaves the inverter unusable (its borrow is never released): fail() drops it.
        this.fail("invert", e);
        return this.sendInversion();
      }
      if (!more) this.inverting = false;
      this.sendInversion();
      try {
        await this.inversionFrame(inv);
      } catch (e) {
        return this.fail("invert", e);
      }
      if (!this.inverting || !this.current(generation, inv)) return;
      // Let messages (stop, view changes) in before the next unit.
      await this.tick();
    }
  }

  /// Draws the latest view once nothing else is drawing it: `which` is "run" or "inversion".
  async redraw(which) {
    const r = this.redraws[which];
    r.stale = true;
    if (r.drawing) return;
    r.drawing = true;
    try {
      while (r.stale) {
        // The run the view was asked for: a load that comes in with the requests below sets
        // up another, which the page sends its own view for once it is set up (drawn in this
        // one, a plane could be off its grid).
        const sim = this.sim;
        // Later requests waiting in the queue update the view first: the picture drawn after
        // the tick is theirs too. Only those that come in while it is drawn ask for another.
        await this.tick();
        r.stale = false;
        if (which === "run") {
          // A running loop draws the latest view after its chunk.
          if (this.sim && this.sim === sim && !this.running) await this.frame(this.sim);
        } else if (this.inv && !this.inverting) {
          await this.inversionFrame(this.inv);
        }
      }
    } catch (e) {
      this.fail(which === "run" ? "view" : "invert", e);
    } finally {
      r.drawing = false;
    }
  }

  /**
   * The page's messages by type, each handled with the scheduler as `this`.
   * @type {Record<string, (this: Scheduler, data: any) => Promise<void>>}
   */
  static handlers = {
    async load({ toml }) {
      this.generation += 1;
      this.running = false;
      // An inversion belongs to the configuration before: it goes, and its memory with it.
      if (this.inv) {
        this.inverting = false;
        this.inv.free();
        this.inv = null;
        this.sendInversion({ cleared: true });
      }
      this.sim?.free();
      this.sim = null;
      const ticket = ++this.loads;
      let made;
      try {
        made = await this.withFiles(toml, (files) => (ticket === this.loads ? new this.Simulator(toml, files) : undefined));
      } catch (e) {
        if (ticket !== this.loads && !isFatal(e)) return;
        this.sendState();
        return this.fail("load", e);
      }
      if (ticket !== this.loads) return made?.free();
      this.sim = made;
      // The page keeps the model under each plane for a run: a new one hasn't had any.
      this.underlaysSent = new Set();
      this.chunk = 1;
      this.paced = this.saysPaced = false;
      this.pacedRun = 0;
      this.work = { steps: 0, ms: 0 };
      this.send({ type: "loaded", info: JSON.parse(made.info()) });
      this.sendState();
    },

    // `id`, if the page gave one, comes back on the state that answers: the page knows the
    // answer to its latest request from states sent before it was handled. `until`, if given,
    // is a step to pause at, whatever the machine's speed (the page's tests: ?debug's
    // `pauseAt`); a run already there doesn't start.
    async run({ id, until }) {
      const sim = this.sim;
      until ??= Infinity;
      // Already running, or nothing to run: say so, so the page's button follows.
      if (!sim || this.running) return this.sendState({ id });
      this.generation += 1;
      if (this.inverting) {
        this.inverting = false;
        this.sendInversion();
      }
      if (sim.step >= sim.totalSteps) return this.sendState({ done: true, id });
      if (sim.step >= until) return this.sendState({ id });
      this.running = true;
      this.sendState({ id });
      this.loop(this.generation, sim, until);
    },

    async pause({ id }) {
      if (this.running) {
        this.generation += 1;
        this.running = false;
      }
      this.sendState({ id });
    },

    async view({ view }) {
      const { field, plane, index, at, show, gather } = { ...this.view, ...view };
      this.view = { field, plane, index, at, show, gather };
      this.redraw("run");
    },

    async live({ on }) {
      this.live = on;
      if (on) this.redraw("run");
    },

    // The memory a configuration would need, worked out without setting it up: as a run, or
    // as the start of an inversion.
    async estimate({ toml, id, kind }) {
      try {
        if (kind === "inversion") {
          // Inversions take layers and spheres: no model files to fetch.
          this.send({ type: "estimate", id, memory: JSON.parse(this.Inverter.estimateMemory(toml)) });
        } else {
          const memory = await this.withFiles(toml, (files) => this.Simulator.estimateMemory(toml, files));
          this.send({ type: "estimate", id, memory: JSON.parse(memory) });
        }
      } catch (e) {
        if (isFatal(e)) return this.fail("estimate", e);
        this.send({ type: "estimate", id, error: message(e) });
      }
    },

    async invert({ start, truth }) {
      this.generation += 1;
      if (this.running) {
        this.running = false;
        this.sendState();
      }
      this.inverting = false;
      this.inv?.free();
      this.inv = null;
      try {
        this.inv = new this.Inverter(start, truth);
      } catch (e) {
        this.sendInversion();
        return this.fail("invert", e);
      }
      this.inverting = true;
      this.sendInversion();
      this.invertLoop(this.generation, this.inv);
    },

    // Takes effect after the unit in progress.
    async stopInversion() {
      if (this.inverting) {
        this.generation += 1;
        this.inverting = false;
      }
      this.sendInversion();
    },

    async resumeInversion() {
      const inv = this.inv;
      if (!inv || this.inverting || JSON.parse(inv.status()).stage === "done") return;
      this.generation += 1;
      if (this.running) {
        this.running = false;
        this.sendState();
      }
      this.inverting = true;
      this.sendInversion();
      this.invertLoop(this.generation, inv);
    },

    async inversionView({ view }) {
      this.inversionView = { ...this.inversionView, ...view };
      this.redraw("inversion");
    },

    async modelNpy({ parameter }) {
      try {
        if (!this.inv) throw new Error("there is no inversion");
        const bytes = this.inv.modelNpy(parameter);
        this.send({ type: "modelNpy", parameter, bytes }, [bytes.buffer]);
      } catch (e) {
        this.fail("download", e);
      }
    },

    async npy({ component }) {
      try {
        if (!this.sim) throw new Error("nothing is set up");
        const bytes = this.sim.tracesNpy(component);
        this.send({ type: "npy", component, bytes }, [bytes.buffer]);
      } catch (e) {
        this.fail("download", e);
      }
    },
  };
}

/// A SectionValues' contents, the WebAssembly object freed.
function values(v) {
  try {
    return { width: v.width, height: v.height, clip: v.clip, values: v.take_values() };
  } finally {
    v.free();
  }
}

/// The sections a view shows, [plane, index] each: its plane's, or a 3D view's three slices'
/// (yz, xz and xy through its node `at`), unless it shows |v| alone. Shared with remote.js.
export function cuts(view) {
  if (view.plane !== "3d") return [[view.plane, view.index]];
  if (view.show === "volume") return [];
  const [i, j, k] = view.at;
  return [
    ["yz", i],
    ["xz", j],
    ["xy", k],
  ];
}

/// Whether a view shows |v| in its volume: a 3D view's, with its slices or alone. Shared with
/// remote.js.
export const showsVolume = (view) => view.plane === "3d" && (view.show === "both" || view.show === "volume");

/// A frame's pictures from the sections `cuts(view)` named, in that order: a plane's section,
/// or a 3D view's slices with the scale they share (the largest of their clips: one colour, one
/// value, across the box); and the clip the frame carries: the section's or the slices', or
/// the volume's where it is shown alone. Shared with remote.js.
export function gathered(view, sections, volume = null) {
  if (view.plane !== "3d") return { section: sections[0], slices: null, clip: sections[0].clip };
  if (sections.length === 0) return { section: null, slices: null, clip: volume?.clip ?? 0 };
  const [yz, xz, xy] = sections;
  const clip = Math.max(yz.clip, xz.clip, xy.clip);
  return { section: null, slices: { yz, xz, xy, clip }, clip };
}

/// A Volume's contents, as protocol.js has them, the WebAssembly object freed.
function blocks(v) {
  try {
    return { width: v.width, height: v.height, depth: v.depth, stride: v.stride, max: v.max, clip: v.clip, values: v.take_values() };
  } finally {
    v.free();
  }
}

/// An Underlay's contents, as protocol.js has them, the WebAssembly object freed.
function model(u, key) {
  try {
    return { key, width: u.width, height: u.height, shade: u.shade(), vp: u.vp(), vs: u.vs(), rho: u.rho() };
  } finally {
    u.free();
  }
}

/// A Traces' contents, the WebAssembly object freed.
function traces(t, component) {
  try {
    return { component, receivers: t.receivers, samples: t.samples, recorded: t.recorded, values: t.take_values() };
  } finally {
    t.free();
  }
}

/// Closes the bitmaps of pictures that won't be sent, once they exist.
function close(pictures) {
  for (const p of pictures) Promise.resolve(p).then((p) => p?.bitmap?.close?.(), () => {});
}
