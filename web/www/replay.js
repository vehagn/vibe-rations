// The run so far as sections, to scrub back through and play in a loop while it is paused or
// once it is done, without running it again. A frame is {step, time, clip, view, width,
// height, values}: the section's values (a Float32Array, width × height) as the solver sent
// them, which the page colours with the gain and colour map it has when it shows them, so a
// change of either recolours the replay rather than ending it; or, for a 3D view, {step, time,
// clip, view, slices, volume} with the three slices' values (protocol.js's Slices) and |v| in
// the volume (its Volume), either of them null when the view doesn't show it.
//
// The frames are kept within a budget of bytes (their values') by thinning: when they would
// go over it, every other one goes, and from then on only every other new one is kept, so what
// is held always covers the whole run from its start, more sparsely the longer it is. The
// newest frame is always held, kept or not, since it is the one on the screen. The values live
// in the page's JavaScript heap, apart from the solver's 4 GiB of WebAssembly.
//
// This is the whole interface the page uses: add, at, find, length, last, restart, clear.

/// About 256 MB of sections: 2,000 of 200 × 150 nodes.
export const BUDGET = 256 * 2 ** 20;

/// The budget for a device with `gigabytes` of memory (`navigator.deviceMemory`, which only
/// some browsers give, rounded down to 0.25–8): a sixteenth of it, at most BUDGET, so a phone
/// with little memory keeps fewer sections; BUDGET when the browser doesn't say.
export const budgetFor = (gigabytes) =>
  gigabytes > 0 ? Math.min(BUDGET, Math.round((gigabytes * 2 ** 30) / 16)) : BUDGET;

const bytes = (frame) => {
  const { slices, volume } = frame;
  if (!slices && !volume) return frame.values.byteLength;
  return (slices ? slices.yz.values.byteLength + slices.xz.values.byteLength + slices.xy.values.byteLength : 0) + (volume?.values.byteLength ?? 0);
};

export class Replay {
  constructor(budget = BUDGET) {
    this.budget = budget;
    this.frames = [];
    // Every `stride`th frame is kept; `count` numbers them from the run's start.
    this.stride = 1;
    this.count = 0;
    this.bytes = 0;
    // Whether the newest is held only for being the newest.
    this.provisional = false;
  }

  get length() {
    return this.frames.length;
  }

  /// The `i`th frame held, from the oldest.
  at(i) {
    return this.frames[i];
  }

  /// The index of the last frame held at or before `time` (the first if none is).
  find(time) {
    let [lo, hi] = [0, this.frames.length - 1];
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (this.frames[mid].time <= time) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }

  /// The newest frame, or null.
  get last() {
    return this.frames.at(-1) ?? null;
  }

  /// Holds `frame`, the newest.
  add(frame) {
    const newest = this.last;
    if (newest?.step === frame.step) {
      // The same moment drawn again (the page shown again, say): it takes the place of the last.
      this.drop(this.frames.length - 1);
      this.count = newest.n;
    } else if (this.provisional) {
      this.drop(this.frames.length - 1);
    }
    const n = this.count++;
    this.frames.push({ ...frame, n });
    this.bytes += bytes(frame);
    this.provisional = n % this.stride !== 0;
    while (this.bytes > this.budget && this.thin());
  }

  /// Keeps every other frame of those kept (and the newest); whether any went.
  thin() {
    if (this.frames.length <= 2) return false;
    this.stride *= 2;
    const newest = this.frames.pop();
    const kept = [];
    for (const f of this.frames) {
      if (f.n % this.stride === 0) kept.push(f);
      else this.release(f);
    }
    const removed = kept.length < this.frames.length;
    this.frames = [...kept, newest];
    this.provisional = newest.n % this.stride !== 0;
    return removed || this.frames.length > 2;
  }

  /// Starts again from the newest frame, which stays (it is on the screen) until the next
  /// is added: the frames before were of a view that has changed.
  restart() {
    const newest = this.frames.pop();
    for (const f of this.frames) this.release(f);
    this.frames = newest ? [{ ...newest, n: 0 }] : [];
    this.stride = 1;
    this.count = 0;
    this.provisional = Boolean(newest);
  }

  /// Drops every frame: a new run.
  clear() {
    for (const f of this.frames) this.release(f);
    this.frames = [];
    this.stride = 1;
    this.count = 0;
    this.provisional = false;
  }

  drop(i) {
    this.release(this.frames[i]);
    this.frames.splice(i, 1);
  }

  release(frame) {
    this.bytes -= bytes(frame);
  }
}
