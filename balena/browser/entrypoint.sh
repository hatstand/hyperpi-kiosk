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

# Tailscale, so the data sidecar can reach tailnet hosts such as Home Assistant. It runs
# here rather than in its own container to save that container's overhead, in kernel
# mode (tailscale0 in the host network namespace) because userspace mode carries a whole
# TCP/IP stack in the daemon. GOMEMLIMIT makes Go's GC work harder before the heap grows.
# Off until TAILSCALE_AUTHKEY is set (kiosk-creds login tailscale); after the first login
# the node key lives in the data volume and the auth key is no longer needed.
TS_DIR=/data/tailscale
if [ -n "${TAILSCALE_AUTHKEY:-}" ] || [ -s "$TS_DIR/tailscaled.state" ]; then
    mkdir -p "$TS_DIR" /run/tailscale
    modprobe tun 2>/dev/null || true
    [ -c /dev/net/tun ] || { mkdir -p /dev/net && mknod /dev/net/tun c 10 200; }
    keep_running tailscaled env GOMEMLIMIT="${TAILSCALE_GOMEMLIMIT:-24MiB}" \
        /usr/local/bin/tailscaled --state="$TS_DIR/tailscaled.state" \
        --socket=/run/tailscale/tailscaled.sock --statedir="$TS_DIR" &
    (
        until /usr/local/bin/tailscale status --json >/dev/null 2>&1; do sleep 1; done
        # --accept-dns=false: MagicDNS would take over this container's resolv.conf, so
        # every lookup (TfL, Open-Meteo...) would depend on Tailscale. Providers use tailnet
        # IPs instead. --shields-up: nothing on the tailnet may connect in. --netfilter-mode
        # =off: no iptables in the image, and balenaOS owns the host's firewall.
        if /usr/local/bin/tailscale up \
            ${TAILSCALE_AUTHKEY:+--auth-key="$TAILSCALE_AUTHKEY"} \
            --hostname="${TAILSCALE_HOSTNAME:-${BALENA_DEVICE_NAME_AT_INIT:-kiosk}}" \
            --accept-dns=false --accept-routes=false --shields-up --netfilter-mode=off; then
            echo "kiosk: tailscale up ($(/usr/local/bin/tailscale ip -4))"
        else
            echo "kiosk: tailscale up failed; run kiosk-creds login tailscale with a new auth key"
        fi
    ) &
fi

# Serves provider JSON on 127.0.0.1:8081 for the page (see data/src/main.rs).
keep_running data /usr/local/bin/kiosk-data &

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

# The browser doesn't need the data sidecar's credentials in its environment.
secrets=$(env | sed -n 's/^\(\(PORSCHE\|WIRELESSTAG\|TAILSCALE\|HA\)_[A-Za-z0-9_]*\)=.*/-u \1/p')

# Prototype: KIOSK_UI=slint runs the native Slint UI (Home and Energy only, see
# slint/) in cog's place, to compare memory. It reads KIOSK_* from the environment.
if [ "${KIOSK_UI:-}" = slint ]; then
    echo "kiosk: starting the Slint prototype"
    # shellcheck disable=SC2086 # $secrets is a list of -u NAME arguments
    exec env $secrets SLINT_BACKEND=linuxkms-software /usr/local/bin/kiosk-slint
fi

echo "kiosk: opening $KIOSK_URL"
# shellcheck disable=SC2086 # $secrets is a list of -u NAME arguments
# Lean on memory (512 MB Pi): --doc-viewer trims WebKit's caches for network
# resources, and there is only ever one page, so no back/forward page cache.
exec env $secrets cog --platform=drm --doc-viewer --enable-page-cache=false ${COG_PLATFORM_PARAMS:+--platform-params="$COG_PLATFORM_PARAMS"} "$KIOSK_URL"
