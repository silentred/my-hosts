# Hosts Manager Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a local hosts GUI with read-only Current and editable, prioritized, automatically applied RecordSets on six OS/architecture combinations.

**Architecture:** A native Rust GUI built with the user-selected longbridge/gpui-kit presents snapshots from a framework-independent Rust UI model and application coordinator. A separate short-lived helper validates a bounded request and writes only the fixed system hosts file after OS authorization. Durable pending transactions reconcile system writes with local configuration after interruption.

**Tech Stack:** Rust 1.100.1 or newer; gpui-kit 0.12.0 at revision `0cd3867e6f44e39b164b1eeb802a1fc970689b75` (GPUI-pre =0.3.15); serde/serde_json, SHA-256; standard OS authorization and filesystem APIs; Cargo tests, Clippy, and native GUI tests after upstream integration.

**Spec:** `docs/superpowers/specs/2026-12-04-hosts-manager-design.md`

## Global Constraints

- Rust 最低编译版本为 **1.100.1**，支持使用该版本或更高版本编译；所有 Rust Cargo 包声明 `rust-version = "1.100.1"`，CI 覆盖该最低版本及较新的 stable 工具链。

- 使用用户指定的 https://github.com/longbridge/gpui-kit 构建 Rust 原生 GUI，不再使用 WebView 或 JavaScript 界面；准确 crate/API/平台支持必须从上游源码核实，不能擅自替换相近名称的库。
- 支持 Windows、Linux、macOS（darwin），各自支持 amd64（x86_64）与 arm64（aarch64），共六个组合。
- GUI 始终以普通用户权限运行。
- 不安装常驻特权服务。
- 域名比较忽略大小写；冲突键为域名与 IP 地址族。
- 不同 Set 冲突时，列表靠上的启用 Set 获胜；同一个 Set 内冲突时，最后一条映射获胜。
- 自动化测试使用临时文件，不修改开发机真实 hosts。
- 构建成功不代表系统集成验证通过。
- hosts 写入成功不代表所有应用的 DNS 缓存已经刷新。
- Each task has one implementer and an independent spec/quality review. Do not run simultaneous implementation agents or bypass failed reviews.
- All project text edits use apply_patch. Commit only explicitly owned paths, never runtime `.omx` state.

## Environment and evidence

Framework change is explicitly authorized by the user. Tasks 1–3 have source-review approval and 56 passing core tests through commit `236f777`. Task 4 is in progress and remains independent of GUI choice. Existing code contains no framework-specific GUI implementation to migrate.

Host: Darwin arm64, rustc 1.100.1. User supplied `/Users/jason/Desktop/projects/gpui-kit`; identity, package, pinned revision and basic APIs are verified in `docs/gpui-kit-integration.md`. Network/proxy sandbox restrictions remain; dependency availability and Rust 1.100.1 GUI compilation are still unverified. Upstream matrix evidence does not cover Linux/Windows arm64; retain all six goals without claiming unexecuted checks passed.

Upstream references:

- https://github.com/longbridge/gpui-kit — user-selected source verified from local checkout at the fixed revision above.
- https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shellexecuteexw
- https://www.freedesktop.org/software/polkit/docs/latest/pkexec.1.html
- https://developer.apple.com/library/archive/documentation/LanguagesUtilities/Conceptual/MacAutomationScriptingGuide/CallCommandLineUtilities.html

Local macOS evidence: `/System/Library/ScriptingAdditions/StandardAdditions.osax/Contents/Resources/StandardAdditions.sdef:552` defines `do shell script`; line 555 defines `administrator privileges`. Use a static script and quoted argv; no hosts content in shell source. Core Windows store ACL bindings were checked against cached upstream Go x/sys source, but Windows compilation/runtime remains unavailable.

## File map and stable contracts

Keep domain, platform, and UI-state packages independent of the GUI package so offline tests do not resolve gpui-kit's graphics dependencies.

