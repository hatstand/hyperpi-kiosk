FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        cog libgles2 libgl1-mesa-dri libegl-mesa0 udev ca-certificates fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*
COPY test.html /srv/index.html
COPY entrypoint.sh /entrypoint.sh
ENV KIOSK_URL=file:///srv/index.html \
    XDG_RUNTIME_DIR=/run/user/0
ENTRYPOINT ["/entrypoint.sh"]
