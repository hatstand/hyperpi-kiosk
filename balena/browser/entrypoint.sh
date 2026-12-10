#!/bin/sh
set -e
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"

# A privileged balena container gets a snapshot of /dev at start, so input
# devices created later (the touch service's uinput device) never appear.
# Mounting devtmpfs gives us the host's live device nodes instead.
mount -t devtmpfs none /dev 2>/dev/null || echo "kiosk: devtmpfs mount failed; using container /dev"

# Wait (bounded) for the touch service's virtual touchscreen.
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

echo "kiosk: opening $KIOSK_URL"
exec cog --platform=drm ${COG_PLATFORM_PARAMS:+--platform-params="$COG_PLATFORM_PARAMS"} "$KIOSK_URL"
