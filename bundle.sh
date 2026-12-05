#!/bin/sh
# Empaqueta el binario release como Iris.app (firma ad-hoc, sin notarizar).
# BIN=<binario ya compilado> evita recompilar.
set -e
if [ -z "$BIN" ]; then
  cargo build --release
  BIN=target/release/iris
fi
VERSION="${VERSION:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
APP=target/Iris.app
rm -rf "$APP" && mkdir -p "$APP/Contents/MacOS"
cp "$BIN" "$APP/Contents/MacOS/Iris"
mkdir -p "$APP/Contents/Resources" && cp assets/logo/AppIcon.icns "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>Iris</string>
<key>CFBundleIdentifier</key><string>local.johann.Iris</string>
<key>CFBundleName</key><string>Iris</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSLocalNetworkUsageDescription</key><string>Conectar con cámaras y NVR de la red local.</string>
<key>UTExportedTypeDeclarations</key><array><dict>
<key>UTTypeIdentifier</key><string>local.johann.Iris.config</string>
<key>UTTypeDescription</key><string>Configuración de Iris</string>
<key>UTTypeConformsTo</key><array><string>public.data</string></array>
<key>UTTypeTagSpecification</key><dict><key>public.filename-extension</key><array><string>iris</string></array></dict>
</dict></array>
<key>CFBundleDocumentTypes</key><array><dict>
<key>CFBundleTypeName</key><string>Configuración de Iris</string>
<key>CFBundleTypeRole</key><string>Viewer</string>
<key>CFBundleTypeIconFile</key><string>AppIcon</string>
<key>LSHandlerRank</key><string>Owner</string>
<key>LSItemContentTypes</key><array><string>local.johann.Iris.config</string></array>
</dict></array>
</dict></plist>
PLIST
codesign --force --sign - "$APP"
echo "$APP"
