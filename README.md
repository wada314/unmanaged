# unmanaged

`Vec<T, A>` and `Box<T, A>` store their allocator in the value. A struct that holds many of them stores a separate copy of `A` in every field. When `A` is larger than a zero-sized type, that repetition is wasted space: one allocator owned by the parent could serve every field.

`unmanaged` removes that copy. `UnmanagedBox`, `UnmanagedVec`, and `UnmanagedString` keep the allocator *type*, so allocation and free stay type-checked, but they do not store the allocator *instance*. The parent owns one `A` and passes it in only when a field needs to grow or be freed. What remains in the field is the buffer. A vector or string also stores its length and capacity.

A zero-sized allocator such as `Global` occupies no space either way. The saving appears when `A` carries state. Storing a pointer-sized allocator handle such as `&MyAllocator` once in the parent avoids repeating it inside every collection field.

These types are `no_std`. A value no longer knows how to free itself, so dropping it panics. Free it by calling its `deallocate` method — `UnmanagedBox::deallocate`, `UnmanagedVec::deallocate`, or `UnmanagedString::deallocate` — and pass the allocator that owns the buffer. Nested unmanaged values are freed by that same call through `DeallocateIn`.

## Example

Storing `&MyAllocator` once in `Record` instead of inside every collection field saves one pointer per additional field.

`UnmanagedVec::with_alloc` and `UnmanagedVec::deallocate` are `unsafe` methods: the value does not remember which allocator owns the buffer, so you must pass the same one that created it. The guard is essentially a mutable reference. While it lives, the unmanaged value stays borrowed and you mutate the buffer through the guard, as you would through `&mut Vec<T, A>`. Dropping the guard writes the pointer, length, and capacity back. It does not free the buffer.

```rust
use core::mem::size_of;
use unmanaged::{String, UnmanagedString, UnmanagedVec};

struct Record<'a> {
    alloc: &'a MyAllocator,
    label: UnmanagedString<&'a MyAllocator>,
    values: UnmanagedVec<u32, &'a MyAllocator>,
}

impl<'a> Record<'a> {
    fn new_in(alloc: &'a MyAllocator) -> Self {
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
    label: String<&'a MyAllocator>,
    values: Vec<u32, &'a MyAllocator>,
}

fn main() {
    // 7 words (1 `&MyAllocator` + 2 * 3) vs 8 words (2 * 4).
    // Each additional collection field saves another pointer.
    assert!(size_of::<Record<'_>>() < size_of::<ManagedRecord<'_>>());

    let alloc = MyAllocator::new();
    let mut record = Record::new_in(&alloc);

    {
        // SAFETY: `record.alloc` owns `record.label` and `record.values`.
        let mut label = unsafe { record.label.with_alloc(record.alloc) };
        label.push_str("item");
        let mut values = unsafe { record.values.with_alloc(record.alloc) };
        values.extend([1, 2, 3]);
    }

    assert_eq!(&record.label as &str, "item");
    assert_eq!(&record.values as &[u32], &[1, 2, 3]);

    // drop(record); // panics: its unmanaged fields cannot free themselves
    record.deallocate();
}
```

## Implementing `Drop` with `ManuallyDrop`

When a parent struct owns the allocator and callers should be able to drop it normally, wrap each unmanaged field in `ManuallyDrop` (`#[repr(transparent)]`, no extra size) and release them in `Drop` via `ManuallyDrop::take`:

```rust
use core::mem::ManuallyDrop;
use unmanaged::{UnmanagedString, UnmanagedVec};

struct Record<'a> {
    alloc: &'a MyAllocator,
    label: ManuallyDrop<UnmanagedString<&'a MyAllocator>>,
    values: ManuallyDrop<UnmanagedVec<u32, &'a MyAllocator>>,
}

impl<'a> Record<'a> {
    fn new_in(alloc: &'a MyAllocator) -> Self {
        Self {
            alloc,
            label: ManuallyDrop::new(UnmanagedString::new(alloc)),
            values: ManuallyDrop::new(UnmanagedVec::new(alloc)),
        }
    }
}

impl Drop for Record<'_> {
    fn drop(&mut self) {
        // SAFETY: `self.alloc` owns both buffers, and `drop` runs once.
        unsafe {
            ManuallyDrop::take(&mut self.label).deallocate(&self.alloc);
            ManuallyDrop::take(&mut self.values).deallocate(&self.alloc);
        }
    }
}

fn main() {
    let alloc = MyAllocator::new();
    let mut record = Record::new_in(&alloc);

    {
        // SAFETY: `record.alloc` owns `record.label` and `record.values`.
        let mut label = unsafe { record.label.with_alloc(record.alloc) };
        label.push_str("item");
        let mut values = unsafe { record.values.with_alloc(record.alloc) };
        values.extend([1, 2, 3]);
    }

    assert_eq!(&record.label as &str, "item");
    assert_eq!(&record.values as &[u32], &[1, 2, 3]);

    drop(record);
}
```

## Derive macros

Enable the optional `derive` feature to re-export `#[derive(CloneIn, DefaultIn, DeallocateIn)]` from the `unmanaged-derive` proc-macro crate (located in `derive/`):

```toml
[dependencies]
unmanaged = { version = "0.2", features = ["derive"] }
```

```rust
use core::alloc::Allocator;
use unmanaged::{CloneIn, DeallocateIn, DefaultIn, UnmanagedString, UnmanagedVec};

#[derive(CloneIn, DefaultIn, DeallocateIn)]
struct Record<A: Allocator> {
    label: UnmanagedString<A>,
    values: UnmanagedVec<u32, A>,
}

fn main() {
    let alloc_backing = MyAllocator::new();
    let alloc = &alloc_backing;

    let mut record = Record::default_in(alloc);
    // SAFETY: `alloc` owns `record.label`.
    unsafe { record.label.with_alloc(alloc) }.push_str("item");
    // SAFETY: `alloc` owns `record.values`.
    unsafe { record.values.with_alloc(alloc) }.extend([1, 2, 3]);

    let other_backing = MyAllocator::new();
    let other_alloc = &other_backing;
    let copy = record.clone_in(other_alloc);
    assert_eq!(&copy.label as &str, "item");
    assert_eq!(&copy.values as &[u32], &[1, 2, 3]);

    // SAFETY: each record is released through the allocator that owns its buffers.
    unsafe {
        record.deallocate_in(&alloc);
        copy.deallocate_in(&other_alloc);
    }
}
```

The allocator type is inferred from a single `Allocator`-bounded type parameter (inline or in the `where` clause). When there is none, a fresh allocator type parameter is added to the generated `impl`. When there are multiple, implement the traits manually.

`CloneIn`, `DefaultIn`, and `DeallocateIn` accept `#[unmanaged(crate = path::to::unmanaged)]` on the struct or enum when `unmanaged` is re-exported or renamed (the path must point to the `unmanaged` crate itself, not only the traits). `DefaultIn` supports structs and enums with one variant marked `#[default]`. For unsupported shapes (unions, concrete allocators like `&MyAllocator` or `Global`, or custom bounds), implement the traits manually. Non-`Copy` standard containers such as `Option<UnmanagedString<A>>` or tuples/arrays containing unmanaged values do not implement `CloneIn` / `DefaultIn` / `DeallocateIn` (due to the `Copy` blanket impls); wrap them in a local derived enum or struct, or implement the traits manually. See the `unmanaged-derive` crate documentation for details.

## License

Licensed under the Apache License, Version 2.0.
