#!/usr/bin/env python3
"""Decode a kernel SPI trace of the st7701 driver into a DCS command list.

Capture on the Pi (with the vc4-kms-dpi-hyperpixel2r overlay loaded):

    T=/sys/kernel/tracing
    echo 1 | sudo tee $T/events/spi/enable
    wlr-randr --output DPI-1 --off; sleep 1; wlr-randr --output DPI-1 --on
    echo 0 | sudo tee $T/events/spi/enable
    sudo cat $T/trace > spitrace.txt

Then: python3 decode-spi-trace.py spitrace.txt

The panel uses 3-wire 9-bit SPI; each word appears in the trace as a little-endian
u16 with bit 8 = D/C. Output lines are "<gap since previous message> C<cmd> D<data>...".
"""
import re
import sys

msgs = []
cur = None
for line in open(sys.argv[1]):
    m = re.search(r"\s([\d.]+): (\w+): spi\d+\.0 \S+(.*)", line)
    if not m:
        continue
    t, ev, rest = float(m[1]), m[2], m[3]
    if ev == "spi_message_start":
        cur = {"t": t, "words": []}
    elif ev == "spi_transfer_start":
        b = [int(x, 16) for x in re.search(r"tx=\[([^\]]*)\]", rest)[1].split("-") if x]
        cur["words"] += [b[i] | (b[i + 1] << 8) for i in range(0, len(b), 2)]
    elif ev == "spi_message_done":
        cur["end"] = t
        msgs.append(cur)

prev = None
for m in msgs:
    gap = 0 if prev is None else (m["t"] - prev) * 1000
    w = m["words"]
    assert all(x < 0x200 for x in w), "expected 9-bit words"
    print(f"{gap:8.1f}ms  " + " ".join(("D" if x & 0x100 else "C") + f"{x & 0xff:02x}" for x in w))
    prev = m["end"]
