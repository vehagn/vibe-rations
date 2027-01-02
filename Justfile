# Recipes run inside the dev container, except `dev`, `in`, `serve`, `release` and the remote
# ones (`remote-up`, `remote-update`, `tunnel`), which run on the host. `web-test` and `web-e2e`
# need Node 22 or later (and Playwright), which the dev container hasn't got: run them where
# those are.
#
# The container engine for `just dev` and `just in`, e.g. ENGINE=podman. Any Compose
# implementation works, e.g. COMPOSE=docker-compose.
engine := env("ENGINE", "docker")
compose := env("COMPOSE", engine + " compose") + " --file .devcontainer/compose.yaml"

[private]
default:
    @just --list

# Starts the dev container (building it if need be) and opens a shell in it. `just dev down`
# stops it, keeping the cargo cache and build directory in their volumes.
[doc("Open a shell in the dev container; `just dev down` stops it")]
[group("dev")]
dev command="up":
    #!/usr/bin/env bash
    set -euo pipefail
    case "{{ command }}" in
      up) {{ compose }} up --detach --build --wait; exec {{ compose }} exec dev zsh ;;
      down) exec {{ compose }} down ;;
      *) echo "just dev [up|down]" >&2; exit 1 ;;
    esac

# Runs a recipe in the dev container from the host, starting the container if need be,
# e.g. `just in test` or `just in run examples/explosion.toml`.
[doc("Run a recipe in the dev container from the host, e.g. `just in ci`")]
[group("dev")]
in +recipe:
    #!/usr/bin/env bash
    set -euo pipefail
    {{ compose }} up --detach --wait >/dev/null 2>&1 || {{ compose }} up --detach --build --wait
    # A terminal only when there is one, so agents and scripts can call this too.
    tty=(); [[ -t 0 && -t 1 ]] || tty=(-T)
    exec {{ compose }} exec "${tty[@]}" dev just {{ recipe }}

# Everything that must pass before a commit: formatting, clippy and all tests.
[group("check")]
ci: lint test

# All tests, optimised: the physics tests run whole simulations (about 20 s). The studies
# (`studies/`) build only where their files hold checks of their own, which run here too.
[group("check")]
test *args:
    cargo test --release --workspace {{ args }}

# Unit tests only: every module's tests (the web crate's too) and the CLI and example checks.
[group("check")]
unit *args:
    cargo test --release --workspace --lib --bins --test cli --test examples {{ args }}

# The physics tests, one at a time, printing their misfits and reflections.
[group("check")]
physics *args:
    cargo test --release --test physics {{ args }} -- --nocapture --test-threads 1

# The accuracy study: misfits against exact solutions for every stencil order and time step,
# Lamb's problem on finer grids, and the free surface's excess by frequency and depth, with and
# without `surface_slope` (about 11 minutes; a test's name runs that one alone, e.g.
# `just accuracy lambs_problem_on_finer_grids`).
# The README's "Accuracy" section summarises it.
[group("check")]
accuracy *name:
    cargo test --release --test accuracy {{ name }} -- --ignored --nocapture --test-threads 1

# The gradient accuracy study: the solver's gradients against the exact sensitivity kernels
# of a homogeneous full space, by grid spacing, order, time step and residual (about 40
# minutes; `just gradient-accuracy <name>` for one). The research log records the results.
[group("check")]
gradient-accuracy *args:
    cargo test --release --test gradient_accuracy {{ args }} -- --ignored --nocapture --test-threads 1

# The report's verification studies, or one by its test's name (`just verification
# stability`): closed forms, convergence, dispersion, stability and energy, printed and
# written as tables under out/report/<study>/. `just report-run verification` runs them as the
# report's experiments instead, into report/data with their provenance.
[group("check")]
verification *name:
    cargo test --release --test verification {{ name }} -- --ignored --nocapture --test-threads 1

# The interface study: plane waves reflected and transmitted at a planar interface, by where it
# falls between the nodes, how layers are put on them and the stencil order (about 3 minutes).
[group("check")]
interfaces:
    cargo test --release --test interfaces -- --ignored --nocapture --test-threads 1

