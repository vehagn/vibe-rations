// @ts-check
// The messages between the page (app.js) and its solver: worker.js (WebAssembly in a Web
// Worker, its handlers in scheduler.js) or remote.js (`vibe-rations serve`'s solver), which
// answer the same messages. Types only, as JSDoc (decision D10: no TypeScript compiler in the
// build or `just lint`); nothing here runs. tsc reads them where a file says // @ts-check
// (`just web-check`, in CI's web job; web/jsconfig.json): a message remote.js, worker.js or
// scheduler.js sends with a field its type lacks fails there. A new message goes here, in the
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
 * What a solver sends the page: one of the messages below, or a [`Frame`].
 * @typedef {Ready | Loaded | Started | Sending | State | Estimate | Npy | Inversion
 *   | InversionFrame | ModelNpy | SolverError | InversionAttached | Reconnecting | Deleted
 *   | Frame} FromSolver
 */

/**
 * The solver can take messages.
 * @typedef {object} Ready
 * @property {"ready"} type
 * @property {number} threads
 * @property {boolean} isolated Whether the page is cross-origin isolated (threads need it).
 * @property {object} [server] remote.js only: the server's `/api/info`.
 */

/**
 * A configuration set up, planned, or a run attached.
 * @typedef {object} Loaded
 * @property {"loaded"} type
 * @property {object} info The run's (view::RunInfo); from remote.js for a configuration planned
 *   on the page and not yet a run, the plan's (web/src/planned.rs) with the server's kernels.
 * @property {string | null} [id] remote.js only: the run on the server, null for a
 *   configuration planned on the page and not yet a run.
 * @property {string} [toml] A run attached: its configuration.
 * @property {string} [name] A run attached: its name.
 * @property {boolean} [live] A run attached: false when the server no longer holds its
 *   wavefield (results only), so its frames carry progress alone.
 * @property {string} [note] What the info list says of how it is shown: set up on the server
 *   to show it, as the page couldn't plan it, or a plane too large to draw the model under
 *   before Run.
 */

/**
 * remote.js only: the first Run of a configuration has made its run on the server and started
 * it.
 * @typedef {object} Started
 * @property {"started"} type
 * @property {string} id
 * @property {object} info The server's, whose steps may differ from the plan's.
 */

/**
 * remote.js only: Run's model files, once they have taken a second.
 * @typedef {object} Sending
 * @property {"sending"} type
 * @property {string | null} file The one on its way to the server; null once all are there.
 * @property {number} [index] Its number, from 1.
 * @property {number} [count] How many.
 */

/**
 * Whether the run is running; answers a `run` or `pause` by its `id`.
 * @typedef {object} State
 * @property {"state"} type
 * @property {boolean} running
 * @property {boolean} [done]
 * @property {number} [id] The request answered.
 * @property {boolean} [forgotten] From remote.js: a run the page set up to show a
 *   configuration and never started that the server has forgotten, or a run, the page's or one
 *   attached, that a restart of the server interrupted before anyone started it: the page sets
 *   it up again, whatever request came after it, and runs it if Run is still the latest.
 */

/**
 * The memory a configuration needs, or why it can't be planned.
 * @typedef {object} Estimate
 * @property {"estimate"} type
 * @property {number} id The request answered.
 * @property {object} [memory]
 * @property {string} [error]
 */

/**
 * A component's traces as an .npy file.
 * @typedef {object} Npy
 * @property {"npy"} type
 * @property {string} component
 * @property {Uint8Array} bytes
 */

/**
 * An inversion's status.
 * @typedef {object} Inversion
 * @property {"inversion"} type
 * @property {object | null} status
 * @property {boolean} running
 * @property {string} [id] remote.js only: the inversion's run on the server.
 * @property {boolean} [cleared]
 */

/**
 * An inversion's picture, or a note saying why there is none.
 * @typedef {object} InversionFrame
 * @property {"inversionFrame"} type
 * @property {{ width: number, height: number, bitmap: ImageBitmap } | null} section
 * @property {number} [clip]
 * @property {number} [low]
 * @property {string} [note]
 */

/**
 * A parameter of the inversion's model as an .npy file.
 * @typedef {object} ModelNpy
 * @property {"modelNpy"} type
 * @property {string} parameter
 * @property {Uint8Array} bytes
 */

/**
 * What failed, and while doing what.
 * @typedef {object} SolverError
 * @property {"error"} type
 * @property {string} during A message's type, or "init", "run", or from remote.js "start":
 *   the server refused to make or start the run Run asked for, which is forgotten.
 * @property {string} message
 * @property {boolean} [fatal] The solver dropped what it held: the page starts it again.
 */

/**
 * remote.js only: an inversion on the server attached, with its start and truth.
 * @typedef {object} InversionAttached
 * @property {"inversionAttached"} type
 * @property {string} id
 * @property {string} start
 * @property {string} truth
 * @property {string} name
 */

/**
 * remote.js only: the server didn't answer; it is asked again.
 * @typedef {object} Reconnecting
 * @property {"reconnecting"} type
 * @property {string} message
 * @property {number} attempt
 */

/**
 * remote.js only: a run on the server deleted, results and all.
 * @typedef {object} Deleted
 * @property {"deleted"} type
 * @property {string} id
 */

/**
 * What worker.js and remote.js both are to the page.
 * @typedef {object} Solver
 * @property {(message: ToSolver, transfer?: Transferable[]) => void} postMessage
 * @property {((event: { data: FromSolver }) => void) | null} onmessage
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
