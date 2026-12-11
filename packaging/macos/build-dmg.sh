#!/bin/sh
set -eu

stage=${1:?usage: build-dmg.sh <stage-directory> <output.dmg>}
output=${2:?usage: build-dmg.sh <stage-directory> <output.dmg>}
app="$stage/My Hosts.app"
applications="$stage/Applications"

[ -d "$app/Contents/MacOS" ] || {
    echo "my-hosts: staged application is missing: $app" >&2
    exit 1
}
[ -f "$app/Contents/Resources/MyHosts.icns" ] || {
    echo "my-hosts: staged application icon is missing" >&2
    exit 1
}
if [ ! -L "$applications" ] || [ "$(readlink "$applications")" != /Applications ]; then
    echo "my-hosts: staged Applications link is missing or unsafe" >&2
    exit 1
fi
if [ -e "$output" ] || [ -L "$output" ]; then
    echo "my-hosts: output already exists: $output" >&2
    exit 1
fi

entry_count=$(find "$stage" -mindepth 1 -maxdepth 1 -print | wc -l | tr -d ' ')
[ "$entry_count" = 2 ] || {
    echo "my-hosts: stage must contain only My Hosts.app and Applications" >&2
    exit 1
}

output_parent=$(dirname "$output")
mkdir -p "$output_parent"

codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

work=$(mktemp -d "$output_parent/.my-hosts-dmg.XXXXXX")
mountpoint="$work/mount"
mkdir "$mountpoint"
attached=0
cleanup() {
    if [ "$attached" -eq 1 ]; then
        hdiutil detach -quiet "$mountpoint" || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

# Set the HFS+ Finder open-folder field so opening the DMG presents the drag targets.
stage=$(cd "$stage" && pwd -P)
hdiutil makehybrid -quiet -hfs -hfs-volume-name "My Hosts" -hfs-openfolder "$stage" \
    -o "$work/layout.dmg" "$stage"
# makehybrid adds FinderInfo attributes inside the signed bundle. Clear them
# on the staging volume while retaining its Finder open-folder setting.
hdiutil attach -quiet -readwrite -nobrowse -mountpoint "$mountpoint" "$work/layout.dmg"
attached=1
xattr -cr "$mountpoint/My Hosts.app"
hdiutil detach -quiet "$mountpoint"
attached=0
mkdir -p "$mountpoint"
hdiutil convert -quiet "$work/layout.dmg" -format UDZO -o "$work/My Hosts.dmg"
hdiutil verify -quiet "$work/My Hosts.dmg"
hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mountpoint" "$work/My Hosts.dmg"
attached=1
[ -d "$mountpoint/My Hosts.app" ]
[ -L "$mountpoint/Applications" ]
[ "$(readlink "$mountpoint/Applications")" = /Applications ]
codesign --verify --deep --strict "$mountpoint/My Hosts.app"
hdiutil detach -quiet "$mountpoint"
attached=0
ln "$work/My Hosts.dmg" "$output"
