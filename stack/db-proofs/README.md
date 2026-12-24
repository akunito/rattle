# db_value (zero-`core` proved kernel)

`stack/db` does **not** use this crate; it is a standalone model beside the database, so changes in `stack/db` can drift away from it unseen.

`db_value` is a zero-dependency (`uses_core = False`) Rattle crate proving 15 pure kernel functions that mirror [`stack/db`](../db/README.md)'s core invariants, built and checked with the repository's own compiler and logic via Bazel (following `stack/crypto`).

## Proved functions ([`src/lib.rt`](src/lib.rt) ↔ [`specs/Lib.antt`](specs/Lib.antt))

- **ValueModel:** `fits`, `rank`, `of_truth`, `truth_int`
- **Kleene 3-valued logic:** `not_truth`, `and_truth`, `or_truth`, `keeps`
- **Aggregate steps:** `count_step`, `sum_step` (overflow-checked, `NULL`-skipping)
- **Schema & file bounds:** `schema_ok` (`pk => not_null`), `fits_rows` (biconditional `(result ≡ true) ↔ (n * each ≤ left)`)
- **Local equality helpers:** `eq_truth`, `eq_maybe_u8`, `eq_maybe_u64` (using local `MaybeU8`/`MaybeU64` instead of `core::option::Option` / `core::cmp::PartialEq`)

## Layout

- [`MODULE.bazel`](MODULE.bazel), [`BUILD.bazel`](BUILD.bazel), [`.bazelrc`](.bazelrc), [`.bazelversion`](.bazelversion) — Bazel workspace pointing to `../../rattle`
- [`src/lib.rt`](src/lib.rt) — zero-`core` library (`db_value`)
- [`specs/Lib.antt`](specs/Lib.antt) — mathematical specifications
- [`proofs/Lib.antt`](proofs/Lib.antt) — proof module (zero `Rattle.core` imports)
- [`check/src/main.rt`](check/src/main.rt) — exhaustive statically proved test suite (`ensures { result ≡ 0 }`): 6/6 `fits`, 9/9 `and_truth`, 9/9 `or_truth`, 3/3 `not_truth`/`keeps`/`of_truth`/`rank`, 4/4 `schema_ok`, `truth_int` classes, equality mismatches, and exact `u64::MAX` / `u64::MAX / 27` overflow boundaries
- [`ablation.sh`](ablation.sh) — `logic_test` target (`//:ablation_test`) verifying `rattle theorem` rejects planted bugs in `and_truth`, `fits_rows`, and `schema_ok`

## Build and test

From `stack/db-proofs/`:

```sh
bazel build //...
bazel test //...
```
