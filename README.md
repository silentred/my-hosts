# My Hosts

My Hosts is a Rust-native desktop hosts manager for Windows, Linux, and macOS on x86_64 and arm64. The selected GUI is [longbridge/gpui-kit](https://github.com/longbridge/gpui-kit), pinned to revision `0cd3867e6f44e39b164b1eeb802a1fc970689b75`. The minimum supported compiler is Rust **1.100.1**; no JavaScript runtime is used.

## User workflow

The desktop UI supports English and Simplified Chinese. Open the language dropdown at the bottom left of the sidebar and select **English** or **中文**. The first launch uses Simplified Chinese and future launches remember your choice.

- **系统 Hosts** shows the system file as a searchable mapping table or read-only text. **打开文件位置** reveals the file in the system file manager.
- **RecordSets** are editable, enabled or disabled, and ordered by priority. For conflicts between enabled sets, the higher set wins; within one set, the last mapping wins. IPv4 and IPv6 entries may coexist.
- First-run initialization copies the current hosts content into an enabled **本机配置** set and preserves the original backup through the transactional store.
- When opening a v1 configuration, the built-in set named **Local** becomes **本机配置**. The next save writes v2. Earlier releases that only support v1 cannot open the saved v2 configuration.
- Saving a disabled RecordSet commits only local configuration. Saving an enabled RecordSet writes through the fixed-purpose privileged session and commits only after verified system readback. One executable runs in two modes: the ordinary-user GUI and its elevated session child. The first apply requests authorization; subsequent writes reuse that session until exit or connection loss. No permanent privileged service or password storage is used.
- The saved configuration and applied system content are distinct states. External edits, permission cancellation, a digest conflict, or an interrupted replacement remain visible and require refresh, import, reapply, or recovery rather than being hidden.
- Permission prompts come from the operating system. Cancelling a prompt does not discard the draft. A successful hosts readback does not flush application or OS DNS caches.

`ImportExternal` creates an enabled, highest-priority RecordSet and applies the full merged result, including non-conflicting mappings from lower-priority enabled sets. It does not discard those lower sets. Keep the 本机配置 set or an exported copy when testing priority changes. Empty effective output requires explicit confirmation.

## Delivery status

The desktop GUI has been built and previewed on Apple Silicon, and the local macOS installer payload has been inspected. Production installation, administrator authorization, system hosts write/readback, and cancellation and recovery still require native release validation.

The delivery target is exactly:

- `x86_64-pc-windows-msvc`
- `aarch64-pc-windows-msvc`
- `x86_64-unknown-linux-gnu`
- `aarch64-unknown-linux-gnu`
- `x86_64-apple-darwin`
- `aarch64-apple-darwin`

A distributable payload contains one desktop executable with the internal privileged mode, plus resources and the gpui-kit Apache-2.0 license. It does not contain a separate helper executable. Windows staging is implemented, but its protected installer and signing remain a native release gate; no unverified ACL installer script is provided.

## Documentation

- For record set priority, the System Hosts view, and handling external edits, see the [design and usage guide](docs/design_cn.md).
- For component responsibilities, build and test commands, and native packaging, see the [development guide](docs/development_cn.md).

## Third-party notice

gpui-kit is Apache-2.0 licensed. The upstream license and Longbridge attribution are copied at `packaging/third-party/gpui-kit/LICENSE-APACHE` and included by the staging tool. Release validation also includes reviewing licenses in the locked transitive dependency graph.