```text
crates/hosts-core/                 # parsed records, persistence, transactional service
  src/{lib,model,parse,merge,store,service,error}.rs
  tests/{parse,merge,store,service}.rs
crates/hosts-helper/               # fixed-target elevated executable + shared protocol
  src/{lib,main,protocol,replace}.rs and focused OS modules/tests
crates/hosts-platform/             # independently testable authorization adapters
  src/lib.rs and focused OS modules/tests
crates/hosts-ui/                   # framework-independent Rust interaction state
  src/{lib,session,worker}.rs
  tests/{session,worker}.rs
crates/hosts-desktop/              # actual gpui-kit application, after upstream gate
  Cargo.toml
  src/{main,app,sidebar,editor,current,dialogs,paths}.rs
  assets/ and native tests as required by verified upstream APIs
crates/xtask/                      # std-only Rust build/package tooling
  Cargo.toml, src/main.rs
.github/workflows/verify.yml
docs/{platform-validation,development,gpui-kit-integration}.md
README.md
```

Use serde camelCase wire properties. Domain exports: `RecordSet { id: String, name: String, content: String, enabled: bool }`, `Config { version: u32, revision: u64, sets: Vec<RecordSet>, applied_digest: String }` (vector order is priority); `Diagnostic { set_id: String, line: usize, message: String }`; `Origin { set_id: String, set_name: String, line: usize, ip: String }`; `MergeResult { content: String, overrides: Vec<Override> }`, where `Override { domain: String, winner: Origin, loser: Origin }`. `AppError` carries a stable code and human-readable message, with diagnostics when relevant. IDs are opaque strings generated by the coordinator, never paths.

Parsing API: `parse(set: &RecordSet) -> Result<ParsedSet, Vec<Diagnostic>>`. `ParsedSet` owns parsed lines, with each record retaining its line number, parsed `std::net::IpAddr`, domain aliases and comment. Merging API: `merge(sets: &[RecordSet]) -> Result<MergeResult, Vec<Diagnostic>>`. Disabled sets are ignored by merge; explicit save validates the edited Set even when disabled.

Storage API: `Store::open(dir: PathBuf) -> Result<Store, AppError>`, `load() -> Result<Option<Config>, AppError>`, `initialize(raw_hosts: &[u8]) -> Result<Config, AppError>`, `save(config: &Config)`, `save_pending(tx: &Pending)`, `load_pending() -> Result<Option<Pending>, AppError>`, `clear_pending()`. All fallible methods return `Result<_, AppError>`. `Pending { before: Config, candidate: Config, before_digest: String, target_digest: String, target_content: String }`. `digest(bytes: &[u8]) -> String` is SHA-256 hex, never a process-local hash.

Coordinator boundary: `HostsAccess` provides `read() -> Result<Vec<u8>, AppError>` and `apply(expected_digest: &str, content: &str) -> Result<(), AppError>`; `Service<H: HostsAccess>` owns Store and H. `Service::open(store, hosts) -> Result<Self, AppError>`, `snapshot(&mut self) -> Result<Snapshot, AppError>`, `change(&mut self, command: CommandEnvelope) -> Result<Snapshot, AppError>`. `Snapshot { config: Config, current: String, status: SyncStatus, overrides: Vec<Override>, diagnostics: Vec<Diagnostic> }`; status is `synced | externalChange | recoveryRequired`. Read failures return structured errors while the UI retains and marks its prior snapshot stale.

`Change` is a tagged enum: `Create { name }`, `Rename { id, name }`, `Save { id, content }`, `Toggle { id, enabled }`, `Delete { id }`, `Reorder { ids }`, `Reapply`, `ImportExternal { name }`. `CommandEnvelope { expected_revision, confirm_empty, change }` owns revision/confirmation fields exclusively; variant-local unknown fields are rejected. For save/reorder paths that would empty mappings, return `empty_confirmation_required` and allow an explicit confirmation parameter on the command envelope. All calls carry expected revision to reject stale UI commands. Deletion confirmation is UI-only; empty-output confirmation is also enforced in the coordinator. These command-envelope fields apply uniformly, rather than duplicate confirmation rules per action.