# The staircase study: dipping interfaces, the Hessian study's disk and Marmousi2's central
# section put on the nodes at the nodes, by MLAA, by cell shares and band-limited, against finer
# grids (about 3 hours in all; `just staircase <name>` for one test, `STAIRCASE_CONTRAST` and
# `STAIRCASE_DIPS` for some cases). Runs are kept in out/staircase/runs and reused.
[group("check")]
staircase *args:
    cargo test --release --test staircase {{ args }} -- --ignored --nocapture --test-threads 1

# The inversion study: misfits, frequency-continuation stages and preconditioners on small
# surveys (about 30 minutes; `just study <name>` for one). The research log records the results.
[group("check")]
study *args:
    cargo test --release --test inversion_study {{ args }} -- --ignored --nocapture --test-threads 1

# The Hessian matrix along a column under the source, after the maintainer's SEG 2018 poster:
# one case by its test's name, written under out/hessian-matrix (`just hessian-matrix
# column_2d_long`; seconds to minutes in 2D, `column` 46 minutes in 3D). The test's header and
# the research log list the cases and the trials.
[group("check")]
hessian-matrix name:
    cargo test --release --test hessian_matrix -- --ignored --nocapture --exact {{ name }}

# What the Hessian adds, on a disk: one case by its test's name, written under
# out/hessian-disk (`just hessian-disk edges_2_gn`; `disk_costs` times the runs). The test's header
# lists the cases: L-BFGS against truncated Gauss–Newton and full Newton, and Hessian columns,
# for shots on all four sides or the top alone. Minutes to a few hours each.
[group("check")]
hessian-disk name:
    cargo test --release --test hessian_disk -- --ignored --nocapture --exact {{ name }}

# Truncated Newton after 200 iterations of L-BFGS on the same disk, against more L-BFGS at the
# same work, into out/hessian-probe (`just hessian-probe top_20_newton`; the cases are
# `{top,edges}_20_{lbfgs,newton,gn}`, the test's header has the settings). Hours each.
[group("check")]
hessian-probe name:
    cargo test --release --test hessian_study -- --ignored --nocapture --exact disk_probe::{{ name }}

# Truncated Newton against L-BFGS on two fast disks that scatter waves back and forth, after
# Métivier et al.'s foundations, into out/hessian-contrast (`just hessian-contrast
# edges_pair_100_newton`; `nonlinearity_pair_100` measures how far the data are from linear).
# The test's header lists the cases. Minutes to hours each.
[group("check")]
hessian-contrast name:
    cargo test --release --test hessian_study -- --ignored --nocapture --exact contrast::{{ name }}

# Error bars and cross-talk from the Hessian on the same disk, into out/hessian-posterior
# (`just hessian-posterior edges_start`): the cases are `edges_start`, `edges_final`,
# `top_start` and `top_final`, and `edges_drawn` and `top_drawn` for a truth drawn from the
# prior. Hours each from all four sides on a CPU; `POSTERIOR_DEVICE=cuda` puts them on the GPU.
[group("check")]
hessian-posterior name:
    cargo test --release --test hessian_posterior -- --ignored --nocapture --exact {{ name }}

# Error bars and cross-talk from the Hessian on a 2D section of LOH.1, with a free surface and a
# surface survey, at the true model, into out/loh1-posterior (`just loh1-posterior loh1_true`).
# Hours; `POSTERIOR_DEVICE=cuda` puts it on the GPU.
[group("check")]
loh1-posterior name:
    cargo test --release --test loh1_posterior -- --ignored --nocapture --exact {{ name }}

# Whether those error bars cover the errors they claim to: truths drawn from the prior, seeded
# noise, the posterior's mean, and the errors along its eigenvectors and at the nodes, into
# out/posterior-calibration (`just posterior-calibration top_30`): cases `<survey>_<η%>` and
# `<survey>_<η%>_fine` (data from a 5 m grid) for `top` and `edges`. An hour on four cores for
# the first case of a survey (its approximation is kept for the rest), minutes a draw after.
[group("check")]
posterior-calibration name:
    cargo test --release --test posterior_calibration -- --ignored --nocapture --exact {{ name }}

# Transmission against reflection on the same disk, into out/transmission (`just transmission
# crosswell_20_lbfgs`): surveys `top`, `vsp`, `crosswell` and `edges`, each with the cases
# `_20_lbfgs`, `_2_lbfgs`, `_psf`, `_start` and `_final` (the test's header has the settings).
# Minutes to hours each; `POSTERIOR_DEVICE=cuda` puts them on the GPU.
[group("check")]
transmission name:
    cargo test --release --test hessian_study -- --ignored --nocapture --exact transmission::{{ name }}

