#!/bin/bash

set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(cd "$script_dir/../.." && pwd -P)"
runner_source="$script_dir/macos_ax_runner.m"
stable_driver="$repo_root/target/native-e2e/macos-ax-runner"
e2e_cargo_target="$repo_root/target/native-e2e/cargo-target"
desktop_manifest="$repo_root/crates/hosts-desktop/Cargo.toml"
timeout_seconds="${MY_HOSTS_E2E_TIMEOUT:-20}"
mode="run"

usage() {
  printf 'usage: %s [--check|--self-check|--preflight]\n' "$0" >&2
}

if [[ $# -gt 1 ]]; then
  usage
  exit 64
fi
if [[ $# -eq 1 ]]; then
  case "$1" in
    --check|--self-check) mode="check" ;;
    --preflight) mode="preflight" ;;
    *) usage; exit 64 ;;
  esac
fi

if [[ "$(uname -s)" != "Darwin" ]]; then
  printf 'macOS E2E harness requires macOS\n' >&2
  exit 69
fi

for command in xcrun clang cargo codesign; do
  if ! command -v "$command" >/dev/null 2>&1; then
    printf 'required command not found: %s\n' "$command" >&2
    exit 69
  fi
done

compile_driver() {
  local output="$1"
  mkdir -p "$(dirname "$output")"
  xcrun clang \
    -fobjc-arc \
    -framework AppKit \
    -framework ApplicationServices \
    "$runner_source" \
    -o "$output"
  codesign --force --sign - --identifier dev.my-hosts.ax-runner --timestamp=none "$output" >/dev/null
}

if [[ "$mode" == "check" ]]; then
  check_dir="$(mktemp -d "${TMPDIR:-/tmp}/my-hosts-e2e-check.XXXXXX")"
  trap 'rm -rf "$check_dir"' EXIT
  compile_driver "$check_dir/macos-ax-runner"
  "$check_dir/macos-ax-runner" --self-check
  printf 'macOS E2E harness self-check passed\n'
  exit 0
fi

if [[ ! -x "$stable_driver" || "$runner_source" -nt "$stable_driver" ]]; then
  compile_driver "$stable_driver"
fi

if [[ "$mode" == "preflight" ]]; then
  "$stable_driver" --preflight
  printf 'macOS E2E harness preflight passed\n'
  exit 0
fi

"$stable_driver" --preflight

run_dir="$(mktemp -d "${TMPDIR:-/tmp}/my-hosts-e2e.XXXXXX")"
fixture_root="$run_dir/fixture"
bundle="$run_dir/MyHostsE2E.app"
app_executable="$bundle/Contents/MacOS/MyHostsE2E"
app_pid=""
completed=0

cleanup() {
  local status=$?
  if [[ -n "$app_pid" ]]; then
    stop_app || true
  fi
  if [[ $status -eq 0 && $completed -eq 1 && "${MY_HOSTS_E2E_KEEP:-0}" != "1" ]]; then
    rm -rf "$run_dir"
  else
    printf 'macOS E2E artifacts preserved at %s\n' "$run_dir" >&2
    if [[ -f "$run_dir/app-first.log" ]]; then
      printf '%s\n' '--- first app log ---' >&2
      tail -n 80 "$run_dir/app-first.log" >&2 || true
    fi
    if [[ -f "$run_dir/driver-first.log" ]]; then
      printf '%s\n' '--- first AX driver log ---' >&2
      tail -n 80 "$run_dir/driver-first.log" >&2 || true
    fi
    if [[ -f "$run_dir/app-reopen.log" ]]; then
      printf '%s\n' '--- reopened app log ---' >&2
      tail -n 80 "$run_dir/app-reopen.log" >&2 || true
    fi
    if [[ -f "$run_dir/driver-reopen.log" ]]; then
      printf '%s\n' '--- reopened AX driver log ---' >&2
      tail -n 80 "$run_dir/driver-reopen.log" >&2 || true
    fi
  fi
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

stop_app() {
  local pid="$app_pid"
  [[ -n "$pid" ]] || return 0
  if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    local remaining=50
    while kill -0 "$pid" 2>/dev/null && [[ $remaining -gt 0 ]]; do
      sleep 0.1
      remaining=$((remaining - 1))
    done
    if kill -0 "$pid" 2>/dev/null; then
      kill -KILL "$pid" 2>/dev/null || true
    fi
  fi
  wait "$pid" 2>/dev/null || true
  app_pid=""
}

launch_app() {
  local log="$1"
  "$app_executable" --e2e-fixture-root "$fixture_root" >"$log" 2>&1 &
  app_pid=$!
}

mkdir -p "$fixture_root" "$bundle/Contents/MacOS"
printf '127.0.0.1 localhost\n' >"$fixture_root/current-hosts"

printf 'building hosts-desktop with the isolated e2e feature\n'
CARGO_TARGET_DIR="$e2e_cargo_target" cargo build \
  --manifest-path "$desktop_manifest" \
  --locked \
  --features e2e \
  --bin hosts-desktop
cp "$e2e_cargo_target/debug/hosts-desktop" "$app_executable"

mkdir -p "$bundle/Contents"
cat >"$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDisplayName</key><string>My Hosts E2E</string>
  <key>CFBundleExecutable</key><string>MyHostsE2E</string>
  <key>CFBundleIdentifier</key><string>dev.my-hosts.e2e</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>My Hosts E2E</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --deep --sign - --identifier dev.my-hosts.e2e --timestamp=none "$bundle" >/dev/null
codesign --verify --deep --strict "$bundle"

launch_app "$run_dir/app-first.log"
if ! "$stable_driver" \
  --pid "$app_pid" \
  --fixture-root "$fixture_root" \
  --tree-output "$run_dir/ax-tree-first.txt" \
  --timeout "$timeout_seconds" \
  --mode exercise >"$run_dir/driver-first.log" 2>&1; then
  exit 1
fi
stop_app

launch_app "$run_dir/app-reopen.log"
if ! "$stable_driver" \
  --pid "$app_pid" \
  --fixture-root "$fixture_root" \
  --tree-output "$run_dir/ax-tree-reopen.txt" \
  --timeout "$timeout_seconds" \
  --mode verify-reopen >"$run_dir/driver-reopen.log" 2>&1; then
  exit 1
fi
stop_app

completed=1
printf 'macOS Accessibility E2E create/save/reopen passed\n'