## Task 1: Hosts domain and deterministic priority merge

**Files:** Create `.gitignore`, `crates/hosts-core/Cargo.toml`, `src/{lib,model,parse,merge,error}.rs` under hosts-core, and `tests/{parse,merge}.rs`.

**Interfaces:** Produces the domain types, `parse`, `merge`, and `digest` contracts above. No file I/O or GUI-framework dependency. Dependency versions must be real available versions with a generated lockfile; do not invent lockfile checksums.

- [x] Write integration tests before the implementation. A representative exact assertion:

```rust
use hosts_core::{merge, RecordSet};
#[test]
fn priority_splits_aliases_and_preserves_ipv6() {
    let sets = vec![
        RecordSet { id: "high".into(), name: "high".into(), content: "10.0.0.2 EXAMPLE.test\n::1 example.test\n".into(), enabled: true },
        RecordSet { id: "low".into(), name: "low".into(), content: "10.0.0.1 example.test alias.test\n".into(), enabled: true },
    ];
    let result = merge(&sets).unwrap();
    assert!(result.content.contains("10.0.0.2"));
    assert!(result.content.contains("::1"));
    assert!(result.content.contains("10.0.0.1 alias.test"));
    assert_eq!(result.overrides.len(), 1);
    assert_eq!(result.overrides[0].loser.set_id, "low");
}
```

- [x] Run `cargo test --manifest-path crates/hosts-core/Cargo.toml --offline`; capture expected missing-export failure. If dependency cache is incomplete, run without offline once, record failure, and use a minimal standard-library parse/merge harness for independent logic rather than claim Cargo passed.
- [x] Implement parsing with `line.split_once('#')`, `split_whitespace()` and `str::parse::<IpAddr>()`. Accept UTF-8 BOM at the start, LF/CRLF, ASCII hostnames and single labels; reject URLs, ports, wildcard, NUL, empty aliases, labels over 63 bytes, and names over 253 bytes. Accept a trailing dot, canonicalize it for conflict comparison, and do not implement a second DNS resolver. Non-ASCII domains must be entered in ASCII/Punycode form for v1; report an actionable validation error instead of silently transforming.
- [x] Implement merge using a canonical `(lowercase_domain_without_terminal_dot, is_ipv6)` key. For each enabled Set in priority order, identify its last occurrence for each key, then select the first Set with that key. Render records in Set/source order, retaining only winning aliases. Keep comments and blank lines, omit fully shadowed records, and return winning/losing origins. Exact duplicate aliases on a record are emitted once.

```rust
// Apply inside the selection pass after resolving each Set's last occurrence.
use std::collections::hash_map::Entry;
match winners.entry(key) {
    Entry::Vacant(slot) => { slot.insert(origin); }
    Entry::Occupied(slot) => {
        overrides.push(Override { domain, winner: slot.get().clone(), loser: origin });
    }
}
```

- [x] Add/run focused assertions for malformed IP, trailing inline comment, disabled malformed Set ignored by merge, same-Set last-wins, duplicate mapping, empty input, IPv6 and preserved line numbers; run formatting and Clippy when dependencies resolve.
- [x] Commit only Task 1 files with `feat: add hosts parsing and priority merge`; obtain independent spec/quality review.

## Task 2: Durable initialization, configuration and recovery records

**Files:** Create `crates/hosts-core/src/store.rs`, `tests/store.rs`; modify `lib.rs` and `model.rs` for Store/Pending exports.

**Interfaces:** Consumes Config and digest. Produces Store/Pending API above. Storage files are `config.json`, `pending.json`, `original-hosts`, with private permissions; temp files stay in the same directory.

- [x] Write a failing initialization test using a temporary directory:

```rust
let store = Store::open(temp.path().to_path_buf()).unwrap();
let config = store.initialize(b"# local\r\n127.0.0.1 localhost\r\n").unwrap();
assert_eq!(config.sets[0].name, "Local");
assert!(config.sets[0].enabled);
assert_eq!(std::fs::read(temp.path().join("original-hosts")).unwrap(), b"# local\r\n127.0.0.1 localhost\r\n");
assert_eq!(store.load().unwrap().unwrap().sets[0].content, config.sets[0].content);
```

- [x] Run `cargo test --manifest-path crates/hosts-core/Cargo.toml --test store --offline` and capture RED.
- [x] Implement exclusive original-backup creation, UTF-8 decoding (preserve source string/BOM), schema/version and unique-ID validation on load; initialize Config with one enabled Local and the original digest. An existing backup is reused only for incomplete initialization, never replaced.
- [x] Implement serialized writes through an exclusively created same-directory tempfile, `write_all`, `sync_all`, then an OS-correct atomic replacement. Use a vetted tempfile persistence API rather than Windows delete-then-rename. On Unix sync parent directory after rename; explicitly report platforms where durability guarantees differ.

```rust
let bytes = serde_json::to_vec_pretty(config)
    .map_err(AppError::from)?;
let mut temp = tempfile::NamedTempFile::new_in(&self.dir).map_err(AppError::from)?;
use std::io::Write;
temp.write_all(&bytes).map_err(AppError::from)?;
temp.as_file().sync_all().map_err(AppError::from)?;
temp.persist(self.dir.join("config.json")).map_err(|e| AppError::from(e.error))?;
```

- [x] Test missing config, corrupt/unknown version, interrupted initialization, immutable original backup, pending roundtrip, and empty directory recovery. Do not silently reset corrupt user data.
- [x] Run focused tests then the package suite; commit `feat: persist record sets and recovery transactions`; obtain task review.

## Task 3: Transactional automatic application and external changes

**Files:** Create `crates/hosts-core/src/service.rs`, `tests/service.rs`; modify model/error exports.

**Interfaces:** Consumes merge and Store; produces Service, HostsAccess, Snapshot, SyncStatus, Change and command envelope `{ expected_revision, confirm_empty, change }`. UI command handlers in Task 5 depend on these exact semantics.

- [x] Write a fake HostsAccess backed by `Rc<RefCell<Vec<u8>>>` (or thread-safe equivalent) that compares the expected digest and can inject cancellation/write/readback errors. Test cancellation does not change disk, committed Set state or revision; successful apply updates all three.

```rust
assert_eq!(after_cancel.config.revision, before.config.revision);
assert_eq!(after_cancel.current, before.current);
assert_eq!(after_success.config.revision, before.config.revision + 1);
assert_eq!(after_success.current, fake_hosts.read_text());
```

- [x] Run focused service tests and observe failure. Implement candidate config changes on a clone; validate IDs, exact reorder permutation and nonempty trimmed names. New Sets are disabled. Reject stale expected revisions. Save validates disabled Sets too. Deleting a disabled Set and renaming are local-only commits.
- [x] Use this order for system-changing commands:

```text
read disk -> detect external change -> merge candidate -> confirm empty output
persist Pending -> HostsAccess.apply(expected digest, rendered content)
read disk -> verify target digest -> Store.save(candidate) -> clear Pending
return fresh Snapshot
```

- [x] If rendered content equals disk bytes, update local revision without elevation; do not skip external-change resolution simply because a candidate happens to match. Explicit Reapply and ImportExternal resolve external state using a fresh snapshot, still guarded by digest comparison during apply. Import creates a highest-priority enabled Set; extra mappings from old Sets remain active. Return invalid-import content to the UI as a draft, without committing an invalid Set.
- [x] Implement startup recovery by comparing current digest with pending target/before digests; finish candidate commit, abandon unstarted transaction, or enter recoveryRequired. After an uncertain apply error, inspect actual disk; retain pending until reconciliation, never guess that failure means no write.
- [x] Test all CRUD actions, reorder, save-disabled no write, empty output confirmation, external refresh/reapply/import, stale revision, pending before/after/unrelated disk, and commit failure after system write. Run package tests; commit `feat: coordinate automatic hosts application and recovery`; review.

