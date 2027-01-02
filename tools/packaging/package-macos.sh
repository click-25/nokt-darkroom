#!/usr/bin/env bash
# Builds and packages Nokt.app and a compressed .dmg for macOS.
#
# Usage:
#   ./tools/packaging/package-macos.sh [options]
#
# Options:
#   --target <aarch64-apple-darwin|x86_64-apple-darwin|universal>
#   --skip-build               Reuse an already-built binary (requires single target or --binary)
#   --binary <path>            Explicit path to nokt-app executable
#   --output-dir <dir>         Output directory (default: <repo>/dist)
#   --include-codecs <dir>     Opt-in: bundle external codec tools into Contents/MacOS/codecs
#   --sign-identity <id>       Developer ID Application identity (defaults to $APPLE_SIGN_IDENTITY)
#   --notarize                 Notarize & staple .dmg via xcrun notarytool
#   --skip-dmg                 Assemble Nokt.app only (skip .dmg creation)
#   -h, --help                 Show this help message

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

HOST_ARCH="$(uname -m)"
if [[ "${HOST_ARCH}" == "arm64" ]]; then
  TARGET="aarch64-apple-darwin"
else
  TARGET="x86_64-apple-darwin"
fi

SKIP_BUILD=0
SKIP_DMG=0
BINARY_PATH=""
OUTPUT_DIR="${REPO_ROOT}/dist"
INCLUDE_CODECS_DIR=""
SIGN_IDENTITY="${APPLE_SIGN_IDENTITY:-}"
DO_NOTARIZE=0

usage() {
  sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)
      TARGET="$2"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --binary)
      BINARY_PATH="$2"
      shift 2
      ;;
    --output-dir)
      OUTPUT_DIR="$2"
      shift 2
      ;;
    --include-codecs)
      INCLUDE_CODECS_DIR="$2"
      shift 2
      ;;
    --sign-identity)
      SIGN_IDENTITY="$2"
      shift 2
      ;;
    --notarize)
      DO_NOTARIZE=1
      shift
      ;;
    --skip-dmg)
      SKIP_DMG=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

read_workspace_version() {
  awk '
    /^\[workspace\.package\]/ { in_section = 1; next }
    /^\[/ && in_section { exit }
    in_section && /^[[:space:]]*version[[:space:]]*=/ {
      split($0, fields, /"/); print fields[2]; exit
    }
  ' "${REPO_ROOT}/Cargo.toml"
}

VERSION="$(read_workspace_version)"
if [[ -z "${VERSION}" ]]; then
  echo "Failed to read [workspace.package] version from ${REPO_ROOT}/Cargo.toml" >&2
  exit 1
fi

case "${TARGET}" in
  aarch64-apple-darwin) ARCH_LABEL="arm64" ;;
  x86_64-apple-darwin)  ARCH_LABEL="x64" ;;
  universal)            ARCH_LABEL="universal" ;;
  *)
    echo "Unsupported --target '${TARGET}'. Expected aarch64-apple-darwin, x86_64-apple-darwin, or universal." >&2
    exit 1
    ;;
esac

echo "Packaging Nokt v${VERSION} for macOS (${ARCH_LABEL})..."

mkdir -p "${OUTPUT_DIR}"
APP_DIR="${OUTPUT_DIR}/Nokt.app"
rm -rf "${APP_DIR}"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources/licenses"

if [[ "${SKIP_BUILD}" -eq 0 ]]; then
  if [[ "${TARGET}" == "universal" ]]; then
    echo "Building arm64 and x86_64 release binaries..."
    (cd "${REPO_ROOT}" && cargo build --release -p nokt-app --target aarch64-apple-darwin)
    (cd "${REPO_ROOT}" && cargo build --release -p nokt-app --target x86_64-apple-darwin)
    lipo -create \
      "${REPO_ROOT}/target/aarch64-apple-darwin/release/nokt-app" \
      "${REPO_ROOT}/target/x86_64-apple-darwin/release/nokt-app" \
      -output "${APP_DIR}/Contents/MacOS/Nokt"
  else
    echo "Building release binary for ${TARGET}..."
    (cd "${REPO_ROOT}" && cargo build --release -p nokt-app --target "${TARGET}")
    cp "${REPO_ROOT}/target/${TARGET}/release/nokt-app" "${APP_DIR}/Contents/MacOS/Nokt"
  fi
