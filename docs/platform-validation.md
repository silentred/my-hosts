# Platform validation and installation contract

Compilation, staging, package creation, installation, launch, authorization, and a hosts write are separate gates. Passing one does not imply another. Automated tests use temporary files only; they never elevate or modify the development machine's real hosts file.

## Product payload

`xtask stage` accepts exactly the six target triples in the validation table. Every completed stage contains all of:

1. the native gpui-kit desktop executable;
2. the same-target, short-lived `hosts-helper`;
3. the verified gpui-kit Apache-2.0 license and Longbridge attribution.

The tool checks the executable container and architecture to prevent a mixed-target payload. The check recognizes little-endian ELF64, thin little-endian Mach-O 64, and PE/COFF. It rejects truncated headers, malformed PE offsets, fat/universal Mach-O, unknown machine values, symlinks, missing files, and stale output directories. This is not signature verification or proof that either executable launches.

The format constants are grounded in the ELF gABI executable header (`e_machine`: AMD64 62, AArch64 183), Microsoft's PE format (`e_lfanew`, `PE\0\0`, AMD64 `0x8664`, ARM64 `0xaa64`), and the local macOS SDK's `mach-o/loader.h`, `mach/machine.h`, and `mach-o/fat.h` definitions for `MH_MAGIC_64`, `CPU_TYPE_X86_64`, `CPU_TYPE_ARM64`, and `FAT_MAGIC`. Unsupported formats fail closed.

## Installed layout and protection

Staging never installs or elevates. An authorized native installer must place the exact staged helper in the protected location below and enforce the protection before the desktop may authorize it:

| Platform | Desktop | Protected helper | Installer protection gate |
| --- | --- | --- | --- |
| macOS | `/Applications/My Hosts.app/Contents/MacOS/my-hosts` | `/Library/PrivilegedHelperTools/com.my-hosts.hosts-helper` | root-owned, mode `0755`, signed consistently; package signing/notarization required for release |
| Ubuntu 24.04 | `/usr/bin/my-hosts` | `/usr/libexec/my-hosts/hosts-helper` | root-owned, mode `0755`; native `.deb` ownership and dependency inspection required |
| Windows | `%ProgramFiles%\My Hosts\my-hosts.exe` | `%ProgramFiles%\My Hosts\hosts-helper.exe` | Administrators/SYSTEM-owned protected DACL with no unprivileged write; publisher signing required |

macOS staging is `root/Applications/My Hosts.app` plus `root/Library/PrivilegedHelperTools/com.my-hosts.hosts-helper`; native `pkgbuild --root ... --ownership recommended` creates an unsigned inspection package. Ubuntu staging is `usr/bin/my-hosts`, `usr/libexec/my-hosts/hosts-helper`, `usr/share/doc/my-hosts/third-party`, and `DEBIAN/control`; `dpkg-deb --root-owner-group --build` is run only on a native runner after `dpkg-shlibdeps` supplies real dependency metadata. Windows staging creates `My Hosts/` with both executables and the license. No Windows installer or ACL command is claimed until a tool and its native behavior are selected and verified.

`SystemHosts::new` and the pre-authorization recheck remain the enforcement boundary for the installed helper. A user-owned build artifact, symlink/reparse point, hardlink, unsafe ancestor, writable helper, or changed file identity is rejected.

On macOS, root ownership and mode bits are necessary but not sufficient: the opened helper and every opened no-follow ancestor must also have no current-object extended ACL entry that grants mutation. The check deliberately rejects mutating `allow` entries without attempting group-membership resolution, so even a custom privileged-only write ACL may be rejected; ordinary protected installations without extended ACLs remain supported. Owner-controlled Store and request transport paths have inherited or preexisting extended ACLs removed and are then verified through their open descriptors. The application does not alter ACLs on installed system ancestors or install the helper itself; native installer normalization and inspection remain release gates.

## Authorization and replacement

| Platform | Authorization | Fixed hosts path | Replacement/readback |
| --- | --- | --- | --- |
| macOS | `/usr/bin/osascript` with static AppleScript; helper and request are separately quoted argv | canonical system `/etc` directory plus `hosts` | descriptor checks, metadata copy, flushed stage, atomic rename, directory flush, digest readback |
| Linux | `pkexec <helper> apply-hosts --request <request>`; polkit agent required | `/etc/hosts` | descriptor checks, ownership/mode/xattrs copy, flushed stage, atomic rename, directory flush, digest readback |
| Windows | `ShellExecuteExW` with `runas`; wait for completion and inspect exit code | `GetSystemDirectoryW()/drivers/etc/hosts` | handle-bound recheck, flushed stage, `ReplaceFileW`, digest readback |

