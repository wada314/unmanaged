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
//! A zero-sized allocator like `Global` shows no size saving. The example below
//! uses [bumpalo](https://crates.io/crates/bumpalo) (`allocator-api2` feature),
//! the de facto standard third-party bump/arena allocator in Rust, where `&Bump`
//! is a pointer-sized allocator handle. Storing `&Bump` once in `Record` instead
//! of inside every collection field saves one pointer per additional field:
//!
//! ```
//! use allocator_api2::vec::Vec;
//! use bumpalo::Bump;
//! use core::mem::size_of;
//! use unmanaged::{String, UnmanagedString, UnmanagedVec};
//!
//! struct Record<'a> {
//!     alloc: &'a Bump,
//!     label: UnmanagedString<&'a Bump>,
//!     values: UnmanagedVec<u32, &'a Bump>,
//! }
//!
//! impl<'a> Record<'a> {
//!     fn new_in(alloc: &'a Bump) -> Self {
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
//!     label: String<&'a Bump>,
//!     values: Vec<u32, &'a Bump>,
//! }
//!
//! // 7 words (1 `&Bump` + 2 * 3) vs 8 words (2 * 4).
//! // Each additional collection field saves another pointer.
//! assert!(size_of::<Record<'_>>() < size_of::<ManagedRecord<'_>>());
//!
//! let bump = Bump::new();
//! let mut record = Record::new_in(&bump);
//!
//! {
//!     // SAFETY: `record.alloc` owns `record.label` and `record.values`.
//!     let mut label = unsafe { record.label.with_alloc(record.alloc) };
//!     label.push_str("item");
//!     let mut values = unsafe { record.values.with_alloc(record.alloc) };
//!     values.extend([1, 2, 3]);
//! }
//!
//! assert_eq!(&*record.label, "item");
//! assert_eq!(&record.values[..], &[1, 2, 3]);
//!
//! // drop(record); // panics: its unmanaged fields cannot free themselves
//! record.deallocate();
//! ```
//!
//! # Derive macros
//!
//! Enable the optional `derive` Cargo feature to re-export
//! `#[derive(CloneIn, DefaultIn, DeallocateIn)]` from `unmanaged-derive` for
//! [`trait@CloneIn`], [`trait@DefaultIn`], and [`trait@DeallocateIn`]. Here
//! `Record` stores `bumpalo`'s `&Bump` handle once alongside derived
//! `RecordFields` and releases it via `Drop`:
//!
//! ```
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use allocator_api2::alloc::Allocator;
//! use allocator_api2::vec::Vec;
//! use bumpalo::Bump;
//! use core::mem::{ManuallyDrop, size_of};
//! use unmanaged::{CloneIn, DeallocateIn, DefaultIn, String, UnmanagedString, UnmanagedVec};
//!
//! #[derive(CloneIn, DefaultIn, DeallocateIn)]
//! struct RecordFields<A: Allocator> {
//!     label: UnmanagedString<A>,
//!     values: UnmanagedVec<u32, A>,
//! }
//!
//! struct Record<A: Allocator> {
//!     alloc: A,
//!     fields: ManuallyDrop<RecordFields<A>>,
//! }
//!
//! impl<A: Allocator + Clone> Record<A> {
//!     fn new_in(alloc: A) -> Self {
//!         let fields = RecordFields::default_in(alloc.clone());
//!         Self {
//!             alloc,
//!             fields: ManuallyDrop::new(fields),
//!         }
//!     }
//!
//!     fn clone_in(&self, alloc: A) -> Self {
//!         let fields = self.fields.clone_in(alloc.clone());
//!         Self {
//!             alloc,
//!             fields: ManuallyDrop::new(fields),
//!         }
//!     }
//! }
//!
//! impl<A: Allocator> Drop for Record<A> {
//!     fn drop(&mut self) {
//!         // SAFETY: `fields` is initialized until this single `take` in `drop`,
//!         // and `self.alloc` owns all buffers stored inside `fields`.
//!         unsafe {
//!             let fields = ManuallyDrop::take(&mut self.fields);
//!             fields.deallocate_in(&self.alloc);
//!         }
//!     }
//! }
//!
//! struct ManagedRecord<A: Allocator> {
//!     label: String<A>,
//!     values: Vec<u32, A>,
//! }
//!
//! // 7 words (1 `&Bump` + 2 * 3) vs 8 words (2 * 4).
//! // Each additional collection field saves another pointer.
//! assert!(size_of::<Record<&Bump>>() < size_of::<ManagedRecord<&Bump>>());
//!
//! let bump = Bump::new();
//! let mut record = Record::new_in(&bump);
//! // SAFETY: `record.alloc` owns `record.fields.label`.
//! unsafe { record.fields.label.with_alloc(record.alloc) }.push_str("item");
//! // SAFETY: `record.alloc` owns `record.fields.values`.
//! unsafe { record.fields.values.with_alloc(record.alloc) }.extend([1, 2, 3]);
//!
//! let other_bump = Bump::new();
//! let copy = record.clone_in(&other_bump);
//! assert_eq!(&*copy.fields.label, "item");
//! assert_eq!(&copy.fields.values[..], &[1, 2, 3]);
//! // Both `record` and `copy` release their fields via `Drop` using their own `alloc`.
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
    pub use ::allocator_api2::alloc::Allocator;
}

pub use crate::boxed::UnmanagedBox;
pub use crate::string::String;
pub use crate::string::UnmanagedString;
pub use crate::traits::{CloneIn, DeallocateIn, DefaultIn, ToOwnedIn};
pub use crate::vec::UnmanagedVec;

#[cfg(feature = "derive")]
pub use ::unmanaged_derive::{CloneIn, DeallocateIn, DefaultIn};
