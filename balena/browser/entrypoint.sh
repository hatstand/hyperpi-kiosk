#!/bin/sh
set -e
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"

# A privileged balena container gets a snapshot of /dev at start, so input
# devices created later (the touch daemon's uinput device) never appear.
# Mounting devtmpfs gives us the host's live device nodes instead.
mount -t devtmpfs none /dev 2>/dev/null || echo "kiosk: devtmpfs mount failed; using container /dev"

# The touch daemon and the data sidecar share this container with the browser, to
# save a container's overhead each on the 512 MB Pi. cog runs in the foreground; if
# it exits the container restarts. The other two are restarted here if they die.
keep_running() {
    name=$1; shift
    while :; do
        "$@" || true
        echo "kiosk: $name exited; restarting in 2 s"
        sleep 2
    done
}

# uinput is a module on balenaOS; /lib/modules comes from the kernel-modules label.
modprobe uinput || echo "kiosk: modprobe uinput failed (may be built in or already loaded)"
keep_running touch /usr/local/bin/hyperpixel2r-touch &

# Serves provider JSON on 127.0.0.1:8081 for the page (see data/server.py).
keep_running data /app/.venv/bin/python /app/server.py &

# Wait (bounded) for the touch daemon's virtual touchscreen.
TOUCH_NAME="HyperPixel 2.1 Round Touch"
for i in $(seq 1 60); do
    grep -qs "$TOUCH_NAME" /sys/class/input/*/name && break
    [ "$i" = 1 ] && echo "kiosk: waiting for touch device"
    sleep 1
done
grep -qs "$TOUCH_NAME" /sys/class/input/*/name || echo "kiosk: touch device not found, continuing without it"

# libinput needs udev's device database (ID_INPUT_TOUCHSCREEN etc.), which a
# container doesn't share with the host, so run udevd here and replay events.
/usr/lib/systemd/systemd-udevd --daemon
udevadm trigger --action=add
udevadm settle --timeout=10

# Pages can't read the environment, so hand every KIOSK_* variable (balena fleet
# or device variables) to them as window.KIOSK_CONFIG in /srv/config.js.
{
    echo "window.KIOSK_CONFIG = {"
    env | grep '^KIOSK_[A-Za-z0-9_]*=' | while IFS='=' read -r name value; do
        value=$(printf '%s' "$value" | sed 's/\\/\\\\/g; s/"/\\"/g; s/</\\u003c/g')
        printf '  "%s": "%s",\n' "$name" "$value"
    done
    echo "};"
} > /srv/config.js

# balenaOS leaves plymouthd (the boot splash) running for good, drawing to the
# framebuffer and costing ~5% of a core. Once cog has the screen, ask it to quit,
# keeping its last frame (--retain-splash) so nothing flashes. That's plymouth's
# QUIT request on its abstract socket, which host networking lets us reach:
# "Q", then \002, the argument's length with its NUL (2), and the argument \001.
# plymouthd answers \006 (ACK).
(
    sleep 30
    if printf 'Q\002\002\001\000' | socat -t 5 - ABSTRACT-CONNECT:/org/freedesktop/plymouthd | grep -q "$(printf '\006')"; then
        echo "kiosk: boot splash stopped"
    else
        echo "kiosk: boot splash not running or didn't answer"
    fi
) &

echo "kiosk: opening $KIOSK_URL"
# The browser doesn't need the data sidecar's credentials in its environment.
secrets=$(env | sed -n 's/^\(\(PORSCHE\|WIRELESSTAG\)_[A-Za-z0-9_]*\)=.*/-u \1/p')
# shellcheck disable=SC2086 # $secrets is a list of -u NAME arguments
# Lean on memory (512 MB Pi): --doc-viewer trims WebKit's caches for network
# resources, and there is only ever one page, so no back/forward page cache.
exec env $secrets cog --platform=drm --doc-viewer --enable-page-cache=false ${COG_PLATFORM_PARAMS:+--platform-params="$COG_PLATFORM_PARAMS"} "$KIOSK_URL"
