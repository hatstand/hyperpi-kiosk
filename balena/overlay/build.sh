#!/bin/sh
# Compile the overlay with dtc in a throwaway container (no host dtc needed).
set -e
cd "$(dirname "$0")"
docker run --rm -v "$PWD:/w:Z" -w /w debian:trixie-slim sh -ec '
  apt-get update -qq >/dev/null && apt-get install -y -qq device-tree-compiler cpp >/dev/null 2>&1
  mkdir -p /tmp/inc/dt-bindings/gpio /tmp/inc/dt-bindings/pinctrl
  printf "#define GPIO_ACTIVE_HIGH 0\n#define GPIO_ACTIVE_LOW 1\n" > /tmp/inc/dt-bindings/gpio/gpio.h
  printf "#define BCM2835_PUD_OFF 0\n#define BCM2835_PUD_DOWN 1\n#define BCM2835_PUD_UP 2\n" > /tmp/inc/dt-bindings/pinctrl/bcm2835.h
  cpp -nostdinc -undef -x assembler-with-cpp -I /tmp/inc vc4-kms-dpi-hyperpixel2r-ordered-overlay.dts \
    | dtc -q -@ -I dts -O dtb -o vc4-kms-dpi-hyperpixel2r-ordered.dtbo -
  chown "$(stat -c %u:%g .)" vc4-kms-dpi-hyperpixel2r-ordered.dtbo'
echo "built overlay/vc4-kms-dpi-hyperpixel2r-ordered.dtbo"
