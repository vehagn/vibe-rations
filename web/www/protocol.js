// The messages between the page (app.js) and its solver: worker.js (WebAssembly in a Web
// Worker, its handlers in scheduler.js) or remote.js (`vibe-rations serve`'s solver), which
// answer the same messages. Types only, as JSDoc for editors (decision D10: no TypeScript
// compiler in the build or `just lint`); nothing here runs. A new message goes here, in the
// web-app skill's list and in the README's, in the same change.

/**
 * What a section shows: a field on a plane through a node along its normal. The colour map
 * and gain are the page's own: it colours the values itself, so a change of either needs
 * nothing from the solver.
 * @typedef {object} View
 * @property {"vx" | "vy" | "vz" | "p"} field
 * @property {"xy" | "xz" | "yz"} plane
 * @property {number} index The node along the plane's normal.
 * @property {string | null} gather The component whose traces come with each frame, or none
 *   (the gather's panel hidden).
 */

/**
 * A section's values on its plane's nodes, row by row from the top (view::SectionValues).
 * @typedef {object} SectionValues
 * @property {number} width Nodes across.
 * @property {number} height Nodes down.
 * @property {Float32Array} values width × height.
 * @property {number} clip The value its colour scale reaches at gain 1; the page divides it
 *   by its gain.
 */

/**
 * The model under a section (view::Underlay), sent with the first frame of a plane and
 * position after a set-up: the page keeps it for the run, by `key`.
 * @typedef {object} Underlay
 * @property {string} key `${plane} ${index}`.
 * @property {number} width
 * @property {number} height
 * @property {Float32Array} shade 1 over the slowest rock, darker over faster rock and in the
 *   absorbing layers (snapshot.rs).
 * @property {Float32Array} vp m/s.
 */

/**
 * A component's traces so far.
 * @typedef {object} Traces
 * @property {string} component
 * @property {number} receivers
 * @property {number} samples In each trace, recorded or not.
 * @property {number} recorded Samples recorded so far; final once the run is done (the
 *   time-dispersion transform un-warps every sample at the end).
 * @property {Float32Array} values Each receiver's samples in turn, receivers × samples, those
 *   not recorded yet zero.
 */

/**
 * @typedef {object} ToSolver
 * @property {"open" | "load" | "run" | "pause" | "view" | "live" | "npy" | "estimate" | "invert"
 *   | "stopInversion" | "resumeInversion" | "inversionView" | "modelNpy" | "attach"} type
 *   `open` {files: [name, Uint8Array][], replace}: the visitor's model files (worker.js only);
 *   `load` {toml, name}; `run` and `pause` {id}, answered by a `state` carrying the id;
 *   `view` {view: View}; `live` {on}; `npy` {component}; `estimate` {toml, id, kind};
 *   `invert` {start, truth, name}; `stopInversion`, `resumeInversion`; `inversionView`
 *   {view: {parameter, show, plane, index, gain, map}}; `modelNpy` {parameter}; `attach`
 *   {id} (remote.js only).
 */

/**
 * A run's progress after a chunk of steps, and, with live pictures, what it looks like.
 * @typedef {object} Frame
 * @property {"frame"} type
 * @property {number} step
 * @property {number} totalSteps
 * @property {number} time Seconds.
 * @property {number} speed Mcells/s over the last few seconds, pictures included.
 * @property {boolean} [paced] Slowed to be watched (scheduler.js's PACE_MS).
 * @property {number} [peak] The largest particle velocity anywhere, m/s (none on a server).
 * @property {View} [view] The view the values are of.
 * @property {number} [clip] The section's clip, as `section` has it.
 * @property {SectionValues | null} section None with live pictures off.
 * @property {Underlay | null} [underlay] The model under the section, when the page hasn't
 *   had it for this plane and position since the set-up.
 * @property {Traces | null} gather
 */

/**
 * @typedef {object} FromSolver
 * @property {"ready" | "loaded" | "state" | "frame" | "estimate" | "npy" | "inversion"
 *   | "inversionFrame" | "modelNpy" | "error" | "inversionAttached" | "reconnecting"} type
 *   `ready` {threads, isolated, server?}; `loaded` {info, id?, toml?, name?}; `state`
 *   {running, done?, id?}; `frame` (Frame); `estimate` {id, memory | error}; `npy`
 *   {component, bytes}; `inversion` {status, running, id?, cleared?}; `inversionFrame`
 *   {section: {width, height, bitmap} | null, clip, low, note?}; `modelNpy` {parameter,
 *   bytes}; `error` {during, message, fatal?}; `inversionAttached` and `reconnecting`
 *   (remote.js only).
 */

/**
 * What worker.js and remote.js both are to the page.
 * @typedef {object} Solver
 * @property {(message: ToSolver, transfer?: Transferable[]) => void} postMessage
 * @property {((event: { data: FromSolver | Frame }) => void) | null} onmessage
 * @property {((event: ErrorEvent | Event) => void) | null} onerror
 * @property {() => void} terminate
 */

export {};
