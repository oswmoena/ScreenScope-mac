#!/usr/bin/env bash
# Empaqueta ScreenScope como app de macOS: target/ScreenScope.app
#
# Uso:
#   scripts/bundle.sh            # .app (firma ad-hoc)
#   scripts/bundle.sh --dmg      # .app + .dmg para publicar en GitHub Releases
#
# Variables opcionales:
#   SIGN_IDENTITY="Nombre del certificado"  # firma estable (recomendado, ver README)
#   UNIVERSAL=1                             # binario Apple Silicon + Intel (requiere
#                                           # `rustup target add x86_64-apple-darwin`)
set -euo pipefail
cd "$(dirname "$0")/.."

APP_NAME="ScreenScope"
BUNDLE_ID="com.fullmetallabs.screenscope"
VERSION="$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
APP="target/${APP_NAME}.app"
IDENTITY="${SIGN_IDENTITY:--}"

echo "==> Compilando ScreenScope ${VERSION} (release)"
if [[ "${UNIVERSAL:-0}" == "1" ]]; then
  cargo build --release --target aarch64-apple-darwin
  cargo build --release --target x86_64-apple-darwin
  mkdir -p target/universal
  lipo -create -output target/universal/screenscope-mac \
    target/aarch64-apple-darwin/release/screenscope-mac \
    target/x86_64-apple-darwin/release/screenscope-mac
  BIN="target/universal/screenscope-mac"
  ARCH="universal"
else
  cargo build --release
  BIN="target/release/screenscope-mac"
  ARCH="$(uname -m)"
fi

echo "==> Creando ${APP}"
rm -rf "${APP}"
mkdir -p "${APP}/Contents/MacOS" "${APP}/Contents/Resources"
cp "${BIN}" "${APP}/Contents/MacOS/${APP_NAME}"

echo "==> Generando ícono"
ICONSET="target/AppIcon.iconset"
rm -rf "${ICONSET}" && mkdir -p "${ICONSET}"
cargo run --quiet --release --example make_icon -- target/AppIcon-1024.png >/dev/null
for size in 16 32 128 256 512; do
  sips -z "${size}" "${size}" target/AppIcon-1024.png --out "${ICONSET}/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "${double}" "${double}" target/AppIcon-1024.png --out "${ICONSET}/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "${ICONSET}" -o "${APP}/Contents/Resources/AppIcon.icns"

cat > "${APP}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>               <string>${APP_NAME}</string>
  <key>CFBundleDisplayName</key>        <string>${APP_NAME}</string>
  <key>CFBundleIdentifier</key>         <string>${BUNDLE_ID}</string>
  <key>CFBundleVersion</key>            <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key> <string>${VERSION}</string>
  <key>CFBundleExecutable</key>         <string>${APP_NAME}</string>
  <key>CFBundleIconFile</key>           <string>AppIcon</string>
  <key>CFBundlePackageType</key>        <string>APPL</string>
  <key>CFBundleDevelopmentRegion</key>  <string>es</string>
  <key>LSMinimumSystemVersion</key>     <string>14.0</string>
  <!-- App de barra de menú: sin ícono en el Dock -->
  <key>LSUIElement</key>                <true/>
  <key>NSHighResolutionCapable</key>    <true/>
  <key>NSHumanReadableCopyright</key>   <string>© 2026 Full Metal Labs</string>
  <key>NSScreenCaptureUsageDescription</key>
  <string>ScreenScope necesita ver la pantalla para hacer capturas.</string>
</dict>
</plist>
PLIST
plutil -lint "${APP}/Contents/Info.plist" >/dev/null

echo "==> Firmando (identidad: ${IDENTITY})"
codesign --force --options runtime --timestamp=none --sign "${IDENTITY}" "${APP}"
codesign --verify --strict "${APP}"

if [[ "${1:-}" == "--dmg" ]]; then
  DMG="target/${APP_NAME}-${VERSION}-macos-${ARCH}.dmg"
  echo "==> Creando ${DMG}"
  STAGE="target/dmg-stage"
  rm -rf "${STAGE}" "${DMG}" && mkdir -p "${STAGE}"
  cp -R "${APP}" "${STAGE}/"
  ln -s /Applications "${STAGE}/Applications"
  # hdiutil a veces falla con "Resource busy" (sobre todo en CI): reintentar.
  for attempt in 1 2 3; do
    if hdiutil create -volname "${APP_NAME}" -srcfolder "${STAGE}" -ov -format UDZO "${DMG}" >/dev/null; then
      break
    fi
    [[ $attempt == 3 ]] && { echo "hdiutil falló 3 veces" >&2; exit 1; }
    sleep 5
  done
  rm -rf "${STAGE}"
  echo "    ${DMG}"
fi

echo "==> Listo: ${APP}"
