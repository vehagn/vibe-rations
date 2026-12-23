// The messages between the page (app.js) and its solver: worker.js (WebAssembly in a Web
// Worker, its handlers in scheduler.js) or remote.js (`vibe-rations serve`'s solver), which
// answer the same messages. Types only, as JSDoc for editors (decision D10: no TypeScript
// compiler in the build or `just lint`); nothing here runs. A new message goes here, in the
// web-app skill's list and in the README's, in the same change.

/**
 * What the picture shows: a field on a plane through a node along its normal, or, in 3D, on
 * the three planes through one node (slices in a box the page turns). The colour map, gain
 * and the box's camera are the page's own: it colours and turns the values itself, so a
 * change of any needs nothing from the solver.
 * @typedef {object} View
 * @property {"vx" | "vy" | "vz" | "p"} field
 * @property {"xy" | "xz" | "yz" | "3d"} plane
 * @property {number} index The node along the plane's normal (a plane's).
 * @property {[number, number, number]} [at] The node, (i, j, k), the three slices of "3d" go
 *   through: the yz slice at x node i, xz at y node j, xy at z node k.
 * @property {"slices" | "both" | "volume"} [show] What a "3d" view shows: its slices, the
 *   slices and |v| in the volume in front of them, or |v| alone.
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
 * The three slices of a "3d" view, each a section's values, and the scale they share: the
 * largest of their clips, so that one colour means one value across the box.
 * @typedef {object} Slices
 * @property {SectionValues} yz Through `at`'s x node.
 * @property {SectionValues} xz Through its y node.
 * @property {SectionValues} xy Through its z node.
 * @property {number} clip
 */

/**
 * The particle speed |v| over the whole grid in blocks of `stride`³ nodes, each block's
 * largest, as bytes on a square-root scale from the largest anywhere (view::Volume): a 3D
 * texture's worth, of at most scheduler.js's VOLUME_BLOCKS (remote.js's, from a server).
 * @typedef {object} Volume
 * @property {number} width Blocks along x.
 * @property {number} height Blocks along y.
 * @property {number} depth Blocks along z.
 * @property {number} stride Nodes a block spans along each axis.
 * @property {number} max The largest |v| anywhere, m/s: a byte of 255.
 * @property {number} clip The value its colour scale reaches at gain 1.
 * @property {Uint8Array} values round(255 √(|v| / max)), x fastest, then y, then z.
 */

/**
 * The model under a section (view::Underlay), sent with the first frame that shows its plane
 * and position after one that didn't: the page keeps the last few, by `key`.
 * @typedef {object} Underlay
 * @property {string} key `${plane} ${index}`.
 * @property {number} width
 * @property {number} height
 * @property {Float32Array} shade 1 over the slowest rock, darker over faster rock and in the
 *   absorbing layers (snapshot.rs).
 * @property {Float32Array} vp m/s.
 * @property {Float32Array | null} vs m/s (null from a server that doesn't send it).
 * @property {Float32Array | null} rho kg/m³ (likewise).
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
 *   | "stopInversion" | "resumeInversion" | "inversionView" | "modelNpy" | "attach" | "delete"} type
 *   `open` {files: [name, Uint8Array][], replace}: the visitor's model files (worker.js only);
 *   `load` {toml, name}; `run` {id, until} and `pause` {id}, answered by a `state` carrying
 *   the id; `until`, a step to pause at, is for the page's tests (?debug's `pauseAt`) and
 *   worker.js's alone: remote.js runs on. remote.js stamps each `run` and `pause` as it is
 *   posted with the run there is and the ticket of what the page shows, `load`, which every
 *   load, attach, the delete of the run shown and the solver's end renew (an inversion,
 *   which runs beside the run, doesn't): one
 *   pressed before the first Run of a configuration made its run does nothing to what is
 *   shown after; Pause before that Run's start is sent calls it off;
 *   `view` {view: View}; `live` {on}; `npy` {component}; `estimate` {toml, id, kind};
 *   `invert` {start, truth, name}; `stopInversion`, `resumeInversion`; `inversionView`
 *   {view: {parameter, show, plane, index, gain, map}}; `modelNpy` {parameter}; `attach`
 *   {id} and `delete` {id} (a run on the server, results and all; answered by `deleted`)
 *   (remote.js only).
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
 * @property {number} [peak] The largest particle velocity anywhere, m/s, which the page plots
 *   over the run (energy.js); a server's comes with its pictures (`X-Peak`), so none there with
 *   live pictures off.
 * @property {View} [view] The view the values are of.
 * @property {number} [clip] The section's clip, as `section` has it, or the slices' shared one,
 *   or the volume's when it is shown alone.
 * @property {SectionValues | null} section A plane's; none with live pictures off, in 3D, or
 *   from a server that no longer holds the run's wavefield (results only: progress alone).
 * @property {Slices | null} [slices] A "3d" view's, unless it shows |v| alone; none otherwise.
 * @property {Volume | null} [volume] |v| in a "3d" view's volume, when it shows it.
 * @property {Underlay[]} [underlays] The model under each section or slice the frame before
 *   didn't show (none at all after a set-up).
 * @property {Traces | null} gather
 */