# The same disk under a free surface and under water (an ocean-bottom survey), beside the
# surveys above, into out/surveys (`surface_psf`, `seabed_start`, `seabed_ring`, ...)
[group("check")]
surveys name:
    cargo test --release --test hessian_study -- --ignored --nocapture --exact surveys::{{ name }}

# LOH.1's error bars under water, an ocean-bottom survey, into out/loh1-seabed: `deep` (1 km of
# water), `shallow` (200 m), and `deep_ring`, `shallow_ring` (a 20 s run, to see it drain)
[group("check")]
loh1-seabed name:
    cargo test --release --test hessian_study -- --ignored --nocapture --exact loh1_seabed::{{ name }}

# Local error bars on LOH.1's section: a posterior over a window and a halo against the whole
# section's, into out/local-posterior (`just local-posterior local_1500`). An hour or two each.
[group("check")]
local-posterior name:
    cargo test --release --test local_posterior -- --ignored --nocapture --exact {{ name }}

# Local error bars and cross-talk on 2D sections of Marmousi2 and Gullfaks at the true model,
# a window with halos of 0, 1 and 1.5 km, into out/section-posterior (`just section-posterior
# marmousi2_1500`; needs `just marmousi2`, and Gullfaks's files where `GULLFAKS_CONFIG` points).
[group("check")]
section-posterior name:
    cargo test --release --test section_posterior -- --ignored --nocapture --exact {{ name }}

# What long offsets add to the Hessian: Marmousi2's long-offset survey in 2D at the true model,
# offsets within 4.5 km against all, its Gauss–Newton blocks at nine points, its posterior
# over the section and the exact one at the points; `products` takes units of work (any number
# of processes, on any machines), `points` and `assemble` read them, `lowrank` writes the
# approximation once and `cg` solves at the points in units of its own (hours each), into
# out/long-offset-posterior (needs `just marmousi2`; the study's doc has the environment).
[group("check")]
long-offset-posterior name:
    cargo test --release --test long_offset_posterior -- --ignored --nocapture --exact {{ name }}

# The reconstruction study: how far the forward wavefield rebuilt backwards drifts, in the
# field and the gradient, by run length, order, time step and boundary, from the band around
# the layers and inside a surface (about 20 minutes; `just drift surface` for the surface's).
[group("check")]
drift *args:
    cargo test --release --test reconstruction {{ args }} -- --ignored --nocapture --test-threads 1

# Builds the command-line program for macOS on Apple silicon into out/mac/vibe-rations, to run
# natively on the host with all its cores and memory: `out/mac/vibe-rations invert ...`. Cross-
# compiled here, linked by zig; rustc's warning that it can't find the macOS SDK is expected.
[group("build")]
mac:
    MACOSX_DEPLOYMENT_TARGET=11.0 cargo zigbuild --release --target aarch64-apple-darwin --bin vibe-rations
    mkdir -p out/mac
    # macOS kills a signed binary rewritten in place (its code-signing cache keeps the old
    # file's), so the new one goes in as a new file.
    rm -f out/mac/vibe-rations
    cp "${CARGO_TARGET_DIR:-target}/aarch64-apple-darwin/release/vibe-rations" out/mac/

# Builds an integration test (tests/<test>.rs) for macOS on Apple silicon into out/mac/<test>,
# to run natively on the host from the repository's root, where its relative paths lead:
# `out/mac/marmousi2_study west_l2 --ignored --exact --nocapture --test-threads 1` (all cores and
# memory). Not cli, examples or remote, which find files by the container's paths.
[group("build")]
mac-test test:
    #!/usr/bin/env bash
    set -euo pipefail
    exe=$(MACOSX_DEPLOYMENT_TARGET=11.0 cargo zigbuild --release --target aarch64-apple-darwin \
        --test {{ test }} --message-format json-render-diagnostics \
        | jq -r 'select(.reason == "compiler-artifact" and .target.name == "{{ test }}") | .executable // empty' | tail -1)
    [ -n "$exe" ] || { echo "no test binary for {{ test }}" >&2; exit 1; }
    mkdir -p out/mac
    rm -f "out/mac/{{ test }}"   # a new file, as in `mac`
    cp "$exe" "out/mac/{{ test }}"
    echo "out/mac/{{ test }}"

