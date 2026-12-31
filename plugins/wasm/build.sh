#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$1" && pwd)"
target="${CARGO_TARGET_DIR:-$root/target}"
dist="${DIST_DIR:-$root/dist}"
mkdir -p "$dist"
dist="$(cd "$dist" && pwd)"
cargo rustc --locked --manifest-path "$root/Cargo.toml" --target wasm32-wasip1 --release --target-dir "$target" -- -C link-arg=--compress-relocations
filename="$(node -e '
  const {id, api_version, version} = require(process.argv[1])
  const pkg = JSON.parse(process.argv[2]).packages.find(p => p.name === "wildstring-" + id + "-plugin")
  if (api_version !== 3 || pkg?.version !== version) throw new Error("Check ABI, package name and version in Cargo.toml and manifest.json")
  console.log("wildstring-" + id + "-api" + api_version + "-" + version + ".zip")
' "$root/manifest.json" "$(cargo metadata --manifest-path "$root/Cargo.toml" --locked --no-deps --format-version 1)")"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
cp "$root/manifest.json" "$stage/manifest.json"
cp "$target/wasm32-wasip1/release/plugin.wasm" "$stage/"
# Keep ZIP digests stable when only the packaging time changes.
(
  cd "$stage"
  export TZ=UTC
  touch -t 198001010000 manifest.json plugin.wasm
  zip -q -9 -X bundle.zip manifest.json plugin.wasm
)
mv "$stage/bundle.zip" "$dist/$filename"
echo "Built $dist/$filename"
