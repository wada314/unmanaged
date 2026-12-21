//! Procedural derive macros for the `unmanaged` crate.
//!
//! Normally used through the `derive` feature of `unmanaged`:
//!
//! ```toml
//! [dependencies]
//! unmanaged = { version = "0.1", features = ["derive"] }
//! ```
//!
//! # Provided derives
//!
//! - [`CloneIn`] — derives `unmanaged::CloneIn<A>` for structs and enums by cloning each field in
//!   `alloc`.
//! - [`DefaultIn`] — derives `unmanaged::DefaultIn<A>` for structs, and for enums with exactly one
//!   variant marked `#[default]` (unit, tuple, or struct variant).
//! - [`DeallocateIn`] — derives `unmanaged::DeallocateIn<A>` for structs and enums by releasing
//!   each field in declaration order through `&alloc`.
//!
//! `CloneIn` and `DeallocateIn` take no helper attributes. `DefaultIn` accepts only `#[default]`
//! on enum variants.
//!
//! `Copy` types already receive blanket implementations of `CloneIn` and `DeallocateIn` (and
//! `DefaultIn` when also `Default`), so they should not derive these traits.
//!
//! # Allocator inference
//!
//! The allocator type `A` is inferred by scanning inline type-parameter bounds and `where`-clause
//! bounds (without higher-ranked `for<'a>` binders) for a trait whose last path segment is
//! `Allocator` with no generic arguments:
//!
//! 1. **1 match** — uses that type parameter.
//! 2. **0 matches** — adds a fresh allocator type parameter to the generated `impl`.
//! 3. **2 or more matches** — emits a compile error; implement the trait manually.
//!
//! # Bounds, `Drop`, and unwinding
//!
//! - Every non-allocator type parameter `T` receives `T: CloneIn<A>`, `T: DefaultIn<A>`, or
//!   `T: DeallocateIn<A>`.
//! - `CloneIn` and `DefaultIn` require `A: Allocator + Clone` (including on 0- or 1-field types,
//!   for SemVer stability if fields are later added).
//! - `DeallocateIn` requires only `A: Allocator`, releases fields in declaration order, and
//!   rejects types implementing `Drop` (E0509).
//! - If a field panics mid-`clone_in`, mid-`default_in`, or mid-`deallocate_in` (for example on
//!   OOM), unwinding implicitly drops already-constructed or remaining unmanaged fields, which will
//!   double-panic and abort (matching `UnmanagedBox::default_in` and `UnmanagedVec::clone_in`).
//!
//! # Manual implementation
//!
//! Implement the traits manually for unsupported cases such as unions, multiple `Allocator` type
//! parameters, concrete allocators (for example `Global`), custom bounds (for example
//! `PhantomData<NonImpl>` or associated types), or a renamed `unmanaged` dependency.

mod expand;

use ::proc_macro::TokenStream;

/// Derives `unmanaged::CloneIn` for a struct or enum.
#[proc_macro_derive(CloneIn)]
pub fn derive_clone_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_clone_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}

/// Derives `unmanaged::DefaultIn` for a struct or enum.
#[proc_macro_derive(DefaultIn, attributes(default))]
pub fn derive_default_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_default_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}

/// Derives `unmanaged::DeallocateIn` for a struct or enum.
#[proc_macro_derive(DeallocateIn)]
pub fn derive_deallocate_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_deallocate_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}
