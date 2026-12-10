#!/bin/sh

legacy_bundle_path() {
    printf '%s/Applications/My Hosts.app' "$1"
}

protected_directory_path() {
    printf '%s/Library/Application Support/My Hosts' "$1"
}

verify_no_extended_acl() {
    acl_lines=$(/bin/ls -lde "$1" | /usr/bin/wc -l | /usr/bin/tr -d ' ')
    [ "$acl_lines" = "1" ]
}

verify_owned_directory() {
    directory=$1
    expected_uid=$2

    [ -d "$directory" ] || return 1
    [ ! -L "$directory" ] || return 1
    [ "$(/usr/bin/stat -f '%u' "$directory")" = "$expected_uid" ] || return 1
    mode=$(/usr/bin/stat -f '%OLp' "$directory")
    [ $((0$mode & 022)) -eq 0 ] || return 1
    verify_no_extended_acl "$directory"
}

verify_legacy_bundle() {
    bundle=$1
    expected_uid=$2
    plist="$bundle/Contents/Info.plist"

    [ -d "$bundle" ] || return 1
    [ ! -L "$bundle" ] || return 1
    [ "$(/usr/bin/stat -f '%u' "$bundle")" = "$expected_uid" ] || return 1
    mode=$(/usr/bin/stat -f '%OLp' "$bundle")
    [ $((0$mode & 022)) -eq 0 ] || return 1
    verify_no_extended_acl "$bundle" || return 1
    verify_owned_directory "$bundle/Contents" "$expected_uid" || return 1
    [ -f "$plist" ] || return 1
    [ ! -L "$plist" ] || return 1
    [ "$(/usr/bin/stat -f '%u' "$plist")" = "$expected_uid" ] || return 1
    mode=$(/usr/bin/stat -f '%OLp' "$plist")
    [ $((0$mode & 022)) -eq 0 ] || return 1
    verify_no_extended_acl "$plist" || return 1
    [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist" 2>/dev/null)" = "com.my-hosts.desktop" ]
}

migrate_legacy_bundle() {
    target_root=$1
    expected_uid=$2
    legacy=$(legacy_bundle_path "$target_root")
    protected_directory=$(protected_directory_path "$target_root")
    protected_bundle="$protected_directory/My Hosts.app"
    backup="$protected_directory/Legacy My Hosts.app"
    expected_link='../Library/Application Support/My Hosts/My Hosts.app'

    [ "${target_root#/}" != "$target_root" ] || {
        echo "my-hosts: target root must be absolute" >&2
        return 1
    }
    verify_owned_directory "$target_root" "$expected_uid" || {
        echo "my-hosts: unsafe target volume root" >&2
        return 1
    }
    verify_owned_directory "$target_root/Library" "$expected_uid" || {
        echo "my-hosts: unsafe Library directory" >&2
        return 1
    }
    verify_owned_directory "$target_root/Library/Application Support" "$expected_uid" || {
        echo "my-hosts: unsafe Application Support directory" >&2
        return 1
    }
    [ ! -L "$protected_directory" ] || {
        echo "my-hosts: refusing symlink at protected application directory" >&2
        return 1
    }
    if [ -e "$protected_directory" ]; then
        verify_owned_directory "$protected_directory" "$expected_uid" || {
            echo "my-hosts: unsafe protected application directory" >&2
            return 1
        }
    fi
    [ ! -L "$protected_bundle" ] || {
        echo "my-hosts: refusing symlink at protected bundle destination" >&2
        return 1
    }
    if [ -e "$protected_bundle" ]; then
        verify_owned_directory "$protected_bundle" "$expected_uid" || {
            echo "my-hosts: unsafe protected bundle destination" >&2
            return 1
        }
    fi

    if [ -L "$legacy" ]; then
        [ "$(/usr/bin/readlink "$legacy")" = "$expected_link" ] || {
            echo "my-hosts: refusing unexpected /Applications/My Hosts.app symlink" >&2
            return 1
        }
        return 0
    fi
    [ -e "$legacy" ] || return 0

    verify_legacy_bundle "$legacy" "$expected_uid" || {
        echo "my-hosts: refusing unrecognized or unsafe legacy My Hosts.app" >&2
        return 1
    }
    [ ! -e "$backup" ] && [ ! -L "$backup" ] || {
        echo "my-hosts: refusing to overwrite Legacy My Hosts.app" >&2
        return 1
    }
    if [ -e "$protected_directory" ]; then
        :
    else
        /usr/bin/install -d -o "$expected_uid" -g "$(/usr/bin/stat -f '%g' "$target_root/Library")" -m 0755 "$protected_directory" || return 1
    fi

    /bin/mv -n "$legacy" "$backup" || return 1
    [ ! -e "$legacy" ] && [ ! -L "$legacy" ] && [ -d "$backup" ]
}
