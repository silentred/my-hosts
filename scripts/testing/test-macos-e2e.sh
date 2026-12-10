#!/bin/bash

set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd -P)"
harness="$script_dir/macos-e2e.sh"

output="$("$harness" --self-check)"
if [[ "$output" != *"macOS E2E harness self-check passed"* ]]; then
  printf 'unexpected self-check output:\n%s\n' "$output" >&2
  exit 1
fi

if "$harness" --not-a-real-option >/dev/null 2>&1; then
  printf 'unknown options must fail\n' >&2
  exit 1
fi

printf 'macOS E2E harness tests passed\n'