# rustfmt and clippy with -D warnings, and the pinned versions agreeing across files.
# `--all-targets` leaves out the studies `cargo test` doesn't build: `--test '*'` takes all.
[group("check")]
lint: pins
    cargo fmt --check
    cargo clippy --release --workspace --all-targets -- -D warnings
    cargo clippy --release --package vibe-rations --test '*' -- -D warnings
    cargo clippy --release --package vibe-rations-web --target wasm32-unknown-unknown -- -D warnings
    cargo clippy --release --package vibe-rations --target aarch64-apple-darwin --all-targets -- -D warnings

# The versions pinned in several files must agree: Rust's toolchain and the images built on it,
# the wasm-bindgen crate and CLI, the nightly for the threaded web build, static-web-server's
# image, and the Playwright that CI installs and the docs tell you to. A mismatch builds a page
# that fails at run time, or a different one in each place. So must the two crates' own
# version, which `just release` sets. And tiny_http must come from vendor/: a `[patch]` that no
# longer matches the version asked for is dropped with only a warning, and the server would
# lose its fix unseen. Renovate updates each set together (renovate.json5).
[private]
pins:
    #!/usr/bin/env bash
    set -euo pipefail
    status=0
    # <what> <regex matching a pin; the version follows its last =, @ or :, and maybe a space
    # and a quote> <file>...
    agree() {
      local what=$1 pattern=$2 file found all=""
      shift 2
      for file in "$@"; do
        found=$(grep -oE "$pattern" "$file" | sed -E 's/.*[=@:] *"?//' | sort -u || true)
        [[ -n $found ]] || { echo "$file pins no $what version" >&2; status=1; }
        all+="$found"$'\n'
      done
      if [[ $(sort -u <<< "$all" | grep -c . || true) -gt 1 ]]; then
        echo "$what versions disagree:" >&2
        grep -nHoE "$pattern" "$@" >&2 || true
        status=1
      fi
    }
    agree rust '(channel = "|docker\.io/library/rust:)[0-9][0-9.]*' \
      rust-toolchain.toml Containerfile web/Containerfile .devcontainer/Containerfile
    agree wasm-bindgen '(wasm-bindgen = "=|WASM_BINDGEN_VERSION=|wasm-bindgen@)[0-9][0-9.]*' \
      web/Cargo.toml web/Containerfile Containerfile .devcontainer/Containerfile \
      .github/workflows/ci.yaml
    agree "threads nightly" 'nightly-[0-9]{4}-[0-9]{2}-[0-9]{2}' \
      web/build.sh web/Containerfile Containerfile .devcontainer/Containerfile \
      .github/workflows/ci.yaml
    agree static-web-server 'static-web-server:[0-9][0-9.]*' web/Containerfile Justfile
    agree playwright 'playwright@[0-9]+(\.[0-9]+)*' \
      .github/workflows/ci.yaml Justfile README.md web/e2e/lib.mjs .claude/skills/web-app/SKILL.md
    agree typescript 'typescript@[0-9]+(\.[0-9]+)*' .github/workflows/ci.yaml Justfile \
      .claude/skills/web-app/SKILL.md
    agree crate '^version = "[0-9][0-9A-Za-z.+-]*' Cargo.toml web/Cargo.toml
    # A package from a registry has a `source` line in Cargo.lock; one from a path hasn't.
    if awk '/^name = /{n=$3} /^source = /&&n=="\"tiny_http\""{found=1} END{exit !found}' Cargo.lock; then
      echo "Cargo.lock takes tiny_http from a registry, not vendor/tiny_http: does Cargo.toml's [patch.crates-io] still match its version?" >&2
      status=1
    fi
    exit $status

# Formats the code.
[group("check")]
fmt:
    cargo fmt

# Builds the API documentation into the target directory.
[group("check")]
doc:
    cargo doc --no-deps

# Builds the web app into web/dist: the solver as WebAssembly, the page and the examples.
[group("web")]
web:
    web/build.sh

# The page's unit tests in Node: util.js's helpers, and what the WebAssembly in web/dist/pkg
# hands the page. Both test recipes exec node, so a signal to `just` reaches the tests and
# their browser; --test-force-exit ends a run once its tests have, whatever is left open.
[doc("The page's unit tests in Node (after `just web`)")]
[group("web")]
web-test: web-dist
    #!/usr/bin/env bash
    exec node --test --test-force-exit 'web/test/*.test.mjs'