The JSON request has no target path or command field. It is size-bounded, versioned, strict about unknown fields, and carries expected/current digests. The helper chooses the fixed target, validates hosts content, serializes replacement with a privileged sibling lock, maintains backup/reconciliation files, and reads back before reporting success. The coordinator performs another readback before committing local state.

Cancelling or denying authorization is not success. A conflicting digest, uncertain replacement, external edit, or pending transaction remains recoverable state. Successful readback does not guarantee that applications have refreshed DNS caches.

## Evidence matrix

Status is intentionally conservative as of 2026-12-04. Whole-branch static review and its scoped fix review passed through `d8497e1`; this is not release approval. Fresh Darwin arm64 checks passed 60 core, 19 helper, 7 platform and 27 UI-state tests, plus 13 unchanged xtask tests, with formatting and strict Clippy. Desktop has 18 committed pure test cases; isolated checks do not count as GUI compilation. The self-hosted workflow describes required checks but has not supplied runner results.

The latest native release helper was built after the ACL fix using `cargo run --offline --locked --manifest-path crates/xtask/Cargo.toml -- helper --target aarch64-apple-darwin --release` with the prepared cache. `file` identified a Mach-O arm64 executable; its mode is `0755` and link count is one. This verified build/publication only, without executing, installing or authorizing the helper. See [development.md](development.md) for portable dependency setup and commands.

| OS/arch | Rust version | Core/helper/platform/UI-state tests | GUI compile | Bundle | Launch | Authorize | Write/readback | Cancel/recovery |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Windows x86_64 (`x86_64-pc-windows-msvc`) | 1.100.1 + stable required | Not run natively; CI gate defined | Blocked: desktop lockfile/GPUI dependency unavailable | Not run; stage contract only, installer unresolved | Not run | Not run | Not run | Not run |
| Windows arm64 (`aarch64-pc-windows-msvc`) | 1.100.1 + stable required | Not run natively; CI gate defined | Blocked: desktop lockfile/GPUI dependency unavailable; upstream matrix has no arm64 evidence | Not run; stage contract only, installer unresolved | Not run | Not run | Not run | Not run |
| Ubuntu 24.04 x86_64 (`x86_64-unknown-linux-gnu`) | 1.100.1 + stable required | Not run natively; CI gate defined | Blocked: desktop lockfile/GPUI dependency unavailable | Not run; native dependency metadata and `dpkg-deb` required | Not run | Not run | Not run | Not run |
| Ubuntu 24.04 arm64 (`aarch64-unknown-linux-gnu`) | 1.100.1 + stable required | Not run natively; CI gate defined | Blocked: desktop lockfile/GPUI dependency unavailable; upstream matrix has no arm64 evidence | Not run; native dependency metadata and `dpkg-deb` required | Not run | Not run | Not run | Not run |
| macOS x86_64 (`x86_64-apple-darwin`) | 1.100.1 + stable required | Not run natively; CI gate defined | Blocked: desktop lockfile/GPUI dependency unavailable | Not run; native unsigned `pkgbuild`/`pkgutil` gate defined | Not run | Not run | Not run | Not run |
| macOS arm64 (`aarch64-apple-darwin`) | rustc 1.100.1 observed; stable required in CI | 60 core / 19 helper / 7 platform / 27 UI-state tests passed, including real temporary macOS ACL fixtures; release helper built | Blocked before compile: no desktop lockfile and missing `gpui-pre` | Staging logic fixture-tested; real GUI payload absent, so no package built | Not run | Not run | Not run | Temporary-file service/helper recovery tests passed; native permission-cancel flow not run |

Before release, every row must record actual compiler output, locked independent and GUI checks, package inspection, GUI launch, protected helper ownership/ACL/signing, authorization allow/deny/cancel, successful temporary or controlled hosts write/readback, external conflict, backup rotation, and interrupted recovery. Real hosts smoke tests require a separately approved disposable environment; they are not part of routine CI.

## CI meaning

The workflow uses native self-hosted labels documented in [development.md](development.md). Fork pull requests are skipped before self-hosted runner allocation and therefore remain unvalidated; the workflow alone does not prove a merge-blocking branch-protection policy. No `pull_request_target` workflow is used. Independent package jobs run even while the desktop gate is blocked. The desktop job always runs format, locked unit tests, locked Clippy with warnings denied, and a locked release build; absence of the lockfile is a visible failure, not an optional skip. These tests do not replace a real-window smoke or native close interception. Staging follows only a successful desktop and same-target helper build, so CI cannot publish a helper-only product.

Artifacts from CI are unsigned verification payloads. A green compile/stage job is not evidence of installation safety, GUI operation, authorization behavior, signing, notarization, or DNS-cache refresh.
