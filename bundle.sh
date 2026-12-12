#!/bin/sh
# Arma target/release/Limpiador.app y la abre. Hace falta una .app para darle
# Acceso total al disco a Limpiador: con cargo run, macOS se lo pide a la terminal.
set -e
cd "$(dirname "$0")"
cargo build --release

APP=target/release/Limpiador.app
mkdir -p "$APP/Contents/MacOS"
cp target/release/cleanmymackbook "$APP/Contents/MacOS/"
cat > "$APP/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.github.cleanmymackbook</string>
    <key>CFBundleName</key><string>Limpiador</string>
    <key>CFBundleDisplayName</key><string>Limpiador</string>
    <key>CFBundleExecutable</key><string>cleanmymackbook</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
# Firma local: sin firma, macOS no recuerda el permiso.
codesign --force --sign - "$APP"
open "$APP"
echo "$APP"