## Task 4: Restricted helper and on-demand platform authorization

**Status:** Source implementation and independent security/spec review approved through `4840d09`; helper 18 and platform 6 tests pass on Darwin. Native Windows/Linux compilation, protected installation, bundle validation and authorized smoke checks remain Task 7 release gates.

Implementation refinement: place `SystemHosts` and authorization adapters in the standalone `crates/hosts-platform` package so their tests do not require unavailable GUI dependencies. Export `SystemHosts::new(helper_path: PathBuf) -> Result<Self, AppError>` and implement `HostsAccess`; resolve the target internally. Task 6 supplies this concrete adapter to Task 5's generic worker. The helper crate may expose its typed request protocol through `src/lib.rs` for reuse. All packages use Rust 1.100.1 or newer.

**Files:** Create `crates/hosts-helper/{Cargo.toml,src/main.rs,src/protocol.rs,src/replace.rs,tests/protocol.rs,tests/replace.rs}`, `crates/hosts-platform`, `crates/xtask/{Cargo.toml,src/main.rs}`, `docs/platform-validation.md`.

**Interfaces:** Helper request `{ version: 1, expectedDigest: string, targetDigest: string, content: string }`; no target path or shell command field. CLI accepts only `apply-hosts --request <absolute file>`. Structured result includes `code` and `message`; helper exit success is not sufficient without coordinator readback. `SystemHosts` implements HostsAccess from Task 3.

- [ ] Test protocol validation before implementation: reject unknown fields/version, oversized requests (> 8 MiB), digest mismatch, invalid hosts, relative request paths and symlink request/target files. Use temporary fixtures and a private replacement function accepting a fixture target; production CLI must never expose a target override.
- [ ] Run helper tests for RED. Implement bounded read from one opened request descriptor, no-follow/open-and-fstat checks where supported, private user-owned request permissions and safe parent, and all payload checks before privilege-sensitive mutation. Resolve the production target internally; Unix `/etc/hosts` may traverse system `/etc` symlink on macOS, so canonicalize known system directories while rejecting a substituted final hosts symlink. Refuse unexpected file types/hardlinks. Preserve file ACL/security metadata via platform APIs; no delete-then-create gap.
- [ ] Back up original bytes to a protected sibling file, exclusively stage replacement in the destination directory, preserve required metadata, flush, compare current content again immediately before replacement, replace atomically where supported, and read back. Preserve the backup on uncertain failure. Bound backup rotation and never overwrite the backup needed for active recovery.
- [ ] Implement Linux direct `Command::new("pkexec").arg(helper).arg("apply-hosts").arg("--request").arg(request)`; no shell and no persistent polkit credential retention policy. Return actionable missing-agent/cancel/denial errors.
- [ ] Implement macOS `/usr/bin/osascript` with the following static program and executable/request paths as argv, never interpolated source:

```applescript
on run argv
    set helperPath to item 1 of argv
    set requestPath to item 2 of argv
    do shell script (quoted form of helperPath & " apply-hosts --request " & quoted form of requestPath) with administrator privileges
end run
```

- [ ] Implement Windows ShellExecuteExW with `runas`, `SEE_MASK_NOCLOSEPROCESS`, fixed helper executable, correctly quoted `apply-hosts --request` arguments, wait and exit-code capture, close process handles. Use GetSystemDirectoryW for the hosts path and report cancellation distinctly. Read official SDK/package definitions before implementing unfamiliar bindings; if absent, record blocker rather than fabricate API signatures.
- [ ] Build helper for the selected target using the std-only Rust xtask and place it at `dist/bin/<target>/hosts-helper[.exe]`, ready to ship alongside the native desktop executable. Test argv quoting for spaces, apostrophes and Unicode without elevation; test replacement against temp paths only. Verify helper packaging from a built bundle. Record native OS authorization/write smoke checks as not run unless actually performed with authorization.
- [ ] Treat `dist/` as packaging input only. Production install puts the helper at an ordinary-user-non-writable protected location; verify ownership/ACL, safe ancestors and executable identity at authorization time. No persistent service is installed and automated validation never performs a privileged installation. Retain/rotate protected last-preimage backups without permanently blocking subsequent valid operations; preserve typed helper errors, and support Windows alternate-administrator authorization with owner-only writes and administrator-readable request transport.
- [ ] Commit `feat: add restricted hosts helper and platform elevation`; require independent security/spec/quality review before wiring real apply into GUI.

