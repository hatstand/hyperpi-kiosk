# Built with balena/ as the context (see docker-compose.yml): this one image runs the
# touch daemon (touch/), the data sidecar (data/) and the browser (browser/).

# Compile browser/src/*.ts to plain classic-script JS once, at image build time, so
# the Pi Zero only ever loads ready-made .js files (no runtime compiler or bundler).
FROM node:24-slim AS web
WORKDIR /build
COPY browser/package.json browser/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY browser/tsconfig.json ./
COPY browser/src/ src/
RUN npx tsc -p . --outDir /build/out

# The data sidecar's locked dependencies (uv.lock) in /app/.venv, built against
# Debian's python3, which the final stage installs too.
FROM debian:trixie-slim AS data
RUN apt-get update && apt-get install -y --no-install-recommends python3 ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=ghcr.io/astral-sh/uv:0.11.32 /uv /usr/local/bin/uv
ENV UV_PYTHON_DOWNLOADS=never UV_PYTHON=python3 UV_COMPILE_BYTECODE=1 UV_LINK_MODE=copy UV_NO_CACHE=1
WORKDIR /app
COPY data/pyproject.toml data/uv.lock /app/
RUN uv sync --locked --no-dev
COPY data/server.py data/health.py /app/
COPY data/providers/ /app/providers/

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        cog libgles2 libgl1-mesa-dri libegl-mesa0 udev ca-certificates fonts-dejavu-core socat \
        python3 kmod \
    && rm -rf /var/lib/apt/lists/*
# Static aarch64-musl binary cross-compiled on the dev machine or in CI (see ../build.sh).
COPY touch/hyperpixel2r-touch /usr/local/bin/hyperpixel2r-touch
COPY --from=data /app/ /app/
COPY browser/www/ /srv/
COPY --from=web /build/out/ /srv/
COPY browser/entrypoint.sh /entrypoint.sh
ENV KIOSK_URL=file:///srv/index.html \
    XDG_RUNTIME_DIR=/run/user/0 \
    PYTHONUNBUFFERED=1
ENTRYPOINT ["/entrypoint.sh"]
