# My Hosts

My Hosts is a Rust-native desktop hosts manager for Windows, Linux, and macOS on x86_64 and arm64. The selected GUI is [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit), pinned to revision `0cd3867e6f44e39b164b1eeb802a1fc970689b75`. The minimum supported compiler is Rust **1.100.1**; no JavaScript runtime is used.

## User workflow

- **Current** is a read-only snapshot of the system hosts file.
- **RecordSets** are editable, enabled or disabled, and ordered by priority. For conflicts between enabled sets, the higher set wins; within one set, the last mapping wins. IPv4 and IPv6 entries may coexist.
- First-run initialization copies the current hosts content into an enabled **Local** set and preserves the original backup through the transactional store.
- Saving a disabled RecordSet commits only local configuration. Saving an enabled RecordSet writes through the short-lived, fixed-purpose helper and commits the candidate configuration only after verified system readback. The desktop always runs as the current user; it does not install or run a privileged service.
- The saved configuration and applied system content are distinct states. External edits, permission cancellation, a digest conflict, or an interrupted replacement remain visible and require refresh, import, reapply, or recovery rather than being hidden.
- Permission prompts come from the operating system. Cancelling a prompt does not discard the draft. A successful hosts readback does not flush application or OS DNS caches.

`ImportExternal` creates an enabled, highest-priority RecordSet and applies the full merged result, including non-conflicting mappings from lower-priority enabled sets. It does not discard those lower sets. Keep the Local set or an exported copy when testing priority changes. Empty effective output requires explicit confirmation.

## Delivery status

Core, helper, platform, UI-state, and desktop source exist. Independent packages have locked dependency files and are tested offline. The desktop dependency graph is not locked: the pinned gpui-kit checkout still needs unavailable `gpui-pre = 0.3.15`, so a mandatory `cargo build --locked` currently fails before GUI compilation. Native window launch, OS-close interception, authorization, protected installation, hosts write/readback, and cancel/recovery smoke tests remain release gates.

The delivery target is exactly:

- `x86_64-pc-windows-msvc`
- `aarch64-pc-windows-msvc`
- `x86_64-unknown-linux-gnu`
- `aarch64-unknown-linux-gnu`
- `x86_64-apple-darwin`
- `aarch64-apple-darwin`

A helper-only archive is not a My Hosts desktop product. A distributable payload must contain the same-target desktop executable, helper, and gpui-kit Apache-2.0 license. Windows staging is implemented, but its protected installer and signing remain a native release gate; no unverified ACL installer script is provided.

## Development

Optionally prefetch locked dependencies, then run the independent checks from any normal Cargo setup:

```sh
cargo fetch --manifest-path crates/hosts-core/Cargo.toml --locked
cargo fetch --manifest-path crates/hosts-helper/Cargo.toml --locked
cargo fetch --manifest-path crates/hosts-platform/Cargo.toml --locked
cargo fetch --manifest-path crates/hosts-ui/Cargo.toml --locked
cargo fetch --manifest-path crates/xtask/Cargo.toml --locked
cargo test --manifest-path crates/hosts-core/Cargo.toml --locked
cargo test --manifest-path crates/hosts-helper/Cargo.toml --locked
cargo test --manifest-path crates/hosts-platform/Cargo.toml --locked
cargo test --manifest-path crates/hosts-ui/Cargo.toml --locked
cargo test --manifest-path crates/xtask/Cargo.toml --locked
```

See [development instructions](docs/development.md) for target builds and staging, [platform validation](docs/platform-validation.md) for the evidence matrix and protected install contract, and [gpui-kit integration](docs/gpui-kit-integration.md) for the current GUI dependency blocker.

## Third-party notice

gpui-kit is Apache-2.0 licensed. The verified upstream license and Longbridge attribution are copied at `packaging/third-party/gpui-kit/LICENSE-APACHE` and included by the staging tool. Full transitive dependency license review remains required after the GUI dependency graph can be locked.