else
  if [[ -z "${BINARY_PATH}" ]]; then
    if [[ -f "${REPO_ROOT}/target/${TARGET}/release/nokt-app" ]]; then
      BINARY_PATH="${REPO_ROOT}/target/${TARGET}/release/nokt-app"
    else
      BINARY_PATH="${REPO_ROOT}/target/release/nokt-app"
    fi
  fi
  if [[ ! -f "${BINARY_PATH}" ]]; then
    echo "Release binary not found at ${BINARY_PATH}" >&2
    exit 1
  fi
  cp "${BINARY_PATH}" "${APP_DIR}/Contents/MacOS/Nokt"
fi

chmod +x "${APP_DIR}/Contents/MacOS/Nokt"
cp "${REPO_ROOT}/crates/nokt-app/assets/Nokt.icns" "${APP_DIR}/Contents/Resources/Nokt.icns"

for doc in README.md LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES.md; do
  cp "${REPO_ROOT}/${doc}" "${APP_DIR}/Contents/Resources/licenses/${doc}"
done
cp "${REPO_ROOT}/licenses/LGPL-2.1.txt" "${APP_DIR}/Contents/Resources/licenses/rawler-LGPL-2.1.txt"
cp "${REPO_ROOT}/licenses/Slint-Royalty-free-2.0.md" "${APP_DIR}/Contents/Resources/licenses/Slint-Royalty-free-2.0.md"
cp "${REPO_ROOT}/crates/nokt-raw/data/COPYING.CC_BY-SA_3.0" "${APP_DIR}/Contents/Resources/licenses/Lensfun-COPYING.CC_BY-SA_3.0"
cp "${REPO_ROOT}/crates/nokt-raw/data/README.md" "${APP_DIR}/Contents/Resources/licenses/Lensfun-README.md"
cp "${REPO_ROOT}/crates/nokt-app/ui/icons/LICENSE" "${APP_DIR}/Contents/Resources/licenses/Lucide-LICENSE"

if [[ -n "${INCLUDE_CODECS_DIR}" ]]; then
  if [[ ! -d "${INCLUDE_CODECS_DIR}" ]]; then
    echo "Codecs directory not found: ${INCLUDE_CODECS_DIR}" >&2
    exit 1
  fi
  echo "WARNING: Bundling external codecs from ${INCLUDE_CODECS_DIR}." >&2
  echo "WARNING: Verify all GPL/LGPL obligations in THIRD_PARTY_NOTICES.md before redistributing." >&2
  mkdir -p "${APP_DIR}/Contents/MacOS/codecs"
  cp -R "${INCLUDE_CODECS_DIR}/." "${APP_DIR}/Contents/MacOS/codecs/"
fi

# Verify default bundle never ships unverified AI models, ONNX Runtime, or unintended external codecs.
for req in README.md LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES.md rawler-LGPL-2.1.txt Slint-Royalty-free-2.0.md Lensfun-COPYING.CC_BY-SA_3.0 Lensfun-README.md Lucide-LICENSE; do
  if [[ ! -f "${APP_DIR}/Contents/Resources/licenses/${req}" ]]; then
    echo "Release compliance check failed: missing license file ${req}" >&2
    exit 1
  fi
done
if find "${APP_DIR}" \( -type d -name 'models' -o -name '*.onnx' -o -name '*.onnx.data' -o -name '*.ort' -o -name 'libonnxruntime*' \) | grep -q .; then
  echo "Release compliance check failed: unexpected AI model or ONNX Runtime file inside ${APP_DIR}" >&2
  exit 1
fi
if [[ -z "${INCLUDE_CODECS_DIR}" ]]; then
  if [[ -d "${APP_DIR}/Contents/MacOS/codecs" ]] || find "${APP_DIR}" \( -name 'dcraw_emu' -o -name 'magick' -o -name 'heif-enc' \) | grep -q .; then
    echo "Release compliance check failed: unexpected external codec binary inside ${APP_DIR} without --include-codecs" >&2
    exit 1
  fi
fi

cat > "${APP_DIR}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Nokt</string>
  <key>CFBundleExecutable</key>
  <string>Nokt</string>
  <key>CFBundleIconFile</key>
  <string>Nokt.icns</string>
  <key>CFBundleIdentifier</key>
  <string>app.nokt.darkroom</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Nokt</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.photography</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Camera RAW Image</string>
      <key>CFBundleTypeRole</key>
      <string>Editor</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>nef</string>
        <string>nrw</string>
        <string>dng</string>
        <string>arw</string>
        <string>sr2</string>
        <string>srf</string>
        <string>cr2</string>
        <string>crw</string>
        <string>cr3</string>
        <string>raf</string>
        <string>orf</string>
        <string>rw2</string>
        <string>pef</string>
        <string>srw</string>
        <string>iiq</string>
        <string>3fr</string>
        <string>mrw</string>
        <string>mos</string>
        <string>x3f</string>
      </array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Standard and Modern Photo</string>
      <key>CFBundleTypeRole</key>
      <string>Editor</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>jpg</string>
        <string>jpeg</string>
        <string>png</string>
        <string>tif</string>
        <string>tiff</string>
        <string>webp</string>
        <string>heic</string>
        <string>heif</string>
        <string>avif</string>
        <string>jxl</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