/**
 * @typedef {object} FromSolver
 * @property {"ready" | "loaded" | "state" | "frame" | "estimate" | "npy" | "inversion"
 *   | "inversionFrame" | "modelNpy" | "error" | "inversionAttached" | "reconnecting"
 *   | "deleted" | "started" | "sending"} type
 *   `ready` {threads, isolated, server?}; `loaded` {info, id?, toml?, name?, live?, note?}
 *   (`toml`, `name` and `live` for a run attached: `live` false when the server no longer
 *   holds its wavefield, results only, so its frames carry progress alone; from remote.js
 *   `id` null for a configuration planned on the page and not yet a run, its info the
 *   plan's (web/src/planned.rs) with the server's kernels, and `note` what the info list says
 *   of how it is shown: set up on the server to show it, as the page couldn't plan it, or a
 *   plane too large to draw the model under before Run); `started` {id, info} (remote.js
 *   only: the first Run of a configuration has made its run on the server and started it,
 *   with the server's info, whose steps may differ from the plan's); `sending` {file, index,
 *   count} (remote.js only: Run's model files, once they have taken a second, the one on
 *   its way to the server, its number and how many; `file` null once all are there);
 *   `state` {running, done?, id?, forgotten?} (`forgotten`, from remote.js, answers a run of
 *   a run the page set up to show a configuration and never started that the server has
 *   forgotten, or of a run, the page's or one attached, that a restart of the server
 *   interrupted before anyone started it: the page sets it up again, whatever request came
 *   after it, and runs it if Run is still the latest);
 *   `frame` (Frame); `estimate` {id, memory | error}; `npy` {component, bytes};
 *   `inversion` {status, running, id?, cleared?}; `inversionFrame` {section: {width, height,
 *   bitmap} | null, clip, low, note?}; `modelNpy` {parameter, bytes}; `error` {during,
 *   message, fatal?} (`during` "start" from remote.js: the server refused to make or start
 *   the run Run asked for, which is forgotten); `inversionAttached`, `reconnecting` and
 *   `deleted` {id} (remote.js only).
 */

/**
 * What worker.js and remote.js both are to the page.
 * @typedef {object} Solver
 * @property {(message: ToSolver, transfer?: Transferable[]) => void} postMessage
 * @property {((event: { data: FromSolver | Frame }) => void) | null} onmessage
 * @property {((event: ErrorEvent | Event) => void) | null} onerror
 * @property {() => void} terminate
 * @property {() => boolean} [leave] remote.js only, called on `pagehide`, at once (it must
 *   send before the page goes): calls off a Run whose start isn't sent yet, and has the server
 *   forget what the page made and never started (a run Run made, or one set up to show a
 *   configuration the page couldn't plan: POST …/forget with fetch's keepalive), and only
 *   that, and lets it go; whether it let anything go, so that a page brought back from the
 *   back-forward cache sets its configuration up again.
 */

export {};
