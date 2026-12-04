# Development and native staging

## Toolchain and package boundaries

Rust 1.100.1 is the minimum supported compiler. CI also runs current stable. Each independent package owns a lockfile so it can be checked without resolving gpui-kit:

```sh
rustc --version --verbose
cargo fmt --manifest-path crates/hosts-core/Cargo.toml --check
cargo test --manifest-path crates/hosts-core/Cargo.toml --locked
cargo test --manifest-path crates/hosts-helper/Cargo.toml --locked
cargo test --manifest-path crates/hosts-platform/Cargo.toml --locked
cargo test --manifest-path crates/hosts-ui/Cargo.toml --locked
cargo test --manifest-path crates/xtask/Cargo.toml --locked
cargo clippy --manifest-path crates/hosts-core/Cargo.toml --locked --all-targets -- -D warnings
```

Use `CARGO_HOME=/tmp/my-hosts-task1-cargo` for the prepared offline cache. `CARGO_TARGET_DIR` is supported; `xtask helper` reads it when locating the completed helper. A relative target directory is resolved from the repository root.

The desktop check is deliberately separate and mandatory:

```sh
cargo build --manifest-path crates/hosts-desktop/Cargo.toml --locked --release --target aarch64-apple-darwin
```

It currently fails because `crates/hosts-desktop/Cargo.lock` cannot be generated offline: the pinned gpui-kit graph is missing `gpui-pre = 0.3.15`. Do not remove `--locked`, manufacture a lockfile, or treat rustfmt/desktop pure tests as GUI compilation. A developer may use a Cargo patch to a verified local gpui-kit checkout for investigation, but no absolute workstation path is a release input.

## Six-target runners

`.github/workflows/verify.yml` uses native, explicitly provisioned self-hosted runners. Labels are:

| Target | Required labels |
| --- | --- |
| `x86_64-pc-windows-msvc` | `self-hosted`, `my-hosts-windows-x64` |
| `aarch64-pc-windows-msvc` | `self-hosted`, `my-hosts-windows-arm64` |
| `x86_64-unknown-linux-gnu` | `self-hosted`, `my-hosts-linux-x64` |
| `aarch64-unknown-linux-gnu` | `self-hosted`, `my-hosts-linux-arm64` |
| `x86_64-apple-darwin` | `self-hosted`, `my-hosts-macos-x64` |
| `aarch64-apple-darwin` | `self-hosted`, `my-hosts-macos-arm64` |

Every runner needs Rust 1.100.1 and stable, the matching Rust target, and native build tools. Jobs are native rather than cross-compiled; that still proves only compilation/tests, not GUI launch or authorization behavior.

The gpui-kit Ubuntu 24.04 bootstrap source (`script/install-linux.sh` at the pinned revision) installs `gcc`, `g++`, `clang`, `libfontconfig-dev`, `libwayland-dev`, `libwebkit2gtk-4.1-dev`, `libxkbcommon-x11-dev`, `libx11-xcb-dev`, `libssl-dev`, `libzstd-dev`, `libasound2-dev`, `vulkan-validationlayers`, and `libvulkan1`. The runner additionally needs `dpkg-dev` for native dependency inspection and `dpkg-deb` packaging. Linux launch validation needs a real Wayland/X11 session, fonts, GPU/Vulkan support, and a polkit authentication agent; headless compilation is not launch validation.

macOS runners need the matching SDK and Xcode Command Line Tools, including `pkgbuild` and `pkgutil`. Windows runners need the matching MSVC toolchain. Graphical sessions and interactive authorization are deliberately separate from pull-request compile jobs.

## Helper build and fail-closed staging

The helper command accepts only the six documented triples:

```sh
cargo run --manifest-path crates/xtask/Cargo.toml --locked -- \
  helper --target aarch64-apple-darwin --release
```

It writes `dist/bin/<target>/hosts-helper` (`.exe` on Windows). This is packaging input, never an accepted protected installation by itself.

Staging requires explicit desktop and helper inputs. It rejects missing files, symlinks, unrecognized/fat executables, the wrong OS format, the wrong architecture, reuse of one file for both roles, and an existing output directory. It creates output through a fresh sibling directory and rename, so a failed copy is not reported as a finished stage.

```sh
cargo run --manifest-path crates/xtask/Cargo.toml --locked -- stage \
  --target aarch64-apple-darwin \
  --desktop crates/hosts-desktop/target/aarch64-apple-darwin/release/hosts-desktop \
  --helper dist/bin/aarch64-apple-darwin/hosts-helper \
  --out dist/stage/aarch64-apple-darwin \
  --version 0.1.0
```

The header check recognizes little-endian 64-bit ELF, thin little-endian 64-bit Mach-O, and PE/COFF x86_64/arm64. It is a payload-mixup guard, not a signature, ABI, dependency, or executable smoke test. Universal/fat Mach-O is intentionally rejected because a stage represents one exact target.

Linux `--linux-depends` is mandatory and must be derived on the native release runner. CI runs `dpkg-shlibdeps -O` from `packaging/linux`, whose `debian/control` supplies the required source-package context without declaring guessed runtime dependencies. The emitted `shlibs:Depends` value is passed to staging; missing metadata fails the job:

```sh
cargo run --manifest-path crates/xtask/Cargo.toml --locked -- stage \
  --target x86_64-unknown-linux-gnu \
  --desktop crates/hosts-desktop/target/x86_64-unknown-linux-gnu/release/hosts-desktop \
  --helper dist/bin/x86_64-unknown-linux-gnu/hosts-helper \
  --out dist/stage/x86_64-unknown-linux-gnu \
  --version 0.1.0 \
  --linux-depends 'libc6 (>= <native-result>), ...'
```

## Native package commands

On macOS, after staging succeeds:

```sh
pkgbuild --root dist/stage/aarch64-apple-darwin/root \
  --identifier com.my-hosts.installer --version 0.1.0 \
  --install-location / --ownership recommended dist/my-hosts-aarch64-apple-darwin.pkg
pkgutil --payload-files dist/my-hosts-aarch64-apple-darwin.pkg
```

On Ubuntu 24.04, after native dependency metadata and staging succeed:

```sh
dpkg-deb --root-owner-group --build \
  dist/stage/x86_64-unknown-linux-gnu dist/my-hosts-x86_64-unknown-linux-gnu.deb
```

Windows produces `dist/stage/<target>/My Hosts/` with both `.exe` files and the third-party license. A native installer must place the directory under `%ProgramFiles%`, establish the protected ACL described in [platform validation](platform-validation.md), and be signed. Installer vendor/tool selection, ACL implementation, signing, and protected install testing are unresolved release gates.

No staging or package command installs files, elevates privileges, signs artifacts, launches the GUI, or modifies the real hosts file.