## Task 5: Rust UI state and serial background service boundary

**Status:** Complete and independently reviewed through `5c3417f`; 26 tests, formatting and strict Clippy pass on Rust 1.100.1. Confirmations bind to exact Save intent and validate deferred selection targets after snapshot updates.

**Files:** Create `crates/hosts-ui/{Cargo.toml,src/lib.rs,src/session.rs,src/worker.rs,tests/session.rs,tests/worker.rs}`. No GUI framework dependency in this package.

**Interfaces:** Consume actual hosts-core `Snapshot`, `AppError`, `Change`, `CommandEnvelope`, `Service<H>` and `HostsAccess`. Produce `Selection::Current | RecordSet(String)`; `Session` tracks selection, committed snapshot, drafts, busy request token, stale-read state and confirmation intent. `Worker<H>` owns the Service on a background thread, serializes typed requests and emits typed results. UI model does not duplicate parsing or merging.

- [x] Write state tests before code. A minimal required behavior example (test fixture constructs the actual public Snapshot fields):

```rust
let mut session = Session::new(snapshot);
session.select(Selection::RecordSet("local".into())).unwrap();
session.edit("127.0.0.2 example.test\n".into()).unwrap();
let command = session.begin_save().unwrap();
assert_eq!(command.expected_revision, 0);
assert!(session.is_busy());
let request_id = session.active_request_id().unwrap();
session.complete(request_id, Err(AppError::new("authorization_cancelled", "cancelled")), None);
assert_eq!(session.draft("local"), Some("127.0.0.2 example.test\n"));
assert_eq!(session.snapshot().config.revision, 0);
```

- [x] Run `cargo test --manifest-path crates/hosts-ui/Cargo.toml --offline` and capture missing API RED. Implement `Session::new(Snapshot)`, `select(Selection) -> Result<(), AppError>`, `edit(String)`, `begin_save() -> Result<CommandEnvelope, AppError>`, `active_request_id() -> Option<u64>`, `complete(u64, Result<Snapshot, AppError>, Option<Snapshot>)`, `draft(&str) -> Option<&str>`, `snapshot() -> &Snapshot`, and `is_busy() -> bool`. Completion rejects mismatched request IDs without mutating state. Editing Current must return a read-only error. Dirty selection changes require an explicit save/discard/cancel path; no optimistic committed configuration.

- [x] Add command preparation and confirmation APIs for create/rename/toggle/delete/reorder/reapply/import. Deletion and empty-output confirmations are explicit; empty confirmation retries preserve exact intent and refresh the revision rather than approve unrelated actions. Preserve error diagnostics and invalid-import raw draft. Refresh failure retains last Current but marks it stale; failed apply uses any freshly observed snapshot to reflect actual disk while keeping unsaved text.

- [x] Keep commands in the existing Rust domain types, not a parallel JSON/JavaScript model:

```rust
CommandEnvelope {
    expected_revision: self.snapshot.config.revision,
    confirm_empty: false,
    change: Change::Save { id, content },
}
```

- [x] Implement the background boundary with standard Rust channels. Requests carry a monotonically increasing UI request ID; results echo it. A single worker serializes Service initialization, snapshot and change calls. On a change failure attempt a fresh snapshot and return both the original error and optional observed state; do not mask failure if refresh also fails.

```rust
pub enum Request {
    Refresh { id: u64 },
    Change { id: u64, command: CommandEnvelope },
    Stop,
}
pub struct Response {
    pub id: u64,
    pub result: Result<Snapshot, AppError>,
    pub observed: Option<Snapshot>,
}
```

