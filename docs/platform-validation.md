# Platform validation

The desktop process remains unprivileged. It writes a private, bounded request and invokes an installed, OS-protected `hosts-helper` only for one operation: `apply-hosts --request <absolute-file>`. The request has no target-path or command field. The helper chooses the system hosts path internally, validates the opened request and fixed target, performs a digest-guarded same-directory replacement, and reads the result back. The coordinator performs an independent readback before committing local state.

## Build and layout

Run (add `--release` for release packaging):

```sh
cargo run --manifest-path crates/xtask/Cargo.toml -- helper --target <rust-target> --release
```

The release helper is copied to `dist/bin/<rust-target>/hosts-helper` (`hosts-helper.exe` on Windows). This is an untrusted packaging payload, not an executable location accepted by `SystemHosts`. An administrator-authorized installer must copy the exact per-target artifact to an OS-protected location, set protected ownership/permissions, and apply platform signing/notarization requirements. No service is installed and the helper remains short-lived.

The initial installation contract is:

- macOS: `/Library/PrivilegedHelperTools/com.my-hosts.hosts-helper`, root-owned, mode `0755`, signed consistently with the desktop package.
- Linux: `/usr/libexec/my-hosts/hosts-helper`, root-owned, mode `0755`; Ubuntu 24.04 `.deb` is the first packaging baseline.
- Windows: `%ProgramFiles%\My Hosts\hosts-helper.exe`, owned by Administrators or SYSTEM with a protected DACL that grants no unprivileged writes and signed by the release publisher.

`SystemHosts::new` rejects a user-owned build artifact, symlink/reparse point, hardlink, unprivileged-writable helper, or unsafe ancestor chain. It stores the installed file identity and reopens/revalidates ownership, ancestor safety, and identity immediately before every authorization launch. The remaining path-to-execution interval is protected from ordinary users by the installed directory policy; native validation must still cover replacement attempts by a second process.

## Authorization and replacement

| Platform | Authorization | Fixed hosts path | Replacement and metadata |
| --- | --- | --- | --- |
| macOS | `/usr/bin/osascript` with a static AppleScript; helper and request are separate argv values and the script applies `quoted form of` | canonical system `/etc` directory plus final `hosts`, allowing the normal `/etc -> /private/etc` parent symlink but refusing a final hosts symlink | `fcopyfile(..., COPYFILE_METADATA)`, staged file flush, atomic rename, directory flush, digest readback |
| Linux | `pkexec <helper> apply-hosts --request <request>` as a direct argv; a working polkit authentication agent is required | `/etc/hosts` | ownership/mode and every xattr (including ACL xattrs) copied through file descriptors, staged file flush, atomic rename, directory flush, digest readback |
| Windows | `ShellExecuteExW` with verb `runas` and `SEE_MASK_NOCLOSEPROCESS`; require `WAIT_OBJECT_0`, read exit code, close handle | `GetSystemDirectoryW()/drivers/etc/hosts` | handle-bound identity/content recheck, `ReplaceFileW` with default ACL-preserving behavior and an explicit flushed stage; no unsupported write-through flag; digest readback |

The macOS and Linux request path is a mode `0700` directory containing a mode `0600`, singly-linked regular file. Windows uses a request-specific protected DACL: the originating file owner can write, builtin Administrators can read/execute but not write, and no other identity can write. This is intentionally separate from the Store's current-user-only DACL. The elevated helper opens the file and directory first, then validates their matching owner, DACL policy, link count, and that the parent handle is a real non-reparse directory, so alternate-credential UAC can read without comparing ownership to the elevated SID. The shared ACE classifier treats generic-all/write, data/append, EA, attribute, delete-child/delete, DACL, and owner rights as mutation. It excludes `INHERIT_ONLY_ACE` entries from current-object rights and fails closed on effective access-granting callback, object, callback-object, or unknown ACE layouts instead of interpreting them as ordinary allowed ACEs. Installed-helper ancestor inspection recognizes only explicit Administrators, SYSTEM, and the SID resolved by Windows for the exact `NT SERVICE\TrustedInstaller` account; arbitrary service SIDs are not trusted. Unix request opens include `O_NOFOLLOW | O_NONBLOCK`, so a substituted FIFO is opened without blocking and then rejected by descriptor metadata.

The helper rejects unknown JSON fields, versions other than 1, requests larger than 8 MiB, malformed SHA-256 strings, content/digest disagreement, invalid hosts content, unsafe request files, final target symlinks/reparse points, hardlinked targets, and immutable/append-only targets. The final identity and content checks use the same no-follow/open-reparse descriptor immediately before replacement. A privileged sibling lock serializes replacement and backup reconciliation. `.hosts-manager.backup` retains the last successfully replaced pre-image. `.hosts-manager.backup.next` records the active pre-image across uncertain outcomes; the next digest-guarded request validates and atomically reconciles it before proceeding, then rotates the new pre-image only after successful readback. Thus a Service-level reconciliation does not wedge later applies.

Unix authorization wrappers parse the helper's structured `{code,message}` output, preserving errors such as `digest_conflict`, `recovery_required`, and `replace_uncertain`. Windows maps distinct helper exit codes because `ShellExecuteExW` does not capture output. For `pkexec`, status 126 is dismissal/cancellation and 127 is failure to obtain authorization.

## Validation matrix

| Target | Compile | Argument/unit tests | Authorized hosts smoke test | Notes |
| --- | --- | --- | --- | --- |
| `aarch64-apple-darwin` | Native verified | Verified with temporary files only, including backup rotation/reconciliation and rejection of a user-owned helper | Not run | Current development host; installed-helper signing/authorization not exercised |
| `x86_64-apple-darwin` | Not run | Not run | Not run | Cross target/toolchain unavailable in this task |
| `x86_64-unknown-linux-gnu` | Not run | Source implemented; not executed | Not run | Validate first on Ubuntu 24.04 `.deb`; Flatpak/AppImage support is not claimed |
| `aarch64-unknown-linux-gnu` | Not run | Source implemented; not executed | Not run | Linux runner/toolchain unavailable in this task |
| `x86_64-pc-windows-msvc` | Not run | Pure quoting, wait, exit mapping, helper-path/ACE/request-parent policy verified on Darwin; cfg-Windows real-DACL inheritance and callback/object rejection tests added but not compiled/run | Not run | Windows std target and `windows-sys` source unavailable locally; Users/Authenticated Users generic-all, exact TrustedInstaller, parent-handle, inherit-only, and callback/object tests require native validation |
| `aarch64-pc-windows-msvc` | Not run | Pure quoting, wait, exit mapping, helper-path/ACE/request-parent policy verified on Darwin; cfg-Windows real-DACL inheritance and callback/object rejection tests added but not compiled/run | Not run | Windows std target and `windows-sys` source unavailable locally; Users/Authenticated Users generic-all, exact TrustedInstaller, parent-handle, inherit-only, and callback/object tests require native validation |

Before release on each OS/architecture, run helper and platform tests, build the helper with the exact target, verify installer ownership/ACL/signing and replacement resistance, then perform a separately authorized smoke test that exercises cancellation, denial, external digest conflict, successful replacement, backup rotation, interrupted/uncertain reconciliation, metadata preservation, and coordinator readback/recovery. A successful package build is not evidence of protected installation, native authorization, or system-write behavior. DNS cache refresh is outside this helper's guarantee.
