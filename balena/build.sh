#!/bin/sh
# Cross-compile the touch daemon (repo root crate) and stage it for the balena build.
set -e
cd "$(dirname "$0")"
(cd .. && cargo build --release)
cp ../target/aarch64-unknown-linux-musl/release/hyperpixel2r-touch touch/
