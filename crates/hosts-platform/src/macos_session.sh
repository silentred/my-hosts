# Passed by value from the running GUI to the system administrator prompt.
set -eu
umask 077
cd /
source_image=$1
bootstrap=$2
expected_digest=$3
byte_count=$4
gui_uid=$5

private_dir=$(/usr/bin/mktemp -d /private/tmp/com.my-hosts.session.XXXXXXXX)
trap '/bin/rm -rf "$private_dir"' EXIT
trap 'exit 1' HUP INT TERM
worker="$private_dir/my-hosts-session"

# Read the caller's file with the caller's permissions and cap the copy at
# the compiled-in size. The private copy stays non-executable until verified.
if [ "$(/usr/bin/id -u)" = "$gui_uid" ]; then
    /usr/bin/head -c "$byte_count" "$source_image"
else
    /usr/bin/sudo -n -u "#$gui_uid" -- /usr/bin/head -c "$byte_count" "$source_image"
fi > "$worker"
sum=$(/usr/bin/shasum -a 256 "$worker")
if [ "${sum%% *}" != "$expected_digest" ]; then
    echo '{"code":"helper_changed","message":"Embedded session worker failed integrity verification"}' >&2
    exit 1
fi
/bin/chmod 0500 "$worker"
"$worker" "$bootstrap"
