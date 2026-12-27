# Notes on the web page's forms, editor and links, the Plan tab, and runs planned on the page

Decisions and lessons the code doesn't show, newest first, moved here from AGENTS.md on
2026-12-27 as they stood. A note is cited by its title, in this file or another
(`grep -rn '\*\*<title>' docs/notes` finds it). Add a note where its area's are, newest first.

- **The model before Run is planned on the page** (`web/src/planned.rs`, lib.rs's
  `Planned`, config.js's `planned()`; B3, 2026-12-23). A run's info, the model under a
  plane and its traces before the first step, made from the configuration, its plan and the
  model files the page holds, without building the model or a solver: what a page a run
  server serves needs to show a configuration with nothing set up there. What the code
  doesn't show: (1) **It repeats the set-up, and native tests hold it there bit for bit.**
  What binds it: `View::underlay` (a plane's nodes row by row from the top, across and down
  as `Snapshot::nodes` lays them out); the shade a section has, `snapshot`'s `FASTER_DARKER`
  and `LAYER_SHADE` over the absorbing layers' nodes (`cpml::layer_widths`);
  `Model::fill_sphere`, asked whether a sphere holds a node of a model one node in size
  with the centre moved by the node's place, the same distance to the bit (a row's nodes in
  a sphere are one run, found by bisection); how `Model::from_files` reads model files (the
  whole grid or a section the same at every y, float32 or float64, an `.npy` header of any
  version) and the order it checks a model in, with its words (layers or files; vp, vs,
  each node's quality factors, ρ; the spheres' radii and quality factors; then
  `Model::validate`'s first unphysical node, x fastest); and `RunInfo`, a struct literal
  there, so that a field added to it fails to compile until it is planned. A layered
  model's values come from a column, `Model::from_files` on a grid of 1 × 1 × nz with the
  spheres taken out: no change to model.rs. When any of these changes, `planned::tests`
  fails in `just unit`: every example and fixture of the page's tests, Marmousi2 where
  `just marmousi2` has made its files (seven distinct grids, boundaries and models; the
  `long-offset-1km*` examples name files it doesn't make), cases made to trip it (spheres
  through nodes, nested, off the grid, holding none; files of each shape, kind and header;
  a section's nodes a sphere covers in a depth's first rows and not after), each plane
  against a set-up's `View` (every node along an axis up to 64, else a spread with the
  layers' edges), the traces byte for byte, each refusal in `Simulation::with_files`'s
  words, and seeded fuzzes of 60 layered models and 60 from files, with spheres. (2) **The
  info is the plan's in places.** `memory_bytes` and `memory` are the plan's run's (in 64
  bits: the page's WebAssembly is 32-bit), as a server's set-up records them, and what only
  a set-up knows is absent, not guessed: `kernels`, `setup_seconds`, `subnormals`,
  `device`, a speed, `slabs`. Where spheres hide a layer or another sphere, or an elastic
  sphere's speeds aren't single-precision numbers, the time step and what follows from it
  (`dt`, `dt_stable`, `steps`, `duration`, `samples`, `sample_interval`,
  `first_sample_time`, the memory), `slowest_wave`, `points_per_wavelength`, `band` and the
  warnings are the plan's, as the Plan tab shows them, until Run: the plan counts every
  layer and sphere, those hidden too, and `Model::extremes_in` takes an elastic sphere's vp
  and vs as written where the model holds them in single precision (it narrows layers' and
  lossy spheres'), so a sphere's vs of 1406.7933650702596 is the plan's slowest wave where
  a set-up's is 1406.7933349609375, and `dt` differs in its last bits. The tests name these
  fields as the only ones that may differ, and hold the examples' and fixtures' info whole.
  At Run remote.js's `started` brings the server's info, which app.js shows and takes its
  step total from (`web/e2e/server.test.mjs` runs case b: 65 steps planned, 34 run).
  (3) **What it leaves to the set-up**: a layered model with spheres whose layers alone are
  unphysical. Whether the spheres hide every such node, and which node a set-up would name
  first, only the model built whole can say, so `Planned::new` refuses it as
  `ServerDecides` (words that begin "the server decides: " in WebAssembly; `planned()`'s
  error carries `fallback: "spheres"`); without spheres the column's first bad node is the
  model's, refused in the set-up's words. A model whose files are too large for the page's
  WebAssembly is `fallback: "large"`; a configuration without model files that traps (a
  billion receivers) is refused in the trap's words, as `plan()` refuses it, since nothing
  then is the server's to show (it was set up there, and called too large for its files).
  For either remote.js sets the run up on the server, paused, to show it,
  the one exception to nothing there before Run (the note "The page's runs on the server").
  `planned.rs` fuzzed with 1,200 layered configurations, an unphysical layer one time in
  eight, under the design prototype's harness (not in the repository): no refusal by the
  page alone, none in other words, 265 left to the set-up (which refused 263). (4) **No copy of the files**: `Planned` keeps where each
  file's values start, their kind and the file's length, and `ModelFiles` a number new with
  it and with each file added; `underlay` refuses other files, and config.js makes it again
  when `held()` holds others or after a trap started the WebAssembly afresh. (5) **A plane of
  more than 2^24 nodes (4096 × 4096) has no model under it** (`MOST_NODES`): its four
  arrays would take over 256 MiB at once. app.js's draw path draws a frame with no
  underlay for its plane (no shade, no model, no interfaces): remote.js sends such a plane's
  zero section without one, and the info list says the model under it is drawn once Run
  sets the run up, and, where there are absorbing layers, their band too: the key, drawn
  from the info, still names it ("darker band: absorbing layers", lighter in some maps)
  where the missing shade draws none. (6) **One plan**: `plan()` and
  `planned()` share the last plan of the same text and held files, so the page plans a
  configuration once, and `Planned` takes it as it is; the model is checked before the
  plan, as `Simulation::with_files` does. (7) **Costs**, in WebAssembly under Node on one
  thread of a cloud core, medians of five: the survey and the info 0.6 ms for loh3 and for
  `explosion.toml` (the largest example with spheres), 0.5 ms for a layered 301 × 301 × 201
  grid, 11 ms for Marmousi2 whole from its files with a sphere of 1.6 km, 125 ms for
  1001 × 1001 × 501 nodes with two spheres (a run of 39 GiB); a plane through the middle
  0.2–2.5 ms for those but the last, 11–24 ms there, the heap growing by a plane's four
  arrays (31 MiB for its xy plane). The plan, which the page made before, takes 0.5–2 ms
  but for a band's first optimised coefficients, about half a second. **A section's
  background counts as read at a depth only after a row without spheres**: counted from a
  row a sphere reached, a bad node the sphere covered there and showed further on was
  passed over, and reading every row a sphere reached took Marmousi2 with its sphere
  225 ms. (8) **The survey goes in pieces on the page's thread** (`Planning`, config.js's
  `planned()`, which is async): it reads every node of a whole grid's files, 0.8 s for
  301 × 301 × 301 nodes in Chromium and 4.3 s with the CPU slowed four times, one task
  that held the page. Now a depth at a time until 30 ms have gone (`PIECE_MS`), a turn of
  the page's between (a `MessageChannel`'s message: a nested timer waits 4 ms more), so the
  longest the page waits is 33 ms, 48 ms slowed, for 4% more time in all; a newer load
  gives an older survey up between pieces (remote.js's `abandoned`), and the same text and
  files are surveyed once (`lastSurvey`, by name and bytes, whatever instance holds them:
  shown again or made again after a trap, 0.2 ms). What a survey carries from one depth to
  the next is `Planning`'s (the extremes so far, the spheres taken), and the native tests
  plan every configuration they plan whole a depth or three at a time too, the ranges to
  the bit, the info and the refusals the same (`in_pieces`). The plan that `plan()` makes
  of such files, which the page made before B3 too, is still one task.

- **The FWI tab offers every misfit a run takes** (M7, after main's misfits against cycle
  skipping, 2026-12-18; the `web-app` skill, "FWI"). Main added `envelope`, `wasserstein`
  and `awi` to `MisfitKind` (the note "Misfits against cycle skipping"), and the long-offset
  examples write them in their first stages, but the Misfit select and each stage card's
  offered L2, time shifts and phase alone: a select given a value none of its options has
  shows nothing (`selectedIndex` -1) and says nothing, so `long-offset-1km-awi.toml`'s first
  stage read as a blank select. Both now offer the six as config.rs names them, "Envelope",
  "Wasserstein" and "Matching filter" (`awi`, after its Wiener filters), and the Misfit
  field's help says what each compares, after whom, that AWI's longest lag is `max_shift`,
  a quarter of the record by default, which the form leaves in the TOML, and that on the
  long-offset Marmousi2 survey none of the three beat L2. **When `MisfitKind` gains a kind,
  both selects in index.html (`#fwi-misfit`, `#fwi-stage-card`) and form.test.mjs's
  `MISFITS` must follow**: nothing ties them to config.rs. The browser's inversion runs each
  on sphere-inversion (two iterations, about 10 s each; the misfit 58.5 and 18.9% of the
  start's with the envelopes, 64.9 and 41.3% with W₂, 92.4 and 79.7% with AWI, L2's 53.1
  and 21.1%). "Matching filter" is 101.4 px in 14 px DejaVu Sans, where the Misfit select
  shows 112 (its width inside the border less 36 px; 114 from its outer width, as the notes
  below count it), at 320, 360, 412 and 1280 px with a mouse and under a finger, and 86.9
  px at a stage card's 12 px, where its select shows 228 px or more; with WCAG 1.4.12's
  spacing 128.8, the Misfit select's column growing to 129 (`max-content`), and 110.4 in a
  card.

- **A link opens at once on a run server's page, unless the page can't plan it** (M7, the
  form's review, 2026-12-18, and B3's, 2026-12-23; the `web-app` skill, "The editor"). A link's configuration was set up as soon as the page
  opened it, as an opened file is; on a page `vibe-rations serve` serves, that set the run
  up on the server with no click: a link of 1.49 KB for a 301 × 301 × 201 grid took the
  server from 7 to 795 MiB as the page loaded, held until the page was left. Whoever sends a
  link chooses its size, not whoever opens it, the default address (127.0.0.1:8088) is
  easily guessed, and the server's memory is shared: short of it, a set-up first lets other
  runs' finished wavefields go (`evict`), then refuses theirs (507). So there
  (`openShared` while `state.compute` is "server") the link's text is put in the editor and
  listed under "Yours" as before, and waits for Apply as an edit does, the Apply bar saying
  "From a link, not set up yet" (`state.linkWaits`, `markEdited`); opened as the page's
  first, nothing is set up until then, and pasted over a run, the run stays. In the browser
  the visitor's own memory is at stake, under the page's own limit, so a link is still set
  up at once. Copy link says so on a server's page. The words are 170.5 px in 13 px DejaVu
  Sans, two lines at most in the bar at 320, 360 and 1280 px (the sidebar), one at 412, as
  "Edited, not applied yet" is. **Since B3 (2026-12-23) the reason is gone, the wait not**:
  Apply plans the link's configuration on the page and nothing reaches the server until Run
  (the note "The page's runs on the server"), so what a link costs is the visitor's own page,
  a plan and a plane at most 4096 × 4096 nodes. **So a link opens at once there too**
  (2026-12-23, the owner's decision), planned on the page and nothing on the server before
  Run, **except one the page can't plan** (`planned()`'s `fallback`: model files too large
  for its WebAssembly, layers unphysical under spheres), which the server would set up,
  paused, to show it, and which still waits for Apply. `openShared` puts the text in the
  editor without setting it up, plans it (`serverDecides`), then sets it up if the page can
  plan it and nothing has taken its place meanwhile (a ticket of `exampleLoads`, the
  editor's text); the plan and its survey are the next `planned()`'s, so the check costs
  nothing more. The Apply bar is hidden while it plans (`state.linkPlanning`), else it
  flashed "From a link" for every link. Any other refusal (a missing model file, a model no
  rock could be) is the set-up's to say, as in the browser. Copy link's words: "opened on
  this run server, Run sets it up there" (they said "it waits for Apply, and Run sets it up
  there", and before B3 "set up there once Apply is pressed"). `editor.test.mjs` holds both:
  a link opened with nothing asked of the server before Run, and runs.test's `hidden`
  waiting with "From a link, not set up yet" until Apply sets it up there, paused.

- **A configuration's error is said at its place, under the editor** (M7, the editor,
  2026-12-18; the `web-app` skill, "The editor"). (1) **The place as the editor counts it**
  (settings.rs's `config_error` and `place`, lib.rs's `configError`): toml gives a span of
  bytes for its own parse errors and for what `Config`'s reading refuses, an unknown key
  (`deny_unknown_fields`) at the key, a wrong type at the value, a missing key at its
  table's header; errors found after the reading (a receivers' line of no receivers) have
  none, and are said without Show, as is a table missing from the root, whose span is empty
  at the start of the text: "Line 1, column 1" named a comment line in every example, and
  Show went there, where nothing is wrong. It is the first mistake the reading meets, not
  the first in the text: toml parses the whole text before it reads any of it, and reads a
  table's keys and the root's tables in an order of its own, not the text's (an unknown key
  on line 22 was said after a wrong type on line 23, `[boundary]` on line 33 before
  `[time]` on line 22), so the README doesn't say "first". The line and column count
  characters (scalar values) from 1; `from` and `to` count UTF-16 code units, as HTML's
  selection APIs count in the code units of a textarea's API value, which has its newlines
  normalised (the HTML Living Standard, 4.10.11 and 4.10.20; Infra's "normalize newlines"),
  so a CRLF (TOML v1.0.0's other newline) or a lone CR is one break of one unit. toml's own
  message isn't reused: it counts lines by LF alone and falls back to bytes for a column at
  a multi-byte character. Tested over every example with LF and CRLF, each place against
  toml's own line and column (at an ASCII place, with LF, where they agree) and selecting
  what it names in the textarea's value. (2) **Said once typing has rested a second**
  (editor.js's `REST`): the line is a polite status (`role="status"`, WCAG 4.1.3), heard
  each time it changes, and a typist pauses for the form's 300 ms mid-word; a text that
  reads clears it at once, and a text put there whole (an example, a file, a form's edit) is
  said at once. Nothing but Show touches the selection, so the caret never jumps; the editor
  is `aria-invalid` and described by the line while it says something (WCAG 3.3.1). One more
  read of the text a pause: under 0.1 ms for every example in Node's WebAssembly. A failure
  of the reading itself is said as the reason (config.js's `configError`), so the form and
  the plan still follow the text. (3) **Show** finds the place again in the text as it is,
  selects it with the focus, and scrolls the editor to it: Chromium doesn't scroll a
  textarea to a selection set from a script, and lines wrap on a phone, so `depthOf`
  measures the place on a hidden copy of the text wrapped as the editor wraps it. (4) The
  form's line at the top says the same reason (config.js's `placed`), where it quoted toml's
  lines, run together. "Show" is 37.8 px in 14 px DejaVu Sans, on a button as wide as its
  word; the reason wraps; at 320, 360, 412 and 1280 px nothing runs past its box; the line's
  colour is 5.05:1 light and 7.38:1 dark.

- **Copy link puts the configuration in the page's address** (M7, the editor, 2026-12-18;
  the `web-app` skill, "The editor"). (1) **The format** (share.js): the text's UTF-8,
  raw DEFLATE (RFC 1951) from the browser's `CompressionStream("deflate-raw")` (the WHATWG
  Compression Standard), base64url without padding (RFC 4648, sections 5 and 3.2), after
  `#config=`; no library, and the hash never goes to a server with a request. Another key
  would be another format. The 2D explosion's 2185 characters are 1540 in a link (1548 with
  `#config=`), and the examples' 1505 to 2734 are 1015 to 1922, so a whole link is 1.0 to
  2.0 KB (Chromium's DEFLATE; editor.test.mjs's 1603 for 2213 is its edited text's hash).
  (2) **A
  bound of 1 MiB of UTF-8, and the reading stops there**: the largest example is 2.9 KiB,
  but a DEFLATE stream expands up to 1032 times (a 258-byte match from two one-bit codes),
  and the standard decompresses a whole chunk before the reader sees any of it, so share.js
  feeds the decompressor 1 KiB at a time, each write waiting for the reader (the transform's
  backpressure): a bomb of 64 MiB in 65 KB is refused after 1.06 MB read (share.test.mjs
  counts what the decompressor gives, and what it is given: Node's inflates only as it is
  read, so a payload written whole there gives no more, where in Chromium the same bomb took
  39–49 ms to refuse against 6–9 sliced; checked 2026-12-18, when a write of the whole
  passed every test). Copy link refuses a text over the bound, which no page
  would open. A link that isn't base64url, doesn't decompress (cut short; bytes after the
  last block, which Chromium refuses as the standard says and Node's DecompressionStream
  doesn't, so only editor.test.mjs checks it), isn't UTF-8 or is empty is refused in words.
  (3) **Opened as a file is**: under "Yours" as `shared.toml` (`openConfiguration`), its
  model files the visitor's to open (a link can't carry them, and Copy link says so, naming
  them); on a run server's page too, unless the page can't plan it, which waits for Apply
  (the note above, "A link opens at once on a run server's page, unless the page can't plan
  it"). The refusal is said again once the example set up in its place is (`state.notice`), as
  that set-up clears the error box. (4) **The address keeps the link until another
  configuration takes its place** (an example chosen, a `.toml` opened, a server's run
  attached: `forgetLink`), so a reload opens it again and an edit after copying leaves the
  link as copied (the line saying it was copied goes: `followText`); `history.replaceState`,
  so nothing is reloaded or added to the history, and a link pasted over the page's own
  address (a `hashchange`, no reload) is opened too, while the page starts as well (the
  first set-up opens the latest: opened at once, it reached for a solver not yet there).
  The query is kept (`?threads=`,
  `?example=`, which the hash overrides). (5) `util.copy` now says whether it copied, so the
  line says "Copied" or that the link below is selected.

- **The FWI tab's stages are cards, put in first** (M7, the FWI form, 2026-12-18; the
  `web-app` skill, "FWI"). (1) **Add a lower stage puts one before the first**, below half
  its corner (or half the sources' dominant frequency, `settings`'s `source_frequency`,
  `Measure::source_frequency`, before the traces as recorded), with its iterations:
  frequency continuation goes from low to high, so a stage appended after an as-recorded
  last one would be one the visitor must reorder by hand. Half the corner after the sphere
  study, whose "L2 below 6 Hz (3), then all (3)" halved the 12 Hz Ricker (the research
  log). On none, it writes two, the low-passed one and the traces as recorded, each with
  the inversion's iterations, which go: `InversionConfig::stages` refuses `iterations`
  beside stages. Taking out the last stage writes its iterations back, so the inversion
  runs as many on the traces as recorded. (2) **`settings::edit`'s `insert`**
  (`{path: "inversion.stage.N", insert: {...}}`, `ArrayOfTables::insert`): the new table
  has no position, so toml_edit writes it after the table it meets before it, the entry
  before (its mutes included) or the parent, and the entries from N on keep their own
  mutes and comments; taking it out again gives the text back character for character
  (`puts_in_and_takes_out_inversion_stages`, every example). A stage's keys in the
  README's order (`KEY_ORDER`: `max_frequency`, `misfit`, `iterations`). (3) **Mutes stay
  in the TOML**: a card says how many its stage has, and they go with it; the form edits
  none, as a mute's nine keys are a study's, not a form's. (4) **The iterations field steps
  aside** while there are stages (hidden, where it was disabled with a title), and the
  total is said under the cards, as the inversion counts its iterations over every stage
  ("iteration 2 of 2, stage 2 of 2"). The cards' controls are 12 px, as a snapshot's:
  "as recorded" is 70.8 of the 88 px shown at 320 px (82.5 at 14 px), and every part fits
  at 320, 360, 412 and 1280 px with three stages.

- **The FWI form holds the rest of `[inversion]`** (M7, the FWI form, 2026-12-18; the
  `web-app` skill, "FWI"). (1) **Rebuilt, replayed or by machine**: `reconstruct` left out
  is "By machine", with a line under it saying what that is, rebuilt where the inversion
  runs alone on a CPU, as the page's do (`InversionView` steps on `Compute::Cpu` alone, in
  the browser and on a run server), so the memory line shows the same with "By machine" as
  with "Rebuilt" (form.test.mjs checks it). Where the model attenuates the gradients replay
  checkpoints whatever the machine (`Inversion::strategy`), so the line says that instead
  (form.js's `sayByMachine`, from `settings`'s `model.attenuates`; fixed 2026-12-19: it
  said rebuilt), and Rebuilt is refused. (2) **A step factor emptied goes from the TOML,
  and `[inversion.scale]` with the last that isn't 1** (form.js's `editScale`): an empty
  table says nothing. A new one lands after `[inversion]`'s keys and tables, before the
  next root table (a table `set` makes below the root has no position of its own, and
  toml_edit writes it after the table before it), in
  every example (settings.rs's
  `edits_the_inversions_depths_wavefields_receivers_and_factors`). (3) **The receivers'
  runs show only with the illumination divided by**, as the floor: the receivers' side
  multiplies the sources' (`illuminate_from_receivers` does nothing without a water level).
  What a run refuses, a factor of 0, a `fixed_below` above `fixed_above`, receivers' runs
  beside `hessian_probes`, is written as typed, and Invert or Gradient stops at once saying
  why ("The inversion stopped: [inversion.scale] vs must be positive, not 0",
  `check_settings`), as `invert` does: no guard of the form's to drift from it. The FWI
  tab's memory line says nothing of it before (fixed 2026-12-18: this note said it did):
  `memory::estimate_synthetic_inversion` doesn't check `[inversion]`'s settings. (4)
  sphere-inversion's absorbing layers begin at 170 m, so a `fixed_below` there or deeper
  frees as many unknowns as none; the test holds it at 120 m (3840 of 7680). Measured with
  every part open and every help shown at 320, 360, 412 and 1280 px over five examples:
  "By machine" is 82.5 of the select's 114 px shown, and nothing runs past its box.

