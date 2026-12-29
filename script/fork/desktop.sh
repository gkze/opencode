#!/usr/bin/env bash
# Run from packages/desktop in a disposable checkout, after checking the CLI manifest.
set -euo pipefail
[[ ${OPENCODE_FORK:-} == 1 && ${OPENCODE_CHANNEL:-} == dev ]] || exit 1
case "$ARCH" in
  arm64) cpu=arm64; target=aarch64-apple-darwin ;;
  x64) cpu=x86_64; target=x86_64-apple-darwin ;;
  *) exit 1 ;;
esac
export OPENCODE_RUNE_VERSION=${OPENCODE_VERSION:?} OPENCODE_RUNE_BUILD_CHANNEL=dev
export OPENCODE_RUNE_BUNDLE_ID=io.github.gkze.opencode OPENCODE_RUNE_URL_SCHEME=opencode-gkze
export OPENCODE_RUNE_TARGET=$target OPENCODE_RUNE_PROFILE=release-thin
export OPENCODE_RUNE_CLI_BIN="$PWD/../cli/dist/$CLI/bin/opencode"
[[ $(lipo -archs "$OPENCODE_RUNE_CLI_BIN") == "$cpu" ]]
chmod +x "$OPENCODE_RUNE_CLI_BIN"
rustup target add "$target"
sh apps/desktop/scripts/set-crate-version.sh "$PWD" "$OPENCODE_VERSION"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
bash apps/desktop/scripts/build-app.sh "$out"
app="$out/OpenCode Dev.app"
plist="$app/Contents/Info.plist"
cli="$app/Contents/Resources/opencode-cli"
[[ $(plutil -extract CFBundleIdentifier raw "$plist") == "$OPENCODE_RUNE_BUNDLE_ID" ]]
[[ $(plutil -extract CFBundleShortVersionString raw "$plist") == "$OPENCODE_VERSION" ]]
[[ $(lipo -archs "$app/Contents/MacOS/OpenCode Dev") == "$cpu" ]]
# macOS draws Liquid Glass window controls only for apps linked against the macOS 26 SDK or newer.
sdk=$(vtool -show-build "$app/Contents/MacOS/OpenCode Dev" | awk '$1 == "sdk" { print $2 }')
((${sdk%%.*} >= 26)) || { echo "Linked against the macOS $sdk SDK; Liquid Glass needs 26 or newer" >&2; exit 1; }
[[ $(lipo -archs "$cli") == "$cpu" && $(cat "$cli.version") == "$OPENCODE_VERSION" ]]
codesign --verify --deep --strict "$app"
if [[ $(uname -m) == "$cpu" ]]; then
  [[ $("$cli" --version) == "opencode v$OPENCODE_VERSION" ]]
  OPENCODE_RUNE_SMOKE_HEADLESS=1 sh apps/desktop/scripts/smoke-app.sh "$app"
fi
mkdir -p dist
base="dist/opencode-desktop-mac-$ARCH"
ditto -c -k --keepParent --norsrc "$app" "$base.zip"
# hdiutil fails now and then on hosted runners, so retry it, with its errors shown, before losing an hour's build.
for attempt in 1 2 3 4 5; do
  hdiutil create -ov -format UDZO -volname 'OpenCode Dev' -srcfolder "$app" "$base.dmg" &&
    hdiutil verify "$base.dmg" && break
  ((attempt < 5)) || exit 1
  sleep $((attempt * 10))
done
