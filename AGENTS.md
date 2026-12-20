# AGENTS.md

Instructions for coding agents working in this repository. This file is the [AGENTS.md](https://agents.md/) entry point. Behaviour is documented in rustdoc on `src/lib.rs`.

## Overview

`no_std` allocator-aware containers that **do not store the allocator inline**: `UnmanagedBox`, `UnmanagedVec`, `UnmanagedString`. A parent (for example a puroro message) owns one `A` and passes it on allocate / free.

Because the allocator is not in the value, **implicit `Drop` panics**. Callers must `deallocate` explicitly (or go through [`DeallocateIn`](src/traits.rs) for nested values).

The optional `derive` Cargo feature re-exports `#[derive(CloneIn, DefaultIn, DeallocateIn)]` from the `unmanaged-derive` proc-macro crate under [`derive/`](derive/).

## Build, test, lint

```sh
cargo test
cargo test --all-features
cargo test --manifest-path derive/Cargo.toml
cargo +nightly miri test --all-features
cargo check --target x86_64-unknown-none --lib
cargo check --target x86_64-unknown-none --lib --all-features
cargo run --example ok_deallocate
cargo fmt --all
cargo clippy --all-targets
cargo clippy --all-targets --all-features
cargo clippy --manifest-path derive/Cargo.toml --all-targets
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --all-features
RUSTDOCFLAGS='-D warnings' cargo doc --manifest-path derive/Cargo.toml --no-deps
```

`cargo test` runs on the host (and runs rustdoc examples / doctests). `cargo +nightly miri test --all-features` is the same host suite under Miri, including `deallocate()`, `deallocate_buffer()`, `with_alloc()`, both `from_utf8_unchecked()` entry points, and derive integration tests. Leak checking stays on. The implicit-`Drop` panic tests are `#[cfg_attr(miri, ignore)]` because that panic happens before the buffer is freed. The library is `no_std`, so CI also checks it for `x86_64-unknown-none`, where `std` is absent and `alloc` is available. That target cannot run the test harness. CI: `.github/workflows/rust.yml` (host tests, the Miri job, and the `no_std` check).

`examples/bad_implicit_drop.rs` is expected to panic if run; it documents the forbidden path.

## Constraints

- Do not implement a silent `Drop` that frees memory. The panic-on-drop behaviour is the product.
- Construction / clone / free take the allocator as an argument (`DefaultIn`, `CloneIn`, `deallocate` / `DeallocateIn`). Do not add `Default` that picks `Global` and then ignore the caller's `A`.
- `allocator-api2` is the allocator trait (`default-features = false`, `features = ["alloc"]`).
- Keep the crate `no_std` + `extern crate alloc`.
- Do not add a `[workspace]` table to `Cargo.toml` or `derive/Cargo.toml`; `unmanaged` is vendored as a `puroro` workspace member submodule. Because `derive` is an optional path dependency, standalone `unmanaged` treats `derive/` separately (so invoke `unmanaged-derive` via `--manifest-path derive/Cargo.toml` and keep `derive/Cargo.lock` committed), while `cargo fmt --all` formats both crates.

## Code style

- Imports: `crate::` / `self::` for this crate; other paths start with `::`.
- Comments in English.

## Todo

Left for after 0.1.0. None of these block the first publish.

- Owned `IntoIterator` for `UnmanagedVec`. `&` and `&mut` iteration already exist. An owning iterator has to free the buffer, so it needs the allocator that created it.
- A clear-style API that releases nested unmanaged elements one by one through `DeallocateIn`. Bulk free stays `deallocate`. On a guard, `clear`, `truncate`, and `drain` call element `Drop`, which panics for unmanaged elements.
- Declare `rust-version` only after an MSRV is actually checked.
- Add `CHANGELOG.md` when release notes are worth keeping.