- **The FWI tab's fields speak plainly** (M7, the FWI form, 2026-12-18; the `web-app` skill,
  "A field's help"). (1) **Every field is named in words with its ⓘ help** (help.js, as the
  Settings tab's), the help from config.rs's doc comments, the README and these notes:
  "L-BFGS pairs" is "Steps remembered", "First step" and "Largest step" "First step's largest
  change" and "Any step's largest change", the water level "Illumination floor" (its help
  says the term), `fixed_above` "Held fixed above (m)", and each bound names its parameter,
  end and unit ("vs to (m/s)"), where a second "to" said nothing. (2) **The Settings tab's
  layout** (`.line`, `.group`, `.check` in `#fwi-fields`, which the form disables with its
  own), and the rarer fields folded in three `<details>` (Steps; Weights and illumination;
  Where the model may change), as the bounds were, so Gradient and Invert stay near the
  top of the tab; the true model is a field of its own, always shown (its `<details>` was
  open by default). (3) **The floor shows only where the gradient is divided by the
  illumination**: `Inversion::new` takes `water_level` only then. (4) The misfit's select
  is a `.line.wide` (114 px shown at every width): "L2 waveform" is 90.7 px in DejaVu Sans
  at the field's 14 px ("Matching filter", since, 101.4: the note "The FWI tab offers every
  misfit a run takes"). Measured with every part open and every help shown, at 320, 360, 412
  and 1280 px over five examples: nothing runs past its box.

