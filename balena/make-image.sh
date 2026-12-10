#!/bin/sh
# Build a flashable balenaOS image for the HyperPixel 2.1 Round kiosk, with
# everything baked in: the boot-ordering overlay fix, config.txt/cmdline.txt,
# fleet registration, wifi, SSH key and the fleet's latest release preloaded.
#
# Usage: FLEET=<org>/<fleet> WIFI_SSID=... WIFI_KEY=... ./make-image.sh [output.img]
# Optional env: OS_VERSION (9.3.3+rev1),
#               SSH_PUBKEY (~/.ssh/id_ed25519.pub), HOSTNAME_OVERRIDE (hyperpi),
#               RELEASE (latest), CACHE (~/.cache/hyperpi-kiosk)
set -eu
cd "$(dirname "$0")"

OUT=${1:-hyperpi-kiosk.img}
: "${FLEET:?set FLEET to your balena fleet slug, e.g. myorg/hyperpi}"
DEVICE_TYPE=raspberrypi0-2w-64
OS_VERSION=${OS_VERSION:-9.3.3+rev1}
SSH_PUBKEY=${SSH_PUBKEY:-$HOME/.ssh/id_ed25519.pub}
HOST=${HOSTNAME_OVERRIDE:-hyperpi}
RELEASE=${RELEASE:-latest}
CACHE=${CACHE:-$HOME/.cache/hyperpi-kiosk}
: "${WIFI_SSID:?set WIFI_SSID}" "${WIFI_KEY:?set WIFI_KEY}"

BASE="$CACHE/balena-$DEVICE_TYPE-$OS_VERSION.img"
mkdir -p "$CACHE"
if [ ! -f "$BASE" ]; then
    echo "==> downloading balenaOS $OS_VERSION for $DEVICE_TYPE"
    balena os download "$DEVICE_TYPE" --version "$OS_VERSION" -o "$BASE.tmp"
    mv "$BASE.tmp" "$BASE"
fi
cp "$BASE" "$OUT"

[ -f overlay/vc4-kms-dpi-hyperpixel2r-ordered.dtbo ] || overlay/build.sh

echo "==> configuring for $FLEET (wifi: $WIFI_SSID)"
balena os configure "$OUT" --fleet "$FLEET" \
    --config-network wifi --config-wifi-ssid "$WIFI_SSID" --config-wifi-key "$WIFI_KEY"

echo "==> patching boot partition"
# Boot partition (resin-boot) is the first partition; edit it with mtools (no root).
BOOT_START=$(sfdisk -J "$OUT" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["partitiontable"]["partitions"][0]["start"])')
SECTOR=$(sfdisk -J "$OUT" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["partitiontable"].get("sectorsize", 512))')
export MTOOLS_SKIP_CHECK=1
IMG="$OUT@@$((BOOT_START * SECTOR))"
mcopy -o -i "$IMG" overlay/vc4-kms-dpi-hyperpixel2r-ordered.dtbo ::/overlays/vc4-kms-dpi-hyperpixel2r-ordered.dtbo
mcopy -o -i "$IMG" boot/config.txt ::/config.txt
mcopy -o -i "$IMG" boot/cmdline.txt ::/cmdline.txt

TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT

# Boot splash (see splash/README.md). Keep balenaOS's own logo as the supervisor's
# "default" copy, then install ours. The first boot then shows our splash, and the
# supervisor finds it already matches BALENA_HOST_SPLASH_IMAGE, so it doesn't
# rewrite it and reboot.
if ! mdir -i "$IMG" ::/splash/balena-logo-default.png >/dev/null 2>&1; then
    mtype -i "$IMG" ::/splash/balena-logo.png > "$TMP/balena-logo-default.png"
    mcopy -i "$IMG" "$TMP/balena-logo-default.png" ::/splash/balena-logo-default.png
fi
mcopy -o -i "$IMG" splash/splash.png ::/splash/balena-logo.png
mtype -i "$IMG" ::/config.json > "$TMP/config.json"
python3 -I - "$TMP/config.json" "$SSH_PUBKEY" "$HOST" <<'PY'
import json, sys
path, keyfile, host = sys.argv[1:]
c = json.load(open(path))
c.setdefault("os", {})["sshKeys"] = [open(keyfile).read().strip()]
c["hostname"] = host
json.dump(c, open(path, "w"))
PY
mcopy -o -i "$IMG" "$TMP/config.json" ::/config.json

echo "==> removing legacy BuildKit cache metadata from the data partition"
# balenaOS ships docker/buildkit/{metadata,snapshots}.db in the old (v1) format;
# the Docker daemon inside `balena preload` refuses to start with them present.
# They're only a build cache, so delete them (dd + debugfs: no root needed).
DATA=$(sfdisk -J "$OUT" | python3 -I -c 'import json,sys; p=json.load(sys.stdin)["partitiontable"]["partitions"][5]; print(p["start"], p["size"])')
DATA_START=${DATA% *}; DATA_SIZE=${DATA#* }
dd if="$OUT" of="$TMP/data.ext4" bs="$SECTOR" skip="$DATA_START" count="$DATA_SIZE" status=none
debugfs -w -R "rm /docker/buildkit/metadata.db" "$TMP/data.ext4" >/dev/null 2>&1 || true
debugfs -w -R "rm /docker/buildkit/snapshots.db" "$TMP/data.ext4" >/dev/null 2>&1 || true
dd if="$TMP/data.ext4" of="$OUT" bs="$SECTOR" seek="$DATA_START" conv=notrunc status=none
rm "$TMP/data.ext4"

echo "==> preloading $FLEET release: $RELEASE"
balena preload "$OUT" --fleet "$FLEET" --commit "$RELEASE"

echo "==> done: $OUT"
echo "flash with: sudo dd if=$OUT of=/dev/sdX bs=4M conv=fsync status=progress"
