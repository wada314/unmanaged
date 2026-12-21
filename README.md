# unmanaged

`Vec<T, A>` and `Box<T, A>` store their allocator in the value. A struct that holds many of them stores a separate copy of `A` in every field. When `A` is larger than a zero-sized type, that repetition is wasted space: one allocator owned by the parent could serve every field.

`unmanaged` removes that copy. `UnmanagedBox`, `UnmanagedVec`, and `UnmanagedString` keep the allocator *type*, so allocation and free stay type-checked, but they do not store the allocator *instance*. The parent owns one `A` and passes it in only when a field needs to grow or be freed. What remains in the field is the buffer. A vector or string also stores its length and capacity.

A zero-sized allocator such as `Global` occupies no space either way. The saving appears when `A` carries state. A bump allocator is the usual case, and [`bumpalo`](https://crates.io/crates/bumpalo) is the de facto standard third-party crate for that in Rust, where `&Bump` is a pointer-sized allocator handle rather than a zero-sized type.

These types are `no_std`. A value no longer knows how to free itself, so dropping it panics. Free it by calling its `deallocate` method — `UnmanagedBox::deallocate`, `UnmanagedVec::deallocate`, or `UnmanagedString::deallocate` — and pass the allocator that owns the buffer. Nested unmanaged values are freed by that same call through `DeallocateIn`.

## Example

The example below uses [`bumpalo`](https://crates.io/crates/bumpalo), the de facto standard third-party bump/arena allocator in Rust. Storing `&Bump` once in `Record` instead of inside every collection field saves one pointer per additional field.

`UnmanagedVec::with_alloc` and `UnmanagedVec::deallocate` are `unsafe` methods: the value does not remember which allocator owns the buffer, so you must pass the same one that created it. The guard is essentially a mutable reference. While it lives, the unmanaged value stays borrowed and you mutate the buffer through the guard, as you would through `&mut Vec<T, A>`. Dropping the guard writes the pointer, length, and capacity back. It does not free the buffer.

```rust
use allocator_api2::vec::Vec;
use bumpalo::Bump;
use core::mem::size_of;
use unmanaged::{String, UnmanagedString, UnmanagedVec};

struct Record<'a> {
    alloc: &'a Bump,
    label: UnmanagedString<&'a Bump>,
    values: UnmanagedVec<u32, &'a Bump>,
}

impl<'a> Record<'a> {
    fn new_in(alloc: &'a Bump) -> Self {
        Self {
            alloc,
            label: UnmanagedString::new(alloc),
            values: UnmanagedVec::new(alloc),
        }
    }

    fn deallocate(self) {
        // SAFETY: `self.alloc` owns both buffers.
        unsafe {
            self.label.deallocate(&self.alloc);
            self.values.deallocate(&self.alloc);
        }
    }
}

struct ManagedRecord<'a> {
    label: String<&'a Bump>,
    values: Vec<u32, &'a Bump>,
}

fn main() {
    // 7 words (1 `&Bump` + 2 * 3) vs 8 words (2 * 4).
    // Each additional collection field saves another pointer.
    assert!(size_of::<Record<'_>>() < size_of::<ManagedRecord<'_>>());

    let bump = Bump::new();
    let mut record = Record::new_in(&bump);

    {
        // SAFETY: `record.alloc` owns `record.label` and `record.values`.
        let mut label = unsafe { record.label.with_alloc(record.alloc) };
        label.push_str("item");
        let mut values = unsafe { record.values.with_alloc(record.alloc) };
        values.extend([1, 2, 3]);
    }

    assert_eq!(&*record.label, "item");
    assert_eq!(&record.values[..], &[1, 2, 3]);

    // drop(record); // panics: its unmanaged fields cannot free themselves
    record.deallocate();
}
```

## Derive macros

Enable the optional `derive` feature to re-export `#[derive(CloneIn, DefaultIn, DeallocateIn)]` from the `unmanaged-derive` proc-macro crate (located in `derive/`):

```toml
[dependencies]
unmanaged = { version = "0.2", features = ["derive"] }
```

```rust
use allocator_api2::alloc::Allocator;
use bumpalo::Bump;
use unmanaged::{CloneIn, DeallocateIn, DefaultIn, UnmanagedString, UnmanagedVec};

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct Record<A: Allocator> {
    label: UnmanagedString<A>,
    values: UnmanagedVec<u32, A>,
}

fn main() {
    let bump = Bump::new();
    let alloc = &bump;

    let mut record = Record::default_in(alloc);
    // SAFETY: `alloc` owns `record.label`.
    unsafe { record.label.with_alloc(alloc) }.push_str("item");
    // SAFETY: `alloc` owns `record.values`.
    unsafe { record.values.with_alloc(alloc) }.extend([1, 2, 3]);

    let other_bump = Bump::new();
    let other_alloc = &other_bump;
    let copy = record.clone_in(other_alloc);
    assert_eq!(&*copy.label, "item");
    assert_eq!(&copy.values[..], &[1, 2, 3]);

    // SAFETY: each record is released through the allocator that owns its buffers.
    unsafe {
        record.deallocate_in(&alloc);
        copy.deallocate_in(&other_alloc);
    }
}
```

The allocator type is inferred from a single `Allocator`-bounded type parameter (inline or in the `where` clause). When there is none, a fresh allocator type parameter is added to the generated `impl`. When there are multiple, implement the traits manually.

`CloneIn` and `DeallocateIn` take no helper attributes. `DefaultIn` supports structs and enums with one variant marked `#[default]`. For unsupported shapes (unions, concrete allocators like `&Bump` or `Global`, custom bounds, or a renamed `unmanaged` dependency), implement the traits manually. Non-`Copy` standard containers such as `Option<UnmanagedString<A>>` or tuples/arrays containing unmanaged values do not implement `CloneIn` / `DefaultIn` / `DeallocateIn` (due to the `Copy` blanket impls); wrap them in a local derived enum or struct, or implement the traits manually. See the `unmanaged-derive` crate documentation for details.

## License

Licensed under the Apache License, Version 2.0.