# The page's files marked // @ts-check, protocol.js's messages among them, type-checked by
# TypeScript's compiler (web/jsconfig.json; nothing emitted, the page runs the files as they
# are). Installed globally, as Playwright is: `npm install --global typescript@6.0.3`.
[doc("Type-check the page's JavaScript marked // @ts-check (tsc)")]
[group("web")]
web-check:
    tsc --project web/jsconfig.json

# The unit tests, and the built page in headless Chromium through Playwright (web/e2e), served
# with the production headers, and by `vibe-rations serve` if target/release/vibe-rations is
# built (`cargo build --release`; else those tests skip); screenshots go to web/e2e/out/.
# Playwright is installed globally: `npm install --global playwright@1.63.0 && playwright
# install chromium`.
[doc("The unit tests, and the built page in headless Chromium (Playwright)")]
[group("web")]
web-e2e: web-dist
    #!/usr/bin/env bash
    # Emptied once, before the test files run side by side, so the screenshots there are all
    # this run's: one file emptying it as it started took others' already taken.
    rm -rf web/e2e/out
    exec node --test --test-force-exit 'web/test/*.test.mjs' 'web/e2e/*.test.mjs'

[private]
web-dist:
    @[ -f "${WEB_DIST:-web/dist}/pkg/vibe_rations_web_bg.wasm" ] || { echo "${WEB_DIST:-web/dist} is not built: run 'just web' (web/build.sh) first" >&2; exit 1; }

# Serves web/dist on the host with the production server and headers, at
# http://localhost:8088. Build it first with `just in web`.
[doc("On the host: serve web/dist like production, at http://localhost:8088")]
[group("web")]
serve port="8088":
    {{ engine }} run --rm --name vibe-rations-web-dev -p 127.0.0.1:{{ port }}:8080 \
      -v "{{ justfile_directory() }}/web/dist:/public:ro" \
      -v "{{ justfile_directory() }}/web/sws.toml:/etc/sws.toml:ro" \
      -e SERVER_CONFIG_FILE=/etc/sws.toml \
      ghcr.io/static-web-server/static-web-server:2.44.3

# Releases main as it is on GitHub: sets the version in both crates and commits that, then
# makes a signed tag whose message is the release's notes, the changes since the last
# release, a line for each pull request, opened in your editor to tidy. It then pushes, and
# the Publish workflow builds both images under the version and makes the GitHub release
# from the notes. A version with a suffix, such as 1.0.0-rc.1, is a pre-release.
[doc("On the host: release a version, e.g. `just release 0.2.0`")]
[group("release")]
release version:
    #!/usr/bin/env bash
    set -euo pipefail
    version="{{ trim_start_match(version, "v") }}"
    tag="v$version"
    [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] \
      || { echo "not a version: $version (want e.g. 0.2.0)" >&2; exit 1; }
    [[ "$(git branch --show-current)" == main ]] || { echo "check out main first" >&2; exit 1; }
    [[ -z "$(git status --porcelain)" ]] || { echo "commit or stash your changes first" >&2; exit 1; }
    git fetch --quiet --tags origin main
    # Only what is merged: a commit of your own on main would reach it without a pull request.
    [[ "$(git rev-parse HEAD)" == "$(git rev-parse origin/main)" ]] \
      || { echo "main isn't origin/main: pull, or merge your commits through a pull request" >&2; exit 1; }
    ! git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null || { echo "$tag already exists" >&2; exit 1; }
    current=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n1)
    if [[ "$current" != "$version" ]]; then
      # Both crates carry the release's version (`just lint` checks that they agree).
      for file in Cargo.toml web/Cargo.toml; do
        perl -pi -e 's/^version = "[^"]*"/version = "'"$version"'"/ if /^version = / && !$done++' "$file"
      done
      perl -0pi -e 's/(name = "vibe-rations(?:-web)?"\nversion = )"[^"]*"/$1"'"$version"'"/g' Cargo.lock
      git commit --quiet --message "chore: release $tag" -- Cargo.toml web/Cargo.toml Cargo.lock
      echo "Set the version: $current → $version"
    fi
    # The notes: what changed since the last release, oldest first, a line for each pull
    # request merged (and each commit made on main itself), without the commits that only
    # set a version.
    notes=$(mktemp) && trap 'rm -f "$notes"' EXIT
    previous=$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || true)
    {
      echo "vibe-rations $version"
      echo
      echo "## Changes${previous:+ since $previous}"
      echo
      git log --reverse --first-parent --format='- %s' ${previous:+"$previous.."}HEAD \
        | grep -v '^- chore: release v' || echo "- Nothing but the version."
    } > "$notes"
    # `--edit` opens them to tidy; `--cleanup=verbatim` keeps the headings, which start with
    # the # git would take for a comment.
    git tag --sign --edit --cleanup=verbatim --file "$notes" "$tag"
    git --no-pager log --oneline --decorate -1
    read -rp "Push main and $tag to origin? [y/N] " answer
    if [[ "$answer" == [yY] ]]; then
      git push --atomic origin main "$tag"
      repo=$(git remote get-url origin | sed -E 's#^(git@github\.com:|https://github\.com/)##; s#\.git$##')
      echo "The Publish workflow now builds the images under $tag and makes the release:"
      echo "  https://github.com/$repo/actions/workflows/publish.yaml"
      echo "  https://github.com/$repo/releases/tag/$tag (once it is done)"
    else
      echo "Not pushed. Later: git push --atomic origin main $tag"
    fi

