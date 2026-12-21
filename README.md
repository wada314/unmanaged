# unmanaged

`Vec<T, A>` and `Box<T, A>` store their allocator in the value. A struct that holds many of them stores a separate copy of `A` in every field. When `A` is larger than a zero-sized type, that repetition is wasted space: one allocator owned by the parent could serve every field.

`unmanaged` removes that copy. `UnmanagedBox`, `UnmanagedVec`, and `UnmanagedString` keep the allocator *type*, so allocation and free stay type-checked, but they do not store the allocator *instance*. The parent owns one `A` and passes it in only when a field needs to grow or be freed. What remains in the field is the buffer. A vector or string also stores its length and capacity.

A zero-sized allocator such as `Global` occupies no space either way. The saving appears when `A` carries state. A bump allocator is the usual case, and [`bumpalo`](https://crates.io/crates/bumpalo) is the common crate for that.

These types are `no_std`. A value no longer knows how to free itself, so dropping it panics. Free it by calling its `deallocate` method — `UnmanagedBox::deallocate`, `UnmanagedVec::deallocate`, or `UnmanagedString::deallocate` — and pass the allocator that owns the buffer. Nested unmanaged values are freed by that same call through `DeallocateIn`.

## Example

`UnmanagedVec::with_alloc` and `UnmanagedVec::deallocate` are `unsafe` methods: the value does not remember which allocator owns the buffer, so you must pass the same one that created it. The guard is essentially a mutable reference. While it lives, the unmanaged value stays borrowed and you mutate the buffer through the guard, as you would through `&mut Vec<T, A>`. Dropping the guard writes the pointer, length, and capacity back. It does not free the buffer.

```rust
use allocator_api2::alloc::Global;
use unmanaged::UnmanagedVec;

fn main() {
    let mut values = UnmanagedVec::<u32, Global>::new(Global);

    {
        // SAFETY: `Global` owns this buffer.
        let mut guard = unsafe { values.with_alloc(Global) };
        guard.extend([1, 2, 3]);
    }

    assert_eq!(&values[..], &[1, 2, 3]);

    // drop(values); // panics: nothing here can free the buffer

    // SAFETY: same allocator as `new` and `with_alloc`.
    unsafe { values.deallocate(&Global) };
}
```

## Derive macros

Enable the optional `derive` feature to re-export `#[derive(CloneIn, DefaultIn, DeallocateIn)]` from the `unmanaged-derive` proc-macro crate (located in `derive/`):

```toml
[dependencies]
unmanaged = { version = "0.2", features = ["derive"] }
```

```rust
use allocator_api2::alloc::{Allocator, Global};
use unmanaged::{CloneIn, DeallocateIn, DefaultIn, UnmanagedString, UnmanagedVec};

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct Record<A: Allocator> {
    label: UnmanagedString<A>,
    values: UnmanagedVec<u32, A>,
}

fn main() {
    let mut record = Record::<Global>::default_in(Global);
    // SAFETY: `Global` owns `record.label`.
    unsafe { record.label.with_alloc(Global) }.push_str("item");
    // SAFETY: `Global` owns `record.values`.
    unsafe { record.values.with_alloc(Global) }.extend([1, 2, 3]);

    let copy = record.clone_in(Global);
    assert_eq!(&*copy.label, "item");
    assert_eq!(&copy.values[..], &[1, 2, 3]);

    // SAFETY: `Global` owns both records and their nested buffers.
    unsafe {
        record.deallocate_in(&Global);
        copy.deallocate_in(&Global);
    }
}
```

The allocator type is inferred from a single `Allocator`-bounded type parameter (inline or in the `where` clause). When there is none, a fresh allocator type parameter is added to the generated `impl`. When there are multiple, implement the traits manually.

`CloneIn` and `DeallocateIn` take no helper attributes. `DefaultIn` supports structs and enums with one variant marked `#[default]`. For unsupported shapes (unions, concrete allocators like `Global`, custom bounds, or a renamed `unmanaged` dependency), implement the traits manually. Non-`Copy` standard containers such as `Option<UnmanagedString<A>>` or tuples/arrays containing unmanaged values do not implement `CloneIn` / `DefaultIn` / `DeallocateIn` (due to the `Copy` blanket impls); wrap them in a local derived enum or struct, or implement the traits manually. See the `unmanaged-derive` crate documentation for details.

## License

Licensed under the Apache License, Version 2.0.