EOF

if command -v codesign >/dev/null 2>&1; then
  if [[ -n "${SIGN_IDENTITY}" ]]; then
    echo "Code-signing Nokt.app with Hardened Runtime (${SIGN_IDENTITY})..."
    if [[ -d "${APP_DIR}/Contents/MacOS/codecs" ]]; then
      find "${APP_DIR}/Contents/MacOS/codecs" -type f \( -perm -111 -o -name "*.dylib" \) -print0 | \
        while IFS= read -r -d '' bin; do
          codesign --force --options runtime --timestamp --sign "${SIGN_IDENTITY}" "${bin}"
        done
    fi
    codesign --force --options runtime --timestamp --sign "${SIGN_IDENTITY}" "${APP_DIR}"
    codesign --verify --deep --strict --verbose=2 "${APP_DIR}"
  else
    echo "No APPLE_SIGN_IDENTITY set; applying ad-hoc signature for local execution..."
    codesign --force --deep --sign - "${APP_DIR}"
  fi
fi

if [[ "${SKIP_DMG}" -eq 1 ]]; then
  echo "Assembled ${APP_DIR} (--skip-dmg)."
  exit 0
fi

DMG_SUFFIX="macos-${ARCH_LABEL}"
if [[ -n "${INCLUDE_CODECS_DIR}" ]]; then
  DMG_SUFFIX="${DMG_SUFFIX}-with-codecs"
fi
DMG_PATH="${OUTPUT_DIR}/Nokt-${VERSION}-${DMG_SUFFIX}.dmg"
DMG_STAGE="$(mktemp -d)"
trap 'rm -rf "${DMG_STAGE}"' EXIT

cp -R "${APP_DIR}" "${DMG_STAGE}/Nokt.app"
ln -s /Applications "${DMG_STAGE}/Applications"
cp "${REPO_ROOT}/THIRD_PARTY_NOTICES.md" "${DMG_STAGE}/THIRD_PARTY_NOTICES.md"

rm -f "${DMG_PATH}"
echo "Creating compressed disk image: ${DMG_PATH}"
# Allow room for filesystem metadata and temporary copies during image creation.
STAGE_KIB="$(du -sk "${DMG_STAGE}" | awk '{print $1}')"
IMAGE_MIB=$((STAGE_KIB / 1024 + 128))
hdiutil create \
  -fs HFS+ \
  -size "${IMAGE_MIB}m" \
  -volname "Nokt ${VERSION}" \
  -srcfolder "${DMG_STAGE}" \
  -ov \
  -format UDZO \
  "${DMG_PATH}"

if [[ -n "${SIGN_IDENTITY}" ]] && command -v codesign >/dev/null 2>&1; then
  echo "Signing disk image..."
  codesign --force --timestamp --sign "${SIGN_IDENTITY}" "${DMG_PATH}"
fi

if [[ "${DO_NOTARIZE}" -eq 1 ]]; then
  if [[ -z "${SIGN_IDENTITY}" ]]; then
    echo "--notarize requires --sign-identity or APPLE_SIGN_IDENTITY." >&2
    exit 1
  fi
  echo "Submitting ${DMG_PATH} for Apple notarization..."
  if [[ -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
    xcrun notarytool submit "${DMG_PATH}" --keychain-profile "${APPLE_NOTARY_PROFILE}" --wait
  elif [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
    xcrun notarytool submit "${DMG_PATH}" \
      --apple-id "${APPLE_ID}" \
      --team-id "${APPLE_TEAM_ID}" \
      --password "${APPLE_APP_PASSWORD}" \
      --wait
  else
    echo "Set APPLE_NOTARY_PROFILE or APPLE_ID + APPLE_TEAM_ID + APPLE_APP_PASSWORD for notarization." >&2
    exit 1
  fi
  xcrun stapler staple "${DMG_PATH}"
fi

(cd "${OUTPUT_DIR}" && shasum -a 256 "$(basename "${DMG_PATH}")" > "$(basename "${DMG_PATH}").sha256")
cat "${DMG_PATH}.sha256"
echo "macOS packaging complete."
