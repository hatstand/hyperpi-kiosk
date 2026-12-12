# Built with balena/ as the context (see docker-compose.yml): this one image runs the
# touch daemon (touch/), the data server (data/) and the browser (browser/).

# Compile browser/src/*.ts to plain classic-script JS once, at image build time, so
# the Pi Zero only ever loads ready-made .js files (no runtime compiler or bundler).
FROM node:24-slim AS web
WORKDIR /build
COPY browser/package.json browser/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY browser/tsconfig.json ./
COPY browser/src/ src/
RUN npx tsc -p . --outDir /build/out

# The data server (data/, Rust). Built here rather than cross-compiled like the
# touch daemon because it links Debian's OpenSSL (see data/Cargo.toml); balena's
# builders are native aarch64.
FROM rust:1.99-slim-trixie AS data
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY data/Cargo.toml data/Cargo.lock ./
COPY data/src/ src/
RUN cargo build --release --locked && cp target/release/kiosk-data /kiosk-data

# Prototype native UI (slint/): the Home and Energy pages in Slint, drawn straight to
# the screen. Only runs when KIOSK_UI=slint (see entrypoint.sh); cog stays the default.
FROM rust:1.99-slim-trixie AS slint
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev \
        libinput-dev libudev-dev libxkbcommon-dev libfontconfig-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY slint/Cargo.toml slint/Cargo.lock slint/build.rs ./
COPY slint/src/ src/
COPY slint/ui/ ui/
RUN cargo build --release --locked && cp target/release/kiosk-slint /kiosk-slint

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        cog libgles2 libgl1-mesa-dri libegl-mesa0 udev ca-certificates fonts-dejavu-core socat \
        libssl3t64 kmod libinput10 libxkbcommon0 libfontconfig1 \
    && rm -rf /var/lib/apt/lists/*
# Static aarch64-musl binary cross-compiled on the dev machine or in CI (see ../build.sh).
COPY touch/hyperpixel2r-touch /usr/local/bin/hyperpixel2r-touch
COPY --from=data /kiosk-data /usr/local/bin/kiosk-data
COPY --from=slint /kiosk-slint /usr/local/bin/kiosk-slint
# Tailscale's static Go binaries from its official multi-arch image (started by
# entrypoint.sh only once TAILSCALE_AUTHKEY is set).
COPY --from=tailscale/tailscale:v1.106.4 /usr/local/bin/tailscaled /usr/local/bin/tailscale /usr/local/bin/
COPY browser/www/ /srv/
COPY --from=web /build/out/ /srv/
COPY browser/entrypoint.sh /entrypoint.sh
ENV KIOSK_URL=file:///srv/index.html \
    XDG_RUNTIME_DIR=/run/user/0
ENTRYPOINT ["/entrypoint.sh"]