# Run a simulation, e.g. `just run examples/explosion.toml`
[group("simulate")]
run config *args:
    cargo run --release -- run {{ config }} {{ args }}

# The misfit gradient for vp, vs and rho against observed traces, e.g.
# `just gradient guess.toml out/observed --balance`
[group("simulate")]
gradient config observed *args:
    cargo run --release -- gradient {{ config }} --observed {{ observed }} {{ args }}

# Inverts observed traces for the model with L-BFGS, as the configuration's [inversion] says
[group("simulate")]
invert config *args:
    cargo run --release -- invert {{ config }} {{ args }}

# Turns SEG-Y receiver gathers (an ocean-bottom seismometer's, a trace a shot) into an
# inversion's shots by reciprocity, each OBS a source and the shots receivers of pressure, as
# the manifest says, e.g. `just gathers obs/gathers.toml --out out/obs`
[group("simulate")]
gathers manifest *args:
    cargo run --release -- gathers {{ manifest }} {{ args }}

# Fetches Marmousi2 (Martin, Wiley & Marfurt 2006; vp, vs and density as SEG-Y, 467 MB) into
# data/marmousi2 unless it is there, checks it, and makes the model files examples/marmousi2
# and the Marmousi2 examples use: sections of the whole model at 25 and 50 m, and of its
# central 6 km as it is and smoothed (examples/marmousi2/convert.sh lists them)
[group("simulate")]
marmousi2:
    examples/marmousi2/fetch.sh
    examples/marmousi2/convert.sh

# Fetches GO_3D_OBS's 2D samples (Górszczyk & Operto 2021; five inlines of vp, vs, rho, Qp and
# Qs as Seismic Unix files, 842 MB, CC BY-NC-SA 4.0: never committed) into data/go_3d_obs
# unless they are there, checks them, and makes the model files of its central inline that
# examples/go_3d_obs uses (examples/go_3d_obs/convert.sh lists them)
[group("simulate")]
go-3d-obs:
    examples/go_3d_obs/fetch.sh
    examples/go_3d_obs/convert.sh

# A Marmousi2 inversion study (after `just marmousi2`; studies/marmousi2_study.rs): `misfit_by_arrival`,
# `misfit_by_mute`, `l2`, `l2_checkpointed`, `frequency_stages`, `time_shifts_then_l2`,
# `phase_then_l2`, `stages_with_receivers_side`, `muted_l2`, `muted_stages`,
# `down_weighted_l2`, `down_weighted_stages`, `stages_muted_after_the_first`,
# `windowed_time_shifts_then_l2`, `muted_l2_with_receivers_side`, and on the held-out western
# part `west_l2`, `west_muted_l2`, `west_stages_muted_after_the_first`, each 15-65 minutes,
# `muted_l2_longer` (20 iterations, about 2.5 hours), `mute_lines` (seconds), the slow-wave
# phase check `phase_check` (8 minutes) and the mutes it decides, `central_phase_checked_l2`,
# `west_phase_checked_l2`, `central_phase_checked_stages`, `west_phase_checked_stages`; from
# the start smoothed through its slownesses `seafloor_speeds_by_start`, `slowness_phase_check`,
# `slowness_l2`, `west_slowness_l2`, `slowness_phase_checked_l2`,
# `west_slowness_phase_checked_l2`, `slowness_muted_l2`; `central_split_by_check`; and the
# hard-seabed control `hard_l2`, `west_hard_l2`, `hard_muted_l2`; layer stripping
# `shallow_first_l2`, `west_shallow_first_l2`, `slowness_shallow_first_l2` (about 2 hours each)
[group("simulate")]
marmousi2-study name:
    cargo test --release --test marmousi2_study {{ name }} -- --ignored --exact --nocapture --test-threads 1

