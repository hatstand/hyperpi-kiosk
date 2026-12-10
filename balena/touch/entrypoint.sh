#!/bin/sh
set -e
# uinput is a module on balenaOS; /lib/modules comes from the kernel-modules label.
modprobe uinput || echo "modprobe uinput failed (may be built in or already loaded)"
exec /usr/local/bin/hyperpixel2r-touch "$@"
