# A machine for simulations

`setup.sh` makes a Debian 13 machine into a place to run vibe-rations: the solver server for
`run --remote` and the web page's server mode, and the dev container for the studies. This
page records the machine it was written for, gauss, so that it can be set up again.

## gauss

Provisioned 2026-11-22 from Debian 13.8's netinst image, reached as root over SSH with a key
(`ssh gauss`), and dedicated to simulations.

| | |
|---|---|
| CPU | Intel Xeon E5-1650 v3, 6 cores, 12 threads, 3.5 GHz (Haswell: AVX2, no AVX-512) |
| Memory | 62 GiB |
| GPU | NVIDIA GeForce GTX 1080 (GP104), 8 GiB, compute capability 6.1 |
| System disk | 512 GB SSD (ADATA SX900), `/` |
| Data disk | 2 TB spinning disk (WD Red WD20EFRX), ext4, `/srv/data` |
| Packages | Debian's `main contrib non-free non-free-firmware`, with security and updates |

### What was installed and set up (2026-11-22)

All by `setup.sh` (it was first done by hand, the same steps):

- Debian's packages: `docker.io` 26.1.5+dfsg1-9+deb13u1+b1 (with `containerd`
  1.7.24~ds1-6+deb13u1 and `runc` 1.1.15+ds1-2+b4), `docker-compose` 2.26.1-4 (`docker
  compose`), `git` 2.47.3, `just` 1.40.0. Docker starts at boot.
