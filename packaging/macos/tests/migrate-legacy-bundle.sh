#!/bin/sh
set -eu

repository=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd -P)
. "$repository/packaging/macos/scripts/migrate-legacy-bundle.sh"

fixture=$(mktemp -d "${TMPDIR:-/tmp}/my-hosts-migration.XXXXXX")
trap 'rm -rf "$fixture"' EXIT HUP INT TERM
uid=$(id -u)
gid=$(id -g)
mkdir -p "$fixture/Applications" "$fixture/Library/Application Support"
chmod 0755 "$fixture/Library" "$fixture/Library/Application Support"

make_legacy_bundle() {
    mkdir -p "$fixture/Applications/My Hosts.app/Contents"
    chmod 0755 "$fixture/Applications/My Hosts.app"
    cp "$repository/crates/xtask/fixtures/MyHosts-Info.plist" \
        "$fixture/Applications/My Hosts.app/Contents/Info.plist"
}

make_legacy_bundle
migrate_legacy_bundle "$fixture" "$uid"
[ -d "$fixture/Library/Application Support/My Hosts/Legacy My Hosts.app" ]
[ ! -e "$fixture/Applications/My Hosts.app" ]

make_legacy_bundle
if migrate_legacy_bundle "$fixture" "$uid"; then
    echo "existing legacy backup was overwritten" >&2
    exit 1
fi
mv "$fixture/Applications/My Hosts.app" "$fixture/Applications/duplicate-legacy"

ln -s '../Library/Application Support/My Hosts/My Hosts.app' \
    "$fixture/Applications/My Hosts.app"
migrate_legacy_bundle "$fixture" "$uid"

mv "$fixture/Applications/My Hosts.app" "$fixture/Applications/expected-link"
ln -s '/tmp/unexpected' "$fixture/Applications/My Hosts.app"
if migrate_legacy_bundle "$fixture" "$uid"; then
    echo "unexpected symlink was accepted" >&2
    exit 1
fi
mv "$fixture/Applications/My Hosts.app" "$fixture/Applications/rejected-link"

mkdir -p "$fixture/Applications/My Hosts.app/Contents"
cp "$repository/crates/xtask/fixtures/Unexpected-Info.plist" \
    "$fixture/Applications/My Hosts.app/Contents/Info.plist"
chmod 0755 "$fixture/Applications/My Hosts.app"
if migrate_legacy_bundle "$fixture" "$uid"; then
    echo "unexpected bundle identifier was accepted" >&2
    exit 1
fi

unsafe_fixture="$fixture/unsafe-destination"
mkdir -p "$unsafe_fixture/Applications" "$unsafe_fixture/Library/Application Support"
chmod 0755 "$unsafe_fixture" "$unsafe_fixture/Library"
chmod 0777 "$unsafe_fixture/Library/Application Support"
if migrate_legacy_bundle "$unsafe_fixture" "$uid"; then
    echo "unsafe destination was accepted without a launch entry" >&2
    exit 1
fi

acl_fixture="$fixture/acl-destination"
mkdir -p "$acl_fixture/Applications" "$acl_fixture/Library/Application Support"
chmod 0755 "$acl_fixture" "$acl_fixture/Library" "$acl_fixture/Library/Application Support"
/bin/chmod +a "everyone allow write" "$acl_fixture/Library/Application Support"
if migrate_legacy_bundle "$acl_fixture" "$uid"; then
    echo "destination extended ACL was accepted" >&2
    exit 1
fi

printf 'macOS legacy migration fixture tests passed (uid=%s gid=%s)\n' "$uid" "$gid"
