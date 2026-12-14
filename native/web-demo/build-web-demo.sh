#!/usr/bin/env bash
# Builds the web demo (Scribe's real native window in the browser, on sample
# data) into native/web-demo/www/pkg: the wasm after `wasm-opt -Oz` and its
# JavaScript glue. Serve native/web-demo/www with any static server; the
# page loads pkg/scribe_web_demo.js.
#
# Needs: rustup target add wasm32-unknown-unknown
#        cargo install wasm-bindgen-cli --version <the wasm-bindgen in Cargo.lock>
#        wasm-opt from binaryen
# CARGO_BUILD_JOBS limits the build's jobs, as for any cargo build.
set -euo pipefail
cd "$(dirname "$0")"

# The wasm-bindgen CLI must be the version the lock has: its glue and the
# crate's must match.
locked=$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p')
cli=$(wasm-bindgen --version | awk '{print $2}')
if [ "$locked" != "$cli" ]; then
  echo "wasm-bindgen CLI $cli, Cargo.lock has $locked:" >&2
  echo "  cargo install wasm-bindgen-cli --version $locked --locked" >&2
  exit 1
fi

# Panic messages name their source file: name it from the repository and
# the crate, never the build machine's folders.
repo=$(cd ../.. && pwd)
cargo_home=${CARGO_HOME:-$HOME/.cargo}
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$cargo_home/registry/src=crates --remap-path-prefix=$repo=scribe"

# Not stripped here: wasm-bindgen reads the wasm's feature section, and
# wasm-opt strips afterwards.
CARGO_PROFILE_RELEASE_STRIP=false \
  cargo build --release --locked --target wasm32-unknown-unknown

rm -rf www/pkg
wasm-bindgen --target web --no-typescript \
  --out-dir www/pkg \
  target/wasm32-unknown-unknown/release/scribe_web_demo.wasm

wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int \
  --enable-sign-ext --enable-mutable-globals \
  --strip-debug --strip-producers \
  -o www/pkg/scribe_web_demo_bg.opt.wasm \
  www/pkg/scribe_web_demo_bg.wasm
mv www/pkg/scribe_web_demo_bg.opt.wasm www/pkg/scribe_web_demo_bg.wasm
# The page's poster until the demo draws, and for good if it cannot run:
# Home's golden picture. The pack uses the demo's own picture instead
# (scripts/package-demo.mjs).
cp ../tests/home-goldens/default-midnight.png www/pkg/poster.png
ls -l www/pkg