- The solver server: the container `vibe-rations` from `ghcr.io/vehagn/vibe-rations:main`
  (first `sha256:23ac8146bd44…`, built from `a2cffdf`), restarted unless stopped, published
  on `127.0.0.1:8088` only, with `/srv/data/runs` (owned by uid 65534, the image's user) as its
  `/data`. `/etc/vibe-rations.conf` holds `data=/srv/data/runs`, which `just remote-up` and
  `just remote-update` read so that an update keeps the runs where they are.
- A clone of the repository in `/srv/data/vibe-rations`, owned by uid 1000 (the dev
  container's user; the machine has no such user), marked safe for root's git
  (`git config --global --add safe.directory`), and its dev container built and started
  (`docker compose -f .devcontainer/compose.yaml up --build`). Its cargo caches are Docker
  volumes on the SSD; its `out/` and `data/` are on the data disk.
- Pulled while measuring: `docker.io/library/rust:1.99.1-trixie` (the dev container's base
  too).
- For the metered line: the `deb-src` lines of `/etc/apt/sources.list` commented out (the
  original is `/etc/apt/sources.list.orig`); Marmousi2's converted model files (1.4 MB
  compressed) sent to the clone's `examples/marmousi2/` from the Mac; and `just in unit` run
  once in the clone before the line was metered, so the workspace's crates are in the dev
  container's cache (they come again only when `Cargo.lock` changes).

### Downloaded while unmetered (2026-11-22)

Before the metered line, `prefetch.sh` fetched what later work may need:

- `rsync` 3.5.0+ds1-0+deb13u2, `tmux` 3.5a-3, `htop` 3.4.1-5 and `time` 1.9-0.2 (no updates
  were pending; no reboot needed).
- Every crate in `Cargo.lock`, in the dev container's cache.
- Marmousi2's SEG-Y (446 MB, `data/marmousi2`) and every model file `convert.sh` makes, plus
  `examples/marmousi2/25m-smooth`, the whole section smoothed over 250 m (`whole.toml`'s
  start).
- The command line built for gauss's CPU (`-C target-cpu=native`: AVX2) as
  `/srv/data/bin/vibe-rations-native`, 15% faster than the image's. Rebuilt on 2026-11-25
  from the branch that added the run-time AVX2 and the bands (`perf/kernels`), the old one
  kept as `vibe-rations-native.before-perf`; the default build is now as fast.
- numpy 2.5.5 and matplotlib 3.11.2 in `out/venv` in the clone, for the dev container's
  Python (`out/venv/bin/python`).
- The solver image built from the clone once (`vibe-rations-solver:local`), which caches its
  toolchains, the WebAssembly tools and the Debian base for later builds.

### The GPU's driver and CUDA (installed 2026-11-22, recorded 2026-11-27)

They came with the system, and were found there, unrecorded, when `run --gpu` was written
(the research log's "The time step on a GPU"); nothing was downloaded for it.

- One command on 2026-11-22, 11:26–11:29 UTC, between the Debian installer's own steps and
  so before the first boot: `apt-get -y install linux-headers-amd64 nvidia-driver nvidia-smi
  nvidia-cuda-toolkit`, from Debian's own `non-free` and `non-free-firmware` (no NVIDIA
  repository), 434 packages with what they pull in. `firmware-nvidia-graphics` 20250410-2
  had come two minutes earlier.
- The driver, 550.163.01-2: `nvidia-driver`, its kernel module built on the machine by
  `nvidia-kernel-dkms` against `linux-headers-amd64` 6.12.117-1, `libcuda1` (the driver's
  API, `libcuda.so.1`) and `nvidia-smi`. The packages' own files in `/etc/modprobe.d`
  blacklist nouveau; nothing there is written by hand.
- CUDA 12.4: `nvidia-cuda-toolkit` 12.4.131~12.4.1-2 (`/usr/bin/nvcc`) with `libnvrtc12` and
  `libnvrtc-builtins12.4` 12.4.127~12.4.1-2 (the run-time compiler, `libnvrtc.so.12`), the
  CUDA libraries and profilers, and gcc 14.2.0 (`build-essential`). `run --gpu` needs only
  the driver, `libcuda1` and `libnvrtc12` of all this.
- OpenCL came with the same transaction, pulled in by the driver: `ocl-icd-libopencl1`
  (`libOpenCL.so.1`, the library that finds each vendor's driver), `nvidia-opencl-common`
  (`/etc/OpenCL/vendors/nvidia.icd`) and `nvidia-opencl-icd` (NVIDIA's OpenCL 3.0).
  `run --gpu=opencl` needs those and the driver, and nothing of CUDA's toolkit (found
  2026-11-28, recorded 2026-11-30; nothing was installed for it).
- `setup.sh` redoes it with `GPU=nvidia` (the same command; it then needs a reboot to load
  the driver, and `contrib non-free non-free-firmware` in apt's sources, as the installer
  left them here). That step of the script has not been run on a machine yet.
- Docker has no NVIDIA runtime (`runc` only), so the dev container doesn't see the card:
  build there, and run what it built from the host (below). Adding the runtime would mean
  restarting Docker, and with it every run in the dev container.
- `/srv/data/scratch/cuda-smoke/` holds the first check of 2026-11-27 (`smoke.c`, 9 kB,
  and its binary, built with the gcc there): a kernel compiled by NVRTC and launched through
  the driver's API, its arithmetic the CPU's bit for bit with fused multiply-adds off.
  `/srv/data/scratch/opencl-smoke/` holds the same check through OpenCL, of 2026-11-28.

```bash
# On gauss, in a worktree of the clone: build in the dev container, run on the host.
docker compose -f /srv/data/vibe-rations/.devcontainer/compose.yaml exec -T \
    -w /workspaces/vibe-rations/out/wt-NAME -e CARGO_TARGET_DIR=/workspaces/vibe-rations/out/target-NAME \
    dev cargo build --release
cd /srv/data/vibe-rations/out/wt-NAME
../target-NAME/release/vibe-rations run examples/layered.toml --gpu
```

Left alone: users (everything runs as root or in containers), SSH, the firewall (none; the
server listens on localhost only). Nothing updates by itself: `unattended-upgrades` isn't
installed and no `APT::Periodic` setting is, so `apt-daily.timer` does nothing; update by hand
(`apt-get update && apt-get upgrade`).

### Using it

```bash
just tunnel gauss                                        # the web page's server mode, http://localhost:8089
vibe-rations run examples/layered.toml --remote gauss    # a run there, its results here
just remote-update gauss                                 # the server to the latest image
ssh gauss 'cd /srv/data/vibe-rations && git pull && just in marmousi2'   # dev-container recipes there
```

`run --remote gauss` opens its own SSH tunnel; it was first used against gauss. Its traces
matched a run on the Mac to $3 \times 10^{-12}$ of the peak, not bit for bit (each machine's
maths library rounds its last bit its own way).

### On a metered line

gauss's line is metered, so what crosses it is kept small, within reason:

- **Marmousi2.** The SEG-Y and its model files are there (above). On a machine without
  them, don't run `just marmousi2` over a metered line (467 MB): send the converted model
  files from a checkout that has them, 1.4 MB:

  ```bash
  cd examples/marmousi2 && tar czf - 25m 25m-* 50m | ssh gauss 'tar xzf - -C /srv/data/vibe-rations/examples/marmousi2 && chown -R 1000:1000 /srv/data/vibe-rations/examples/marmousi2'
  ```

  Building the solver image there fetches the SEG-Y as well, for its page's Marmousi2
  examples (since 2026-12-10), unless Docker's build cache holds them from an earlier build
  of the image (the one `prefetch.sh` made on 2026-11-22 predates them): pull the published
  image instead (`just remote-update gauss`).

- **GO_3D_OBS** (`just go-3d-obs`, `examples/go_3d_obs/`). Fetched once over the metered
  line on 2026-12-23 for paper 3's elastic stand-in, as `examples/go_3d_obs/fetch.sh` does it:
  the manual (2.3 MB) and the 2D samples' tar (883 MB) from geodata.igf.edu.pl, 885 MB in
  all, at about 10 MB/s, 133 s with the checksums and the unpacking. They are in the clone's
  git-ignored `data/go_3d_obs` (1.7 GB unpacked), which a worktree links to rather than
  fetches again. The files are CC BY-NC-SA: never commit them or what is made from them. The
  model files at 50 m (`50m`, `50m-smooth`) were made there by `extrude` and are the cloud's
  byte for byte.

- **Updates.** `git pull` is a few kB (the whole history is 1.2 MB). `just remote-update gauss`
  fetches only the image's changed layers: the binary (4.4 MB) and the page (2.6 MB, and
  0.35 MB more since it has Marmousi2's examples), and
  the Debian base (79 MB unpacked) only when CI's base image has changed. Update when there
  is something to have, not by habit; don't prune Docker's images or build cache, which would
  all come again.
- **The page.** The first load through the tunnel downloads it, 2.6 MB; later loads ask
  whether each file has changed and get an empty 304 if not (ETags in the server's
  page route), until a new image changes them. A Marmousi2 example fetches its model files
  once a visit (0.3 MB at 50 m, 0.4 MB the central part at 25 m) and sends them back to the
  server with each set-up, as the page sends any run's. Watching a run keeps fetching its
  pictures for as long as the page is open. Follow long runs with `vibe-rations remote gauss
  list` (a line of JSON) and leave the page closed; a run nobody watches also runs about 12%
  faster.
- **Results.** `run --remote` fetches all of a run's outputs, snapshots included. For long
  runs leave snapshots out or few, or run them in the clone there and fetch what you need.

### Speed

`examples/layered.toml` (129 × 129 × 81 nodes, 1666 steps), Mcells/s:

| | 12 threads | 6 threads |
|---|---|---|
| gauss, the published image (baseline x86-64) | 90 | 74 |
| gauss, built for its CPU (`RUSTFLAGS="-C target-cpu=native"`: AVX2) | 104 | 93 |
| the M1 Max natively (`just mac`), 10 threads | 193 | |
| the M1 Max's dev container, 4 cores | 156 | |
| gauss, the default build since 2026-11-25 (AVX2 at run time, bands of rows) | 111 | 106 |
| the same, `VIBE_RATIONS_SIMD=off` (SSE2) | 99 | |
| the same, built for its CPU | 112 | 106 |

The first four rows are from before the changes of 2026-11-25 (the research log's "Faster
updates"); the Mac hasn't been measured since. Measured again that day with main's binaries,
the first two rows were 91 and 74, 103 and 95. Since then the default build, which
the image is, picks the AVX2 loops itself and runs as fast as one built for the CPU; on the
whole Marmousi2 section's grid it went from 85 to 114 Mcell/s (108 built for the CPU before).
The solver is still limited by memory bandwidth, and a 2014 Xeon's is about half an M1
Max's; gauss is for long and large runs, with 62 GiB, and frees the Mac.
