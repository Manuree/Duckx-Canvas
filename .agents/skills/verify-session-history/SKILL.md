---
name: verify-session-history
description: >-
  Checks Duckx Session undo, redo, transactions, and translate gestures
  against every short order of those calls. Use when editing session
  history, modal confirm or cancel, or Session::exec, or when an undo bug
  shows up only for a particular order of those calls.
---

# Session history event order

A test checks the orders someone wrote down. This check runs every sequence of five calls on a real `Session`.

## Property

While a drag or an undo transaction is open, undo and redo do nothing. A finished edit outside a transaction adds one undo step and throws away redo. Aborting a transaction puts the recorded objects back and does not push history. From a quiet session, undoing every step and redoing them restores the canvas and the epoch.

## Harm

A broken order deletes the object under an open drag, or leaves a redo that pastes a stale object on top of a new edit. A broken epoch makes a document look saved after an undo and a new edit.

## When to run

Run it when a change touches any of these:

- `crates/duckx-core/src/ops/history.rs` — `begin_transaction`, `commit_transaction`, `abort_transaction`, `commit`, `commit_held`, `undo`, `redo`, `discard_redo`
- `crates/duckx-core/src/session.rs` — `epoch`, `next_epoch`, `saved_epoch`, `mark_saved`, `modal`, `transaction`
- `crates/duckx-core/src/ops/mod.rs` — `Session::exec`
- `crates/duckx-core/src/ops/translate.rs` — `invoke_translate`, `modal_update`, `modal_confirm`, `modal_cancel`
- `crates/duckx-core/src/history_orders.rs` — the checker itself
- `crates/duckx-core/src/command.rs` — only if `Undo`, `Redo`, `BeginTransaction`, `CommitTransaction`, or `AbortTransaction` stop calling those `Session` methods

`Command` in `command.rs` forwards those five commands straight to the `Session` methods. The checker calls the methods. It does not parse command JSON.

## Run

From the repository root:

```
cargo test -p duckx-core --lib history_event_order -- --test-threads=1
```

A passing run is about one second after `duckx-core` is compiled. No extra tool is installed.

## How to read a failure

The panic names the five calls, the step that broke, and the canvas before and after that step. Calls are:

| Call | Code |
|---|---|
| Add | `Session::exec(AddObject)` of one rectangle |
| Undo | `Session::undo` |
| Redo | `Session::redo` |
| Begin | `Session::begin_transaction` |
| CommitTx | `Session::commit_transaction` |
| AbortTx | `Session::abort_transaction` |
| Arm | `Session::invoke_translate` |
| Nudge | `Session::modal_update` by 30 screen pixels |
| Seal | `Session::modal_confirm` |
| Cancel | `Session::modal_cancel` |
| Save | `Session::mark_saved` |

`undo N` is `History::len`. `redo N` is `History::redo_len`. `tx` is an open transaction. `modal Some(Translate)` is an open drag. An object is `slot:generation at (x, y)`.

Read the sequence as user actions. `Add -> Arm -> Undo` means: add a rectangle, start a drag, then undo. If the failure says undo returned true and the canvas went from one object to empty while `modal` was still `Some(Translate)`, the drag is still open on a deleted object.

## Real bug or modeling error

A real bug contradicts one of the rules below. The two breaks used to prove this check can fail, both reverted before the check was handed off:

- `Session::undo` ignored an open gesture. Sequence `Add -> Arm -> Undo`. Undo returned true, the undo stack went from 1 to 0, and the only object disappeared while Translate was still open.
- `Session::commit` stopped calling `discard_redo`. Sequence `Add -> Undo -> Add`. The second add appended an undo step but left `redo` at 1, so the undone rectangle was still waiting to come back.

A modeling error is the checker demanding something the rules do not. An open nudge is not a recorded transaction delta. `commit_transaction` on a transaction with no recorded edit must not push history and must not rewind that nudge. `abort_transaction` rolls back recorded deltas only. While a drag is open it may leave that drag's translation in place. Do not change product code to satisfy a checker that goes beyond these rules, and do not edit the checker until a real failure matches the rules.

## Rules the checker enforces

