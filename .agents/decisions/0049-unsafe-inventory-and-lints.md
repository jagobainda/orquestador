# Unsafe inventory and lints

## Context

A few Windows calls have no safe equivalent in std, process-wrap or Tauri 2: checking whether another PID is alive, keeping the system awake, coloring the title bar and clearing handle inheritance in a test fixture. The project forbids comments in code, so `// SAFETY:` comments cannot record why each call is sound, and nothing stopped new `unsafe` from appearing in the pure crates.

## Decision

The root manifest sets `unsafe_code = "deny"` in `[workspace.lints.rust]` and every member inherits it with `[lints] workspace = true`. `unsafe` lives only in minimal private functions marked `#[allow(unsafe_code)]`. Their safe signatures carry the invariant: they accept std handle types instead of raw handles, return owned handles, and turn OS failures into `io::Error`. Code that std or process-wrap already covers does not use FFI; the worker reads its leader's exit through `inner_mut().try_wait()`. `rg "allow\(unsafe_code\)"` lists the inventory:

| Function | Call | Invariant |
| --- | --- | --- |
| `open_for_wait` in `crates/orq-engine/src/supervisor/process/mod.rs` | `OpenProcess(PROCESS_SYNCHRONIZE)` | The PID is a `NonZeroU32`. `HandleOrNull` rejects the null failure and the resulting `OwnedHandle` is the only owner, closing the handle once. |
| `is_signaled` in the same module | `WaitForSingleObject` with a zero timeout | The `BorrowedHandle` keeps the handle open during the call, and the zero timeout never blocks. |
| `set_system_required` in `crates/orq-engine/src/supervisor/power.rs` | `SetThreadExecutionState(ES_CONTINUOUS \| ES_SYSTEM_REQUIRED)` and `SetThreadExecutionState(ES_CONTINUOUS)` | The call takes only constant flags and touches no memory. A zero return becomes `io::last_os_error`. The state belongs to the calling thread, so the `KeepAwake` guard is neither `Send` nor `Sync` and resets it in `Drop` on the thread that set it. |
| `paint_title_bar` in `src-tauri/src/main.rs` | `DwmSetWindowAttribute(DWMWA_CAPTION_COLOR)` | The HWND comes from the live `WebviewWindow`. The pointer and size describe a local `COLORREF` that outlives the call. The `HRESULT` is ignored because the color is cosmetic. |
| `stop_inheriting` in `crates/orq-engine/tests/process/fixture.rs`, test only | `SetHandleInformation(HANDLE_FLAG_INHERIT, 0)` | The `BorrowedHandle` keeps the std handle valid, and only its inherit flag changes. |

This ADR replaces `SAFETY` comments. `clippy::undocumented_unsafe_blocks` stays off because it requires them. `unsafe_op_in_unsafe_fn` is not added: edition 2024 already warns and there is no `unsafe fn`.

## Consequences

Any new `unsafe` fails the build unless it is a new minimal function with `#[allow(unsafe_code)]` and a row in this table. Macros from tokio, rust-embed and Tauri emit no `unsafe` into workspace code, including the release desktop build with `tauri/custom-protocol`. The lint level is `deny` rather than `forbid` because the engine and desktop crates need the local allowances and Cargo does not combine workspace lints with per-crate overrides.
