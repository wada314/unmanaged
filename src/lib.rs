//! `unmanaged` provides heap-allocated collection types that do **not** store
//! their allocator inline. The allocator is supplied explicitly on every
//! operation that (de)allocates, so a parent struct can own a single allocator
//! and share it across many collection fields, reducing per-field memory
//! footprint.
//!
//! Because the allocator is absent from the collection itself, these types
//! cannot free themselves through the normal [`Drop`] mechanism. Instead they
//! must be released explicitly via a `deallocate(self, &alloc)` method. Dropping
//! such a value implicitly panics at runtime (see [`vec`]).
//!
//! Copying allocates a **new** buffer in a caller-supplied allocator via
//! [`trait@CloneIn`] / `clone_in` (safe). Nested unmanaged values are released through
//! [`trait@DeallocateIn`] so a container can free its elements without relying on
//! their panicking [`Drop`] impls.
//!
//! # Example
//!
//! Storing `&MyAllocator` once in `Record` instead of inside every collection
//! field saves one pointer per additional field:
//!
//! ```
//! # use core::alloc::{AllocError, Allocator, Layout};
//! # use core::ptr::NonNull;
//! # use std::alloc::Global;
//! # struct MyAllocator;
//! # impl MyAllocator {
//! #     fn new() -> Self {
//! #         Self
//! #     }
//! # }
//! # // SAFETY: delegates directly to `Global`.
//! # unsafe impl Allocator for MyAllocator {
//! #     fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
//! #         Global.allocate(layout)
//! #     }
//! #     unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
//! #         // SAFETY: `ptr` was allocated by `Global` through this allocator.
//! #         unsafe { Global.deallocate(ptr, layout) }
//! #     }
//! # }
//! use core::mem::size_of;
//! use unmanaged::{String, UnmanagedString, UnmanagedVec};
//!
//! struct Record<'a> {
//!     alloc: &'a MyAllocator,
//!     label: UnmanagedString<&'a MyAllocator>,
//!     values: UnmanagedVec<u32, &'a MyAllocator>,
//! }
//!
//! impl<'a> Record<'a> {
//!     fn new_in(alloc: &'a MyAllocator) -> Self {
//!         Self {
//!             alloc,
//!             label: UnmanagedString::new(alloc),
//!             values: UnmanagedVec::new(alloc),
//!         }
//!     }
//!
//!     fn deallocate(self) {
//!         // SAFETY: `self.alloc` owns both buffers.
//!         unsafe {
//!             self.label.deallocate(&self.alloc);
//!             self.values.deallocate(&self.alloc);
//!         }
//!     }
//! }
//!
//! struct ManagedRecord<'a> {
//!     label: String<&'a MyAllocator>,
//!     values: Vec<u32, &'a MyAllocator>,
//! }
//!
//! // 7 words (1 `&MyAllocator` + 2 * 3) vs 8 words (2 * 4).
//! // Each additional collection field saves another pointer.
//! assert!(size_of::<Record<'_>>() < size_of::<ManagedRecord<'_>>());
//!
//! let alloc = MyAllocator::new();
//! let mut record = Record::new_in(&alloc);
//!
//! {
//!     // SAFETY: `record.alloc` owns `record.label` and `record.values`.
//!     let mut label = unsafe { record.label.with_alloc(record.alloc) };
//!     label.push_str("item");
//!     let mut values = unsafe { record.values.with_alloc(record.alloc) };
//!     values.extend([1, 2, 3]);
//! }
//!
//! assert_eq!(&record.label as &str, "item");
//! assert_eq!(&record.values as &[u32], &[1, 2, 3]);
//!
//! // drop(record); // panics: its unmanaged fields cannot free themselves
//! record.deallocate();
//! ```
//!
//! # Implementing `Drop` with `ManuallyDrop`
//!
//! When a parent struct owns the allocator and callers should be able to drop
//! it normally, wrap each unmanaged field in
//! [`ManuallyDrop`](core::mem::ManuallyDrop) (`#[repr(transparent)]`, no extra
//! size) and release them in [`Drop`] via `ManuallyDrop::take`:
//!
//! ```
//! # use core::alloc::{AllocError, Allocator, Layout};
//! # use core::ptr::NonNull;
//! # use std::alloc::Global;
//! # struct MyAllocator;
//! # impl MyAllocator {
//! #     fn new() -> Self {
//! #         Self
//! #     }
//! # }
//! # // SAFETY: delegates directly to `Global`.
//! # unsafe impl Allocator for MyAllocator {
//! #     fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
//! #         Global.allocate(layout)
//! #     }
//! #     unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
//! #         // SAFETY: `ptr` was allocated by `Global` through this allocator.
//! #         unsafe { Global.deallocate(ptr, layout) }
//! #     }
//! # }
//! use core::mem::ManuallyDrop;
//! use unmanaged::{UnmanagedString, UnmanagedVec};
//!
//! struct Record<'a> {
//!     alloc: &'a MyAllocator,
//!     label: ManuallyDrop<UnmanagedString<&'a MyAllocator>>,
//!     values: ManuallyDrop<UnmanagedVec<u32, &'a MyAllocator>>,
//! }
//!
//! impl<'a> Record<'a> {
//!     fn new_in(alloc: &'a MyAllocator) -> Self {
//!         Self {
//!             alloc,
//!             label: ManuallyDrop::new(UnmanagedString::new(alloc)),
//!             values: ManuallyDrop::new(UnmanagedVec::new(alloc)),
//!         }
//!     }
//! }
//!
//! impl Drop for Record<'_> {
//!     fn drop(&mut self) {
//!         // SAFETY: `self.alloc` owns both buffers, and `drop` runs once.
//!         unsafe {
//!             ManuallyDrop::take(&mut self.label).deallocate(&self.alloc);
//!             ManuallyDrop::take(&mut self.values).deallocate(&self.alloc);
//!         }
//!     }
//! }
//!
//! let alloc = MyAllocator::new();
//! let mut record = Record::new_in(&alloc);
//!
//! {
//!     // SAFETY: `record.alloc` owns `record.label` and `record.values`.
//!     let mut label = unsafe { record.label.with_alloc(record.alloc) };
//!     label.push_str("item");
//!     let mut values = unsafe { record.values.with_alloc(record.alloc) };
//!     values.extend([1, 2, 3]);
//! }
//!
//! assert_eq!(&record.label as &str, "item");
//! assert_eq!(&record.values as &[u32], &[1, 2, 3]);
//!
//! drop(record);
//! ```
//!
//! # Derive macros
//!
//! Enable the optional `derive` Cargo feature to re-export
//! `#[derive(CloneIn, DefaultIn, DeallocateIn)]` from `unmanaged-derive` for
//! [`trait@CloneIn`], [`trait@DefaultIn`], and [`trait@DeallocateIn`]:
//!
//! ```
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! # use core::alloc::{AllocError, Layout};
//! # use core::ptr::NonNull;
//! # use std::alloc::Global;
//! # struct MyAllocator;
//! # impl MyAllocator {
//! #     fn new() -> Self {
//! #         Self
//! #     }
//! # }
//! # // SAFETY: delegates directly to `Global`.
//! # unsafe impl core::alloc::Allocator for MyAllocator {
//! #     fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
//! #         Global.allocate(layout)
//! #     }
//! #     unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
//! #         // SAFETY: `ptr` was allocated by `Global` through this allocator.
//! #         unsafe { Global.deallocate(ptr, layout) }
//! #     }
//! # }
//! use core::alloc::Allocator;
//! use unmanaged::{CloneIn, DeallocateIn, DefaultIn, UnmanagedString, UnmanagedVec};
//!
//! #[derive(CloneIn, DefaultIn, DeallocateIn)]
//! struct Record<A: Allocator> {
//!     label: UnmanagedString<A>,
//!     values: UnmanagedVec<u32, A>,
//! }
//!
//! let alloc_backing = MyAllocator::new();
//! let alloc = &alloc_backing;
//!
//! let mut record = Record::default_in(alloc);
//! // SAFETY: `alloc` owns `record.label`.
//! unsafe { record.label.with_alloc(alloc) }.push_str("item");
//! // SAFETY: `alloc` owns `record.values`.
//! unsafe { record.values.with_alloc(alloc) }.extend([1, 2, 3]);
//!
//! let other_backing = MyAllocator::new();
//! let other_alloc = &other_backing;
//! let copy = record.clone_in(other_alloc);
//! assert_eq!(&copy.label as &str, "item");
//! assert_eq!(&copy.values as &[u32], &[1, 2, 3]);
//!
//! // SAFETY: each record is released through the allocator that owns its buffers.
//! unsafe {
//!     record.deallocate_in(&alloc);
//!     copy.deallocate_in(&other_alloc);
//! }
//! # }
//! # #[cfg(not(feature = "derive"))]
//! # fn main() {}
//! ```
#![no_std]

extern crate alloc;

pub mod boxed;
pub mod string;
pub mod traits;
pub mod vec;

/// Internal re-exports used by `#[derive(...)]` macro expansions.
#[doc(hidden)]
pub mod __private {
    pub use ::core::alloc::Allocator;
}

pub use crate::boxed::UnmanagedBox;
pub use crate::string::String;
pub use crate::string::UnmanagedString;
pub use crate::traits::{CloneIn, DeallocateIn, DefaultIn, ToOwnedIn};
pub use crate::vec::UnmanagedVec;

#[cfg(feature = "derive")]
pub use ::unmanaged_derive::{CloneIn, DeallocateIn, DefaultIn};
