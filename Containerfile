# vibe-rations serve: the solver for remote runs, with the web page that drives it.
#
#   docker build --file Containerfile --tag vibe-rations .
#   docker run -d --name vibe-rations --restart unless-stopped \
#     -p 127.0.0.1:8088:8088 -v vibe-rations:/data vibe-rations
#
# Reach it through SSH (README, "Remote runs"). It listens on every interface of the
# container, so publish its port on the host's localhost only, as above: SSH is what
# authenticates and encrypts.
#
# Every build stage runs on the build machine's platform: the WebAssembly and Marmousi2's
# model files are the same everywhere, and the solver is cross-compiled, so arm64 needs no
# emulation.

# Marmousi2's model files for its examples on the page (README, "Marmousi2"): the stage of
# the same name in web/Containerfile, instruction for instruction, so that both images make
# the same files the same way; keep the two alike. The 467 MB download is a layer of its
# own that only the checksums change, so a build cache keeps it; a download that fails, or
# doesn't match them, fails the build, so no page is built without the examples.
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1.101.0-trixie AS marmousi2
SHELL ["/bin/bash", "-euo", "pipefail", "-c"]
WORKDIR /src
COPY examples/marmousi2/fetch.sh examples/marmousi2/marmousi2.sha256 examples/marmousi2/
RUN examples/marmousi2/fetch.sh
COPY . .
RUN examples/marmousi2/convert.sh

# The web page, as in web/Containerfile, with the Marmousi2 examples.
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1.101.0-trixie AS page

# Must match the wasm-bindgen crate version in web/Cargo.toml exactly.
ARG WASM_BINDGEN_VERSION=0.2.132
# WASM_THREADS_TOOLCHAIN in web/build.sh must name the same one.
ARG WASM_THREADS_TOOLCHAIN=nightly-2026-11-18

SHELL ["/bin/bash", "-euo", "pipefail", "-c"]
RUN apt-get update; \
    apt-get install -y --no-install-recommends binaryen; \
    rm -rf /var/lib/apt/lists/*; \
    rustup target add wasm32-unknown-unknown; \
    rustup toolchain install "${WASM_THREADS_TOOLCHAIN}" --profile minimal \
      --component rust-src --target wasm32-unknown-unknown; \
    cargo install --locked "wasm-bindgen-cli@${WASM_BINDGEN_VERSION}"

WORKDIR /src
COPY . .
COPY --from=marmousi2 /src/examples/marmousi2/ examples/marmousi2/
RUN WASM_THREADS_TOOLCHAIN="${WASM_THREADS_TOOLCHAIN}" web/build.sh

# The solver, for the platform the image is for.
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1.101.0-trixie AS solver

ARG BUILDARCH
ARG TARGETARCH

SHELL ["/bin/bash", "-euo", "pipefail", "-c"]
RUN case "${TARGETARCH}" in \
      amd64) target=x86_64-unknown-linux-gnu; gcc=gcc-x86-64-linux-gnu ;; \
      arm64) target=aarch64-unknown-linux-gnu; gcc=gcc-aarch64-linux-gnu ;; \
      *) echo "no build for ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    echo "${target}" > /target; \
    if [[ "${TARGETARCH}" != "${BUILDARCH}" ]]; then \
      apt-get update; \
      apt-get install -y --no-install-recommends "${gcc}" "libc6-dev-${TARGETARCH}-cross"; \
      rm -rf /var/lib/apt/lists/*; \
    fi; \
    rustup target add "${target}"

WORKDIR /src
COPY . .
RUN target="$(cat /target)"; \
    if [[ "${TARGETARCH}" != "${BUILDARCH}" ]]; then \
      export "CARGO_TARGET_$(tr a-z- A-Z_ <<< "${target}")_LINKER=${target%%-unknown*}-linux-gnu-gcc"; \
    fi; \
    cargo build --release --locked --target "${target}" --bin vibe-rations; \
    mkdir -p /out/data; \
    cp "target/${target}/release/vibe-rations" /out/

FROM docker.io/library/debian:trixie-slim

COPY --from=solver /out/vibe-rations /usr/local/bin/vibe-rations
COPY --from=page /src/web/dist /srv/page
# A volume mounted here starts out with this ownership.
COPY --from=solver --chown=65534:65534 /out/data /data
USER 65534:65534
VOLUME /data
EXPOSE 8088
ENTRYPOINT ["vibe-rations"]
# host.docker.internal: how the dev container's command line reaches this server through a
# tunnel on its host (`just tunnel`), a name `serve` answers only when given it, as the DNS
# that answers for it decides whose page it is. A command of your own leaves it out.
CMD ["serve", "--listen", "0.0.0.0:8088", "--data", "/data", "--page", "/srv/page", "--allow-host", "host.docker.internal"]
