#!/bin/sh
# Compila el binario universal (Apple Silicon + Intel) y genera el .dmg en dist/.
set -e
cd "$(dirname "$0")/../.."
VERSION="${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
export VERSION MACOSX_DEPLOYMENT_TARGET=14.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release --locked --target "$target"
done
mkdir -p target/universal dist
lipo -create -output target/universal/iris target/aarch64-apple-darwin/release/iris target/x86_64-apple-darwin/release/iris
BIN=target/universal/iris ./bundle.sh

# Sin versión en el nombre: así el enlace releases/latest/download/… no cambia.
NAME="Iris-macos-universal"
STAGE=target/dmg
rm -rf "$STAGE" && mkdir -p "$STAGE"
cp -R target/Iris.app "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname Iris -srcfolder "$STAGE" -ov -format UDZO "dist/$NAME.dmg"