# Times forward runs of Marmousi2 and gradient runs of its central part at orders 4 and 8,
# and measures their memory (after `just marmousi2`; about 10 minutes on four cores)
[group("simulate")]
marmousi2-bench:
    examples/marmousi2/bench.sh

# Set up a simulation without running it: grid, time step, accuracy and memory
[group("simulate")]
check config:
    cargo run --release -- check {{ config }}

# Plan a simulation without setting it up, however large: grid, time step, accuracy, the
# memory of each way to run it, and what it writes (`--json` for programs)
[group("simulate")]
plan config *args:
    cargo run --release -- plan {{ config }} {{ args }}

# Starts `vibe-rations serve` on a remote machine with Docker (or Podman: ENGINE=podman), from
# the published image, if it isn't running already. Its runs and results live in the
# vibe-rations volume there, or where the machine's /etc/vibe-rations.conf says (`data=...`,
# as `deploy/simulation-host/setup.sh` writes it); it listens on that machine's localhost only.
[doc("On the host: start the solver server on a remote machine, e.g. `just remote-up me@box`")]
[group("remote")]
remote-up host image="ghcr.io/vehagn/vibe-rations:main":
    ssh {{ host }} 'data=vibe-rations; [ -r /etc/vibe-rations.conf ] && . /etc/vibe-rations.conf; {{ engine }} start vibe-rations 2>/dev/null || {{ engine }} run -d --name vibe-rations --restart unless-stopped -p 127.0.0.1:8088:8088 -v "$data":/data {{ image }}'

# Replaces the remote server with the image's latest version. Runs in progress there are lost;
# finished runs' results stay where they were.
[doc("On the host: update the remote solver server to the latest image")]
[group("remote")]
remote-update host image="ghcr.io/vehagn/vibe-rations:main":
    ssh {{ host }} 'data=vibe-rations; [ -r /etc/vibe-rations.conf ] && . /etc/vibe-rations.conf; {{ engine }} pull {{ image }} && {{ engine }} rm -f vibe-rations && {{ engine }} run -d --name vibe-rations --restart unless-stopped -p 127.0.0.1:8088:8088 -v "$data":/data {{ image }}'

# Forwards a local port to the remote server for the web page (and for the CLI in the dev
# container, at http://host.docker.internal:<port>, which the solver image's server answers).
# Stop it with Ctrl-C.
[doc("On the host: tunnel to a remote solver server; open http://localhost:8089")]
[group("remote")]
tunnel host port="8089":
    @echo "open http://localhost:{{ port }} (Ctrl-C to close the tunnel)"
    ssh -N -o ExitOnForwardFailure=yes -L {{ port }}:127.0.0.1:8088 {{ host }}

# The memory a simulation needs, part by part, worked out without setting it up
[group("simulate")]
memory config *args:
    cargo run --release -- memory {{ config }} {{ args }}

# Builds the solver report (report/, LaTeX) into report/build/vibe-rations-report.pdf from the
# experiments' committed data: no simulation runs. report/README.md has its conventions.
[group("report")]
report:
    python3 report/report.py pdf

# The report's experiments and whether their data are current, stale (what they depend on
# has changed since), dirty (made with uncommitted changes) or missing.
[group("report")]
report-status:
    python3 report/report.py list

# Reruns the report's experiments and records each one's commit, commands, machine and
# durations beside its data: the quick ones by default, or the named ones (an experiment or a
# section), e.g. `just report-run usage`, `just report-run --stale --tier quick --tier study`.
[group("report")]
report-run *args:
    python3 report/report.py run {{ args }}