1. `undo` and `redo` return false and change nothing when a gesture or a transaction is open, or when their stack is empty. Otherwise they move exactly one step between the stacks and do not change `next_epoch` or the saved epoch.
2. `AddObject` during a gesture is `Rejected(ModalBusy)` and changes nothing. With no gesture it inserts one object and sets `epoch` to the new `next_epoch`. Outside a transaction that also appends one undo step and clears redo. Inside a transaction both stacks stay as they are.
3. `begin_transaction` returns false and changes nothing if a gesture or a transaction is already open. When it opens one, the canvas and both stacks stay as they are.
4. `commit_transaction` with nothing open returns false and changes nothing. An open transaction with no recorded edit closes without pushing history and without moving the canvas. One that recorded an edit appends one undo step, clears redo, and keeps the edited canvas. The call itself does not move `next_epoch`.
5. `abort_transaction` with nothing open returns false and changes nothing. Otherwise it closes the transaction, restores the epoch from begin, leaves both stacks as they were at begin, and restores objects recorded since begin. It does not close the gesture. A live drag's translation is not a recorded edit.
6. `invoke_translate` during a gesture is `Rejected(ModalBusy)`. With an empty selection it is `Rejected(PollFailed)`. On a selection it opens Translate and does not record history or move objects.
7. `modal_update` with no Translate gesture is rejected and changes nothing. During Translate it does not record history or add or remove objects. If every object from arm time is still there, the nudge moves one.
8. `modal_confirm` with no gesture is rejected and changes nothing. Otherwise it closes the gesture and keeps the live pose. No net move means no history. A move outside a transaction appends one undo step and clears redo. A move inside a transaction leaves both stacks untouched. A move sets `epoch` to the new `next_epoch`.
9. `modal_cancel` with no gesture is rejected and changes nothing. Otherwise it closes the gesture, records nothing, and puts every surviving object back to the pose from arm time.
10. `mark_saved` sets the saved epoch to the current epoch and changes nothing else. `is_dirty` is exactly `epoch != saved_epoch`. `can_undo` and `can_redo` match the stack lengths. `next_epoch` never falls, and it is never behind `epoch`.
11. When no gesture and no transaction are open at the end of a sequence, undoing until the undo stack is empty and redoing that many steps restores the canvas, both stack lengths, and the epoch.

## Bounds and assumptions

- Every sequence of exactly 5 calls from the eleven calls above. Shorter orders appear as prefixes. That is 11^5 = 161051 sessions.
- One rectangle per `Add`, parent `None`, on an 800 by 600 session. The drag starts at screen `(400, 300)` and each nudge moves 30 pixels right with no modifier keys.
- `next_epoch` only moves forward, so a new edit after undo gets a fresh epoch and stays dirty if the saved epoch was the one that was undone.
- The check does not cover coalesced bursts (`active_burst`), scale, rotate, line-endpoint, or payload-edit gestures, Alt-duplicate, wire splice on confirm, multi-object selections, parents, `mark_saved_at`, `mark_dirty`, `replace_document`, connections, or sequences longer than 5. A pass is this bound on this alphabet, not the whole editor.

## Coverage

| Code | What the sequences exercise |
|---|---|
| `Session::undo`, `Session::redo` | gate, stack move, epoch restore |
| `Session::commit`, `Session::discard_redo` | one undo step, redo cleared outside a transaction, stacks held inside one |
| `Session::begin_transaction`, `commit_transaction`, `abort_transaction` | refuse when busy, empty commit, recorded rollback |
| `Session::exec` | `ModalBusy` gate |
| `Session::invoke_translate`, `modal_update`, `modal_confirm`, `modal_cancel` | history only on a real move, cancel restores |
| `Session::mark_saved`, `is_dirty`, `next_epoch` | saved epoch and a forward-only epoch |

## Sync commit

`aef5ec7c92569d4eb3aea85f0ba45dc7975d31d4`

Confirmed against that commit on 2026-12-10. `session.rs`, `ops/history.rs`, `ops/translate.rs`, `ops/mod.rs`, and `command.rs` had no uncommitted diff at confirmation. The checker lives in `crates/duckx-core/src/history_orders.rs`, included from `lib.rs` under `#[cfg(test)]`.

Move this commit forward only after you re-read the functions in the coverage table, confirm the rules above still describe them, and the command passes. If the product code changed and you have not done that, say the verification is stale and run it before trusting it.