- [x] Use a temporary Store and in-memory Send-capable HostsAccess to test request order, busy rejection, stale-result rejection, cancellation preserving draft, successful commit clearing only saved drafts, read failure stale indication, immutable Current, delete/empty/dirty confirmation and shutdown. Do not access real hosts or require a display server.
- [x] Run focused tests, full package tests, fmt and Clippy; commit `feat: add native UI state and background service worker`; independent review.

## Task 6: Verified gpui-kit application integration

**Status:** Desktop static source review approved through `a07ccf5`. Eighteen isolated path/reorder/document/state checks and syntax formatting passed. GUI dependency resolution/typecheck/lockfile and native OS pre-close confirmation remain blocked; this task is not complete.

**Current gate:** Source evidence available from the user-provided checkout; proceed after Task 5 review. Use the fixed revision and API references in `docs/gpui-kit-integration.md`. Resolve dependencies offline first; compilation/lockfile generation remains a distinct gate if transitive dependencies are missing. Never invent GPUI APIs or lockfile checksums.

**Files after gate:** `crates/hosts-desktop/Cargo.toml`, `src/{main,app,sidebar,editor,current,dialogs,paths}.rs`, upstream-required assets/native tests, `docs/gpui-kit-integration.md`.

**Interfaces:** Native view owns Session; native event handlers submit existing typed requests to Worker and apply matching responses on the UI thread. GUI never performs privileged writes, duplicates merge decisions or sends generic executable paths.

- [x] Read user-provided local checkout and establish canonical identity at revision `0cd3867e6f44e39b164b1eeb802a1fc970689b75`. For a network-enabled environment, retrieval can use:

```sh
git clone --depth 1 https://github.com/longbridge/gpui-kit .cache/gpui-kit
git -C .cache/gpui-kit rev-parse HEAD
cargo metadata --manifest-path .cache/gpui-kit/Cargo.toml --no-deps --format-version 1
```

- [ ] Record actual repository identity/redirect, package and import names, pinned version/commit, Rust compatibility, license/resource requirements, examples and platform CI evidence in `docs/gpui-kit-integration.md`. Select an upstream version verified to compile with Rust 1.100.1; do not silently raise the user-approved minimum or drop a platform. If no compatible supported version exists, report the concrete incompatibility.
- [ ] Bootstrap from `examples/hello_world`: `application().with_assets(gpui_kit::assets::Assets).run`, `gpui_kit::init(cx)`, then `gpui_kit::open_window(WindowOptions::default(), cx, ...)`. Own `Entity<InputState>` and retained subscriptions (`examples/input`); render `Input` and `Button`, notify after updates. Use `ListDelegate`/`ListState` or source-supported rows for RecordSets. Retain GPUI tasks, execute worker waits in background, and update the view on the UI thread. Verify multiline editor, close interception, focus and drag callbacks against concrete upstream source before implementing each.
- [ ] Implement the approved two-column layout: fixed Current; prioritized RecordSets with switches, drag and keyboard reorder; right-hand read-only Current or editable multiline hosts source with line numbers, diagnostics and override provenance. Connect all callbacks to reviewed Session/Worker APIs.
- [ ] Support Ctrl/Cmd+S, dirty save/discard/cancel on selection/close, busy state during authorization, delete/empty confirmations, focus/manual refresh and explicit external import/reapply. Apply results only on the GUI thread; keep responsiveness while elevation waits.
- [ ] Resolve private application data directories using documented native conventions and internal code, never user-editable command paths. Resolve the helper at the OS-protected installation location specified by hosts-platform; user-writable dist output is packaging input only. Register embedded GPUI Assets and bundle required resources according to upstream guidance.
- [ ] Run native compile, upstream-supported GUI tests and real window smoke checks. Report missing display/GPU/OS environment honestly. Commit only after source review; no simulated browser frontend as a substitute.

## Task 7: Rust-only six-target verification and native packaging

