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
//! Enable the optional `derive` Cargo feature to re-export
//! `#[derive(CloneIn, DefaultIn, DeallocateIn)]` from `unmanaged-derive` for
//! [`trait@CloneIn`], [`trait@DefaultIn`], and [`trait@DeallocateIn`]:
//!
//! ```
//! # #[cfg(feature = "derive")]
//! # fn main() {
//! use allocator_api2::alloc::{Allocator, Global};
//! use unmanaged::{CloneIn, DeallocateIn, DefaultIn, UnmanagedString, UnmanagedVec};
//!
//! #[derive(CloneIn, DefaultIn, DeallocateIn)]
//! struct Record<A: Allocator> {
//!     label: UnmanagedString<A>,
//!     values: UnmanagedVec<u32, A>,
//! }
//!
//! let mut record = Record::<Global>::default_in(Global);
//! // SAFETY: `Global` owns `record.label`.
//! unsafe { record.label.with_alloc(Global) }.push_str("item");
//! // SAFETY: `Global` owns `record.values`.
//! unsafe { record.values.with_alloc(Global) }.extend([1, 2, 3]);
//!
//! let copy = record.clone_in(Global);
//! assert_eq!(&*copy.label, "item");
//! assert_eq!(&copy.values[..], &[1, 2, 3]);
//!
//! // SAFETY: `Global` owns both records and their nested buffers.
//! unsafe {
//!     record.deallocate_in(&Global);
//!     copy.deallocate_in(&Global);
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
    pub use ::allocator_api2::alloc::Allocator;
}

pub use crate::boxed::UnmanagedBox;
pub use crate::string::String;
pub use crate::string::UnmanagedString;
pub use crate::traits::{CloneIn, DeallocateIn, DefaultIn, ToOwnedIn};
pub use crate::vec::UnmanagedVec;

#[cfg(feature = "derive")]
pub use ::unmanaged_derive::{CloneIn, DeallocateIn, DefaultIn};
