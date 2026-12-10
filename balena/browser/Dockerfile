# Compile src/*.ts to plain classic-script JS once, at image build time, so the
# Pi Zero only ever loads ready-made .js files (no runtime compiler or bundler).
FROM node:24-slim AS web
WORKDIR /build
COPY package.json package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY tsconfig.json ./
COPY src/ src/
RUN npx tsc -p . --outDir /build/out

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        cog libgles2 libgl1-mesa-dri libegl-mesa0 udev ca-certificates fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
COPY www/ /srv/
COPY --from=web /build/out/ /srv/
COPY entrypoint.sh /entrypoint.sh
ENV KIOSK_URL=file:///srv/index.html \
    XDG_RUNTIME_DIR=/run/user/0
ENTRYPOINT ["/entrypoint.sh"]