**Status:** CI, build/staging tooling and docs implemented; independent source review approved through `6f368c6`, followed by whole-branch static review and scoped fixes through `d8497e1`. The independent packages now pass 113 tests and xtask passes 13, with formatting and strict Clippy. Both CI matrices define six targets × two toolchains. Actual Darwin arm64 release helper build passed after the ACL fixes; GUI build remains blocked before compilation, so native product packaging and six-target runtime delivery are not complete.

**Files:** `.github/workflows/verify.yml`, `crates/xtask/src/main.rs`, `README.md`, `docs/development.md`, `docs/platform-validation.md`, native package manifests/resources after upstream gate.

**Interfaces:** Build core/helper/platform/UI state independently; native GUI is a separate explicit gate. Produced artifact layout places the desktop executable, fixed helper and required assets together. Do not report a helper-only archive as the GUI product.

- [x] Define native verification for these six target triples:

```text
x86_64-pc-windows-msvc
aarch64-pc-windows-msvc
x86_64-unknown-linux-gnu
aarch64-unknown-linux-gnu
x86_64-apple-darwin
aarch64-apple-darwin
```

- [ ] Test Rust 1.100.1 baseline and newer stable. Use verified hosted runner labels or explicitly documented self-hosted OS/architecture labels. Record native versus cross-compilation; neither proves runtime authorization behavior.
- [ ] Core/helper/platform/hosts-ui checks run using locked Cargo dependencies, package tests, fmt and Clippy. Once Task 6 is implemented, desktop compile and bundle checks are mandatory rather than silently skipped. Missing GUI source/dependency support keeps the desktop delivery status blocked.
- [x] Use the std-only Rust xtask for helper builds and target checks, with target allowlist and native executable suffix. Example:

```sh
cargo run --manifest-path crates/xtask/Cargo.toml -- helper --target aarch64-apple-darwin --release
cargo test --manifest-path crates/hosts-core/Cargo.toml --locked
cargo test --manifest-path crates/hosts-helper/Cargo.toml --locked
cargo test --manifest-path crates/hosts-platform/Cargo.toml --locked
cargo test --manifest-path crates/hosts-ui/Cargo.toml --locked
```

- [ ] Populate native GUI prerequisite and packaging commands from verified gpui-kit docs, not the removed web framework. Linux baseline remains explicitly documented; window system/GPU/native library requirements must come from actual upstream source. macOS and Windows packages include the same-architecture helper.
- [x] Document user workflows, Local import/backup, priority, saved versus applied state, recovery, external changes, permission prompts and DNS-cache limitations. Development instructions use Rust/Cargo; no JavaScript runtime is needed for the selected architecture.
- [x] Evidence table columns: OS/arch, Rust version, core/helper/platform/UI-state tests, GUI compile, bundle, launch, authorize, write/readback, cancel/recovery. Record not-run/blocked with actual reason; no release, signing, push or real hosts modification is implied.
- [x] Complete independent whole-branch review and focused fix/recheck. Final delivery names implemented and verified artifacts separately from GPUI/upstream/OS gaps.

## Coverage and execution status

Tasks 1–5 are implemented and independently reviewed. Task 6 native desktop source and Task 7 CI/staging/docs have also passed static review, including the final macOS ACL and confirmation fixes. Fresh independent tests total 113 (core 60, helper 19, platform 7, UI state 27), with 13 xtask tests. GUI dependency resolution/lockfile/typecheck, portable native pre-close confirmation, six-target native validation and product installation remain incomplete. The provided HTTP proxy was retried for GitHub/crates.io; three direct connections to `127.0.0.1:7897` still returned sandbox `EPERM`. Work can resume at those concrete external gates without redoing the reviewed core or source implementation.

User explicitly authorized the framework correction and continued development. Update documents and implementation without another architecture approval round. Stop only when verified complete or no meaningful safe work remains under an explicit external blocker. Preserve successful work; do not fabricate upstream compatibility or working GUI artifacts.
