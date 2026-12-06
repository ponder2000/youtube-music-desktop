#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
root=$PWD
target=aarch64-apple-darwin
output="$root/target/bundle"
bundle_id=local.musicwindow.desktop
build=(+1.100.1 build --locked --release --bin music-window
    --target "$target" --target-dir "$root/target")
case "${1-}:$#" in
    :0) ;;
    --fixture:1)
        output="$root/target/fixture-bundle"
        bundle_id=local.musicwindow.desktop.fixture
        build+=(--features fixture)
        ;;
    *) echo "Usage: $0 [--fixture]" >&2; exit 2 ;;
esac

name="Youtube Music.app"
app="$output/$name"
lock="$root/target/.music-window-package-lock"
mkdir -p "$output"
if ! mkdir "$lock"; then
    echo "Packaging lock exists: $lock" >&2
    exit 1
fi

stage=
cleanup() {
    if [[ -n $stage ]]; then
        if [[ -d $stage/previous && ! -e $app ]]; then
            mv "$stage/previous" "$app" || return
        fi
        rm -rf "$stage"
    fi
    rmdir "$lock"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
stage=$(mktemp -d "$output/.stage.XXXXXXXX")

if [[ -e $app || -L $app ]]; then
    if [[ -L $app ||
        $(plutil -extract MusicWindowPackageOwner raw "$app/Contents/Info.plist" 2>/dev/null) != "$bundle_id" ]]; then
        echo "Refusing to replace an unrecognized bundle: $app" >&2
        exit 1
    fi
    find "$app" -mindepth 1 -print0 > "$stage/previous-entries"
    while IFS= read -r -d '' entry; do
        if [[ ! -L $entry ]]; then
            case "${entry#"$app"/}" in
                Contents|Contents/Info.plist|Contents/MacOS|Contents/MacOS/music-window|\
                Contents/Resources|Contents/Resources/MusicWindow.icns|\
                Contents/_CodeSignature|Contents/_CodeSignature/CodeResources) continue ;;
            esac
        fi
        echo "Refusing to remove unexpected bundle entry: $entry" >&2
        exit 1
    done < "$stage/previous-entries"
fi

export MACOSX_DEPLOYMENT_TARGET=14.0
cargo "${build[@]}"

fresh="$stage/$name"
exe="$fresh/Contents/MacOS/music-window"
plist="$fresh/Contents/Info.plist"
mkdir -p "$(dirname "$exe")" "$fresh/Contents/Resources"
install -m 755 "$root/target/$target/release/music-window" "$exe"
install -m 644 packaging/Info.plist "$plist"
install -m 644 packaging/MusicWindow.icns "$fresh/Contents/Resources/MusicWindow.icns"
plutil -insert MusicWindowPackageOwner -string "$bundle_id" "$plist"
if [[ ${1-} == --fixture ]]; then
    plutil -replace CFBundleIdentifier -string "$bundle_id" "$plist"
    plutil -insert NSAppTransportSecurity -json '{"NSAllowsLocalNetworking":true}' "$plist"
fi

plutil -lint "$plist"
if [[ $(plutil -extract LSMinimumSystemVersion raw "$plist") != "$MACOSX_DEPLOYMENT_TARGET" ]]; then
    echo "Expected LSMinimumSystemVersion $MACOSX_DEPLOYMENT_TARGET" >&2
    exit 1
fi
if [[ $(xcrun lipo -archs "$exe") != arm64 ]]; then
    echo "Expected an ARM64-only executable: $exe" >&2
    exit 1
fi
if ! xcrun vtool -show-build "$exe" | awk -v minos="$MACOSX_DEPLOYMENT_TARGET" '
    $1 == "platform" { platform = $2 }
    $1 == "minos" && $2 == minos && platform == "MACOS" { found = 1 }
    END { exit !found }
'; then
    echo "Expected Mach-O deployment target macOS $MACOSX_DEPLOYMENT_TARGET" >&2
    exit 1
fi
codesign --force --sign - --timestamp=none "$fresh"
codesign --verify --strict --verbose=2 "$fresh"
codesign --display --verbose=2 "$fresh" 2>&1 | grep -Fx 'Signature=adhoc' > /dev/null

if [[ -d $app ]]; then
    mv "$app" "$stage/previous"
fi
mv "$fresh" "$app"
printf '%s\n' "$app"
