# Platform validation

The desktop process remains unprivileged. It writes a private, bounded request and invokes the bundled `hosts-helper` only for one operation: `apply-hosts --request <absolute-file>`. The request has no target-path or command field. The helper chooses the system hosts path internally, validates the opened request and fixed target, performs a digest-guarded same-directory replacement, and reads the result back. The coordinator performs an independent readback before committing local state.

## Build and layout

Run (add `--release` for release packaging):

```sh
cargo run --manifest-path crates/xtask/Cargo.toml -- helper --target <rust-target> --release
```

The release helper is copied to `dist/bin/<rust-target>/hosts-helper` (`hosts-helper.exe` on Windows). Desktop packaging must place that exact per-target artifact beside the desktop executable and pass its absolute path to `SystemHosts::new`. A build for one target must never be substituted for another target or architecture.

## Authorization and replacement

| Platform | Authorization | Fixed hosts path | Replacement and metadata |
| --- | --- | --- | --- |
| macOS | `/usr/bin/osascript` with a static AppleScript; helper and request are separate argv values and the script applies `quoted form of` | canonical system `/etc` directory plus final `hosts`, allowing the normal `/etc -> /private/etc` parent symlink but refusing a final hosts symlink | `fcopyfile(..., COPYFILE_METADATA)`, staged file flush, atomic rename, directory flush, digest readback |
| Linux | `pkexec <helper> apply-hosts --request <request>` as a direct argv; a working polkit authentication agent is required | `/etc/hosts` | ownership/mode and every xattr (including ACL xattrs) copied through file descriptors, staged file flush, atomic rename, directory flush, digest readback |
| Windows | `ShellExecuteExW` with verb `runas` and `SEE_MASK_NOCLOSEPROCESS`; wait, read exit code, close handle | `GetSystemDirectoryW()/drivers/etc/hosts` | `ReplaceFileW` with default ACL-preserving behavior and an explicit flushed stage; no unsupported write-through flag; digest readback |

The macOS and Linux request path is a mode `0700` directory containing a mode `0600`, singly-linked regular file. Windows uses the reviewed current-user-only protected DACL routines shared by `hosts-core`; the request and directory are revalidated by the elevated helper. Unix request opens include `O_NOFOLLOW | O_NONBLOCK`, so a substituted FIFO is opened without blocking and then rejected by descriptor metadata.

The helper rejects unknown JSON fields, versions other than 1, requests larger than 8 MiB, malformed SHA-256 strings, content/digest disagreement, invalid hosts content, unsafe request files, final target symlinks/reparse points, hardlinked targets, and immutable/append-only targets. It compares the target digest and file identity again immediately before replacement. A protected sibling `.hosts-manager.backup` is never overwritten; successful verified replacement removes it, while uncertainty retains it and blocks another replacement until recovery is resolved.

## Validation matrix

| Target | Compile | Argument/unit tests | Authorized hosts smoke test | Notes |
| --- | --- | --- | --- | --- |
| `aarch64-apple-darwin` | Native verified | Verified with temporary files only | Not run | Current development host; no real hosts mutation authorized |
| `x86_64-apple-darwin` | Not run | Not run | Not run | Cross target/toolchain unavailable in this task |
| `x86_64-unknown-linux-gnu` | Not run | Source implemented; not executed | Not run | Validate first on Ubuntu 24.04 `.deb`; Flatpak/AppImage support is not claimed |
| `aarch64-unknown-linux-gnu` | Not run | Source implemented; not executed | Not run | Linux runner/toolchain unavailable in this task |
| `x86_64-pc-windows-msvc` | Not run | Pure quoting test verified on Darwin; OS source uncompiled | Not run | Windows std target and `windows-sys` source unavailable locally |
| `aarch64-pc-windows-msvc` | Not run | Pure quoting test verified on Darwin; OS source uncompiled | Not run | Windows std target and `windows-sys` source unavailable locally |

Before release on each OS/architecture, run helper and platform tests, build the helper with the exact target, verify the packaged helper path, then perform a separately authorized smoke test that exercises cancellation, denial, external digest conflict, successful replacement, metadata preservation, and coordinator readback/recovery. A successful package build is not evidence of native authorization or system-write behavior. DNS cache refresh is outside this helper's guarantee.