- **The Settings form reaches what the configuration holds** (M7, its sections, 2026-12-17;
  the `web-app` skill, "Settings sections"). (1) **A source's mechanism is picked, not
  typed** (`settings::edit`'s `{path: "source.N", mechanism}`, `set_mechanism` and
  `mechanism_as`; form.js's `showMechanism`): the one chosen is written in place of the one
  there (else before the wavelet), and the others go, as a run takes exactly one
  (`SourceConfig::mechanism`); the comments on the old one's line and above it go with it,
  since they describe it, and the blank lines above it stay. The size carries over: an
  explosion's, a force's or a tensor's largest component, a fault's $M_0$. Where the new one
  can say the same source it does (an explosion or a fault as its moment tensor, an
  isotropic tensor as an explosion), else a force down, or a vertical strike-slip fault
  along $x$ (strike 0, dip 90, rake 0: $M_{xy}$ alone, LOH.1's). A fault's tensor is rounded
  to its largest component's seven figures: `source::double_couple`'s sines and cosines left
  0.005 beside $8.7\times10^{13}$ (cos 90° is $6\times10^{-17}$), which reads as a value
  someone set, single precision keeps about seven, and seven fit the field (two columns of
  the six, 104 px each at 320 px; "-8.660254e13" is 100.5 in DejaVu Sans, three columns
  showed "-8.6602"). **A force is its three components**, not a direction and a size: the
  configuration writes three, so a read and an edit are exact, and a direction would need
  angles and a convention config.rs doesn't have. **Sizes are named with their units, which
  the wavelet sets** (`SIZES`): a Ricker peaks at 1, so its sizes are peak moment rates
  (N·m/s) or forces (N); a Gaussian has unit area, so they are final moments (N·m) or
  impulses (N·s); in 2D, per metre of the line source; the ⓘ's name follows
  (`renameHelp`). A number outside $10^{-4}$ to $10^{6}$ is written in exponent form, in the
  TOML and the field (`float`, Rust's `{:e}`, the shortest that reads back and valid TOML),
  so a size reads "1e10", not "10000000000.0", and one too long for its field ends in "…"
  rather than looking shorter. (2) **The receivers' lines and points are cards** as the
  layers are (`#receiver-lines`, `#receiver-points`, `LINE_COLUMNS`, `POINT_COLUMNS`): a
  line's ends a row each and its count under them, so the cards keep the order the fields
  are reached in. A new `[[receivers.line]]` or `[[receivers.point]]` goes after those there,
  before the table that followed them, from, to and count in that order (`KEY_ORDER`). Add a
  line puts one along $x$ on the surface, one receiver per node between the side layers, as
  the examples' lines are (without a free surface, on the first node under the layer at the
  top); it may repeat the example's own, which is still the likeliest start. In an
  inversion it keeps half the stencil's nodes from the layers (form.js's `clear`; fixed
  2026-12-18), as sphere-inversion's and Marmousi2's lines do: up to them, sphere-inversion's
  new line had 6 of its 20 receivers reading velocities the layers damp, and `invert` warned
  that the gradient was approximate. The last line
  or point can't be removed (a run without receivers records no traces), and a count that
  isn't a whole number from 1 is refused in the field, as `positions` would refuse the
  configuration and the form could no longer read it. (3) **A section an edit adds goes
  where the examples have theirs** (`SECTION_ORDER`, `section_position`): after the last
  table of the sections before it, so a first `[[snapshot]]` lands before `[output]` and
  `[inversion]`, and the 2D switch's `[scheme]` after `[time]`. toml_edit writes tables by
  their document positions, a tie in the order it meets them, and meets a new key last; a
  table without a position takes the one before it, so before this every new section went
  to the end, after `[inversion]` and its stages. (4) **The snapshots are cards** (form.js's
  `fillSnapshots`, from index.html's `<template id="snapshot-card">`, kept in place while
  there are as many, like `fillRows`): field and plane are selects, `at` is named for the
  axis along the plane's normal ("at y (m)") and hidden for a volume, the clip for the
  field's unit (m/s or Pa). A volume is written as `.npy` alone (snapshot.rs skips its PNG),
  so choosing one writes `formats = ["npy"]` when it lacks npy, and its PNG box is disabled;
  the last format, an interval or clip that isn't positive, are refused in the field (set-up
  would refuse them: `Simulation`'s layout). The page writes no snapshots, a run server's runs
  and `vibe-rations run` do; the page only opens an example on its first. Add a snapshot is
  a $v_z$ section on the $x$–$z$ plane through the first source, ten over the run. A key the
  form adds to a table that has others goes at its end, in the order edited. (5) **The
  side layers' plain damping (`pml_sponge`) and `surface_slope` show only with a free
  surface**, as config.rs gives them meaning only there; hidden, what the TOML holds stays.
  Their help is the README's and the notes' numbers (LOH.1's 4.1 to 14.0%, Lamb's 3.3–3.8%
  to 1.3–2.3%), so it says when to set the damping to 0 and why the slope is off. The
  damping's name is "Side layers' damping", not "sponge": config.rs's "plain damping".
  **Interfaces** (`[model] interfaces`) is a select under the layers, hidden for a model
  from files; set, it writes a `[model]` table before the first `[[model.layer]]`, where
  toml_edit puts a new parent of an array of tables. **Results in** (`[output] dir`) is a
  text field; emptied, its key goes and the field shows the default, "out" (an edit with
  `null`), rather than an empty path being written. It is what `run`, `gradient` and `invert` write into, not a run
  server's (its runs keep their results with them), and the Plan tab's Results in, given,
  takes its place as `--out`. (6) **The layers' and spheres' quality factors are two more
  columns** (form.js's `qualities`), empty where nothing is lost that way, which removes
  the key: qs's placeholder is ∞, qp's the $Q_p$ an empty qp runs at, $\tfrac34
  (v_p/v_s)^2 Q_s$ (model.rs's `losses`), which is also the most a qp may be, so it is cut
  to a whole number, not rounded (67.7 or 68 for 67.66 would be refused if typed). A quality
  factor under 5 or a qp past that is not refused in the field: the plan says why in the
  memory line, in the model's words. JSON has no infinity, so `qs = inf` reads as empty,
  which means the same for qs (a qp of inf beside a finite qs is refused anyway); a model
  whose quality factors are all inf still attenuates (`ModelConfig::attenuates`), so its
  gradients replay checkpoints and Rebuilt is refused while the form shows nothing lost:
  rare, left. Add a layer and Add
  a sphere copy the quality factors of the layer they start from. Nine numbers in a row gave
  a sphere's each under 64 px in a fieldset of 441, so spheres, and layers with them, are
  cards up to 600 px. **`[attenuation]` is a fieldset of its own, shown where the model
  attenuates alone**, as config.rs gives it no meaning otherwise (hidden, what it holds
  stays): the mechanisms a select of 1 to 5, the band both ends or neither (one alone waits
  for the other, as an inversion's range does), the reference frequency removed when
  emptied (`data-optional`). **Its defaults are said in numbers**, as placeholders and in a
  line under the fields: settings.rs's `attenuation_defaults` repeats the rule of
  `simulation::mechanisms`, which isn't public (the two decades up to the sources' highest
  frequency, 2.5 times a wavelet's; the speeds at their dominant frequency), and
  `the_attenuations_defaults_are_a_runs` checks it against the plan's in every example with
  layers. **The FWI tab inverts such a model as `invert` does**, its quality factors held
  (the note "Gradients and the Hessian with attenuation"): its gradients replay checkpoints
  whatever the machine (`Inversion::strategy`), which the memory line counts, and Rebuilt
  is refused, in that line and when Gradient or Invert starts (`attenuation::not_rebuilt`'s
  words); the layers' help says so. **The true model doesn't follow the start's edits**,
  so the test puts it back after giving the layer a $Q$ (The start with a sphere). Its
  sphere loses as the rock at its centre does (`default_truth`, fixed 2026-12-19): one that
  lost nothing differed in a way no step of $v_p$, $v_s$ or $\rho$ makes. That rock is one
  of the start's spheres where one holds the centre (fixed 2026-12-20): Add a sphere puts
  one in the middle, where the true one often sits, and given the layer's speeds and $Q$
  the true sphere differed from the start inside it in $Q$ alone (sphere-inversion, a
  sphere added at $Q_s = 25$ in a layer at 40: both 2640 m/s). Where the true sphere
  reaches past what holds its centre, into another layer or out of a sphere, it still
  differs there in $Q$ as in speed. By hand, two
  iterations on the 2D explosion with $Q_s = 30$, $Q_p = 60$ took the misfit to 64.8% and
  49.3% in 5.6 s (the true model left elastic, to 29% and 12.7%, fitting a loss with
  speeds), and on sphere-inversion with $Q_s = 40$, $Q_p = 80$ to 59.9% and 21% in 13 s
  (elastic: 53.1% and 21.1% in about 10 s), its memory 89 MiB.

- **The Settings form speaks plainly** (M7, the form's half, 2026-12-17; the `web-app`
  skill, "A field's help"). (1) **Every field has a name in words and an ⓘ help**
  (`web/www/help.js`): the WAI-ARIA APG's disclosure pattern, a real `<button>` (Enter and
  Space need no handler) with `aria-expanded` and `aria-controls`, named "About <the field's
  name>", showing a `<p class="help">` under the field; the field's inputs, selects and
  textareas are described by it (`aria-describedby`), shown or not, and a table as a whole,
  not each cell, which would repeat it at every one. Closed at first and not remembered:
  kept open, the helps push the controls apart. It stays enabled while the form is disabled
  (a configuration that doesn't read): what a field is for may be why. Its "i" is drawn in a
  ring, as CI's DejaVu Sans has no U+24D8. **The sentences are the configuration's
  documentation in other words** (config.rs's doc comments, the README): nothing ties them
  to the code, so when a default or a limit changes there, its `data-help` in index.html
  must follow. (2) **The Courant fraction's default is said under the field**, the number
  alone in it: "0.85 (default)" measured 96 px in DejaVu Sans (CI's font) and "0.3
  (default)" 87, where the 110 px field shows 81 beside its spin buttons (69 in the 96 px
  field it had), and a placeholder goes once typed over; the sentence also says why that
  default (config.rs's `default_courant`). (3) **The Settings tab's accuracy badge is the
  Plan tab's rule** (`web/www/accuracy.js`, one function both use; words, not colour alone,
  WCAG 1.4.1), from the plan the page already makes of the text as it is edited
  (`state.plan`, through form.js's `planned` hook), so a keystroke asks the WebAssembly for
  nothing more; the plan of the text before, shown while new model files come, is dimmed. A
  grid just under the minimum has two decimals, cut, not rounded, so 3.46 doesn't read as
  the 3.5 it falls short of. (4) **The layers' and spheres' fields are named for their row
  and column** ("Layer 2, vp (m/s)", "Remove layer 2"), set again on every fill, since a row
  kept in place holds the next entry once one above it goes; layers are cards under 440 px
  as spheres were (600 since the quality factors, the note above), so in the sidebar
  always, and each card's names (`::before`) are in the inputs' names (WCAG 2.5.3). (5) **Under a finger (`pointer: coarse`) the Settings and FWI
  tabs' targets are 44 px at least** (WCAG 2.5.5): buttons, selects, fields, the ⓘ, check
  boxes' and radio buttons' labels, summaries and the link; before, a Pixel 7 had 49 under
  it on the Settings tab alone. A fine pointer keeps the sizes it had (the ⓘ 24 px, 2.5.8's
  least). Every label and option was measured in DejaVu Sans at 320, 360, 412 and 1280 px
  against what its box shows (the tightest, "optimised" in the coefficients' select, 69 of
  74 px, as before). `getComputedStyle(control).font` is "" in Chromium for form controls:
  build the font from its parts, or a measurement takes 10 px sans and passes what is cut.
  `web/e2e/form.test.mjs` reads a field's description as Chromium computes it through the
  DevTools protocol (`Accessibility.getPartialAXTree`), as node:test has no Playwright
  `expect`.

- **Import run.json… makes a machine of its own** (M6 B2, 2026-12-10; the `web-app`
  skill). The Plan tab takes the speed a run's `run.json`, `gradient.json` or
  `inversion.json` records as a new profile, `measured` ("Measured (run.json, 4 threads)"),
  **not as the chosen machine's speed recalibrated**: a built-in profile's name and source
  cite the runs its figures came from (README, the research log), so a speed from
  elsewhere under its name would make it mean two things, and a file names no machine
  (nothing in it may: the repository and the answers pasted from it are public), so the
  page can't tell which profile it was; a profile of its own is also how "This browser"
  is timed. It is read as a run server reads its runs' (`machine::Ran::parse`, public for
  this), so the page and `/api/info` take the same from a file, and told apart by fields,
  not by name. Refusals say why in words, each pinned by a test: not JSON (a file cut
  short), no fields, none of the three files', no `mcells_per_second` (a version before
  speeds were recorded, or an inversion stopped before it timed anything), 0 (a run too
  short to time) or less, a speed outside 0.1–10⁵ Mcell/s or an odd order (the stored
  speeds' `believable` rule), no threads, a speed without what it is of, or a 2D run's
  (the note below). One is kept at
  a time, in localStorage as the browser's speeds are (`vibe-rations.imported`), and read
  back through the same checks, so an edited or older record is as good as none. Its
  button is 44 px whatever the pointer (WCAG 2.5.5), a `<button>` opening the hidden file
  input as Open files… does, so Tab reaches it. In Playwright, a file dialog listened for
  just before the key that opens it was missed once beside another test file (a minute's
  wait): listen from before the page loads.

- **The Plan tab plans for the run server on its own machine** (M6 B2, 2026-12-10; the
  `web-app` skill). On a page a run server served, `settings::server_profiles` makes
  profiles of what `GET /api/info` says (`docs/notes/server.md`, "What the server says of its
  machine"): its CPU (`this-server`: threads,
  cores, memory available) and each GPU once (`this-server-gpu-N`; CUDA and OpenCL each list
  an NVIDIA card, so a card is its name, with the drivers that list it), and the page offers
  only the GPU choices those drivers allow, disabled with a title saying why (hidden, the
  choice a saved plan made would vanish unexplained). **A speed is the server's runs of the
  work chosen on that device at the newest's order**, the slowest to the fastest of them:
  the order because speed depends on it (order 4's 220 Mcell/s taken as order 8's would time
  a run 27% short); the extremes, not a mean, so that `estimate_time`'s range holds
  each run measured; **3D runs' only** (`Timed::is_3d`, fixed 2026-12-10), as this browser's
  own are: explosion-2d.toml's 13.2 Mcell/s timed explosion.toml at 28 s on a run server
  where it stepped in 5.2 s (70.7 Mcell/s), its rows too short to keep threads busy, so a
  2D run times nothing and a 2D run's file isn't imported, and a 2D plan is timed by 3D
  speeds as `estimate_time` caps them. Grid size otherwise and threads aren't matched, as
  no profile has them. With no
  gradient finished, a gradient is timed by the device's forward runs (`run.json`'s speed is
  forward runs' whatever the kind, crate::speed), saying so. **With no run on a device the
  speed is a guess**: the nearest built-in profile's (an Apple laptop's on macOS on ARM, the
  dev container's on other ARM, else the workstation's; the consumer GPU's, Apple's for a
  card without doubles), the name says "(not timed)" and the time's notes say what it is
  timed as, in words: a number that looks measured and isn't would be trusted. **The page
  asks `/api/info` again when a run or inversion it follows there stops** (fixed
  2026-12-11; `askServerInfo` in app.js, the latest asked kept): it asked only when it
  planned a configuration, so the Plan tab said "(not timed)" after the server's first run
  until a reload. The server lists a finished run's speed before its status says done, an
  inversion's too (it listed it just after), so the answer to that request has it. Names are
  short (`short_cpu`, `short_gpu`: marks, brands, clock and core counts out, Apple's maker
  kept, ARM's numbers whole) and the machine's words are cut (…) to the select by
  measurement (`plan.js`'s `shown`), not by a count of letters: a select's width runs from
  264 px (a 320 px phone) to 408, and the fonts differ (CI's DejaVu Sans is wider than this
  container's Inter). The tests measure against what a select shows, its width less 36
  px (they took 28, which passed names 1–8 px too wide, fixed 2026-12-11); so measured, the
  consumer GPU's name, "… (GTX 1080 class, 8 GiB)", 275 px in DejaVu Sans, was clipped on a
  phone (268 px shown), and is now "… (GTX 1080, 8 GiB)" (236). Not fixed: a 900–1099 px
  window's select shows 252 px, which three built-in names pass in DejaVu Sans (the Apple
  laptop's 266, the dev container's 262, the Apple laptop's GPU 253); the Plan tab's tests
  open phones and 1280 px, and check the run server's names in 1000 px.

- **The Plan tab plans gradients and inversions on the GPU** (2026-12-09, written for M4 on 2026-12-03). The command
  builder (`web/src/settings.rs`) puts `--gpu`, `--gpu=cuda` or `--gpu=opencl` (`Gpu`, a
  target's `gpu`; a saved `true` reads as `auto`, plan.js reads a saved `ssh-gpu` place as
  SSH with any GPU) on gradient and invert lines as on run lines, and `--cpu` on
  `invert --gpu` when asked; it invents no hosts, so `--worker` is not offered. It falls
  back to the CPU, and says why, where main's code would refuse or not take the GPU: the dev
  container, CUDA on a Mac, a gradient or inversion on a Mac's GPU (no doubles), a gradient
  rebuilt backwards. `memory::Plan::gpu_gradient_bytes` counts what `cuda::gradient`
  allocates; `cuda::Counting` (tests only) counts every device allocation of `cuda::Host`, and
  the gradient's and the inversion's tests check the plan against it byte for byte (an
  inversion holds one shot's gradient at a time). A real card's context, compiled kernels and
  rounding of allocations, and what it reports free, can't be tested here. `estimate_time`
  takes a gradient on the card at 5.0–6.1 of its forward runs' time (`GPU_GRADIENT_RUNS`:
  the log's "Shots spread over workers and machines" and "Inversions on a GPU"), and
  `invert --gpu --cpu` as the shots fall greedily with the CPU 4 times slower
  (`shots::CPU_SLOWER`, now public); its tests contain the log's 5631 s (30 iterations),
  622.8 s and 491.4 s (3 iterations, with `--cpu`) for Marmousi2's central part. A profile
  without `doubles` (`apple-gpu`, the M1 Max's OpenCL figures) times gradients on its CPU.

- **The misfits meet the web page** (merged 2026-11-21). `InversionConfig.iterations` is now
  an `Option` (stages give their own), so ask `InversionConfig::stages()` how many iterations
  run, never the field. `view::InversionView` runs the stages: a later stage's start
  (`Inversion::begin_stage`: its filtered misfits, L-BFGS afresh, the receivers' side
  re-estimated) is a unit of its own (`Stage::Staging`), `Stage::Iterating` counts iterations
  over every stage, and a stage that finds no step ends that stage, not the inversion. The
  page's Gradient asks for `iterations = 0`; with stages that would be refused, so
  `InversionConfig::gradient_only` turns it into the first stage with no iterations (the
  gradient as that stage measures the misfit), in the view and in
  `memory::estimate_synthetic_inversion` alike (the estimate, made first, refused it once). The FWI tab chooses the misfit; stages are written in the TOML, and the
  Iterations field steps aside when there are any.

- **The web page edits, inverts and explains** (2026-11-21). The TOML stays the source of
  truth: the Settings form reads it (`settings::settings`, defaults filled in from `Config`) and
  writes into it (`settings::edit`, `toml_edit`), so comments and layout survive; new keys are
  typed by name (`INTEGER_KEYS`, every whole number `Config` has: `mechanisms = 3.0` doesn't
  read) and new tables follow their siblings (a table without a position follows the one
  before it). A value is replaced where it stands, not inserted again: toml_edit keeps the
  comment lines above a key in the key's decor, and `insert` formats a key it replaces
  afresh, which dropped them (2026-12-17: the Duration field took `loh1.toml`'s two lines
  on the test's 9 s with it; `a_value_set_again_leaves_the_configuration_and_its_comments`
  sets every value of every example). The page loads the single-threaded `pkg/` on its own
  thread for this, whichever solver runs. The FWI tab inverts synthetic data: the
  configuration is the start, a `[model]` block the truth, and `settings::synthetic` writes both
  with one `dt`, `pml_vp_max` and `optimised_for` (`inversion::shared_operator`: the faster
  model's time step and layers, the slower one's band), so the two are sampled alike and the
  downloaded pair, run through `run --shots` and `invert`, gives the page's misfits (checked:
  51.4, 20.7, 14.4, 8.6, 5.5% for `examples/sphere-inversion.toml`, in the browser, on the
  server and on the command line, with its sources snapped from y = 155 m to 160 m, as
  positions were then). `view::InversionView` steps it a unit at a time (a shot of
  observed traces, the start, an iteration) for the worker and for `vibe-rations serve`, where
  an inversion is a run of `kind=inversion` in a thread of its own; its pictures
  (`view::Pictures`) are counted in `memory::estimate_synthetic_inversion`, exactly. Two things
  it turned up: `Simulation::run` read the clock on every step, which panics in WebAssembly, so
  it now does only when reporting; and designing optimised coefficients took about 0.7 s
  (order 12, a band the design must shrink), paid by every run an inversion sets up, so
  `Stencil::optimised` remembers its last eight designs (bit for bit the same; 125 ns). The
  built-in browser's previews come from the main checkout's `.claude/launch.json`, so a
  worktree's build needs an entry there pointing at it (and its `out/`, since a separate
  `CARGO_TARGET_DIR` isn't in the shared volume).

- **Model files in the browser** (`model::Files`). A browser has no files: the worker asks
  `Simulator.modelFiles` what a configuration names, gets those from `web/www/files.js` (the
  visitor's own, kept with the configuration they were opened for, or fetched relative to
  `examples/`, once each; the page's thread has its own for the plan), and hands them over as `ModelFiles`; `Model`, `memory` and `Simulation` read them from
  `Files::Memory` as they would from `Files::Dir` (a plan's extremes a piece at a time,
  `npy::stream_in`, decoding no copy of them: a 32-bit WebAssembly holds the files once; the
  page keeps its plan's `ModelFiles` while the same files are planned, and a bundle is pieces
  it joins with its own arrays, `settings::bundle_pieces`). Sections, (nz, nx), keep the downloads
  small: Marmousi2 at 25 m is 1.2 MB as sections against 47 MB as a 41-node-wide grid.
  Inversions in the browser (`Inverter`, `InversionView`) still take layers and spheres only:
  they read models from a directory, which the page hasn't got.
