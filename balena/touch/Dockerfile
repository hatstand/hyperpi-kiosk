FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends kmod && rm -rf /var/lib/apt/lists/*
# Static aarch64-musl binary cross-compiled on the dev machine (see ../build.sh).
COPY hyperpixel2r-touch /usr/local/bin/hyperpixel2r-touch
COPY entrypoint.sh /entrypoint.sh
ENTRYPOINT ["/entrypoint.sh"]
