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
//! - [`CloneIn`] — derives `unmanaged::CloneIn<A>` by cloning each field in `alloc`.
//! - [`DefaultIn`] — derives `unmanaged::DefaultIn<A>` by constructing each field in `alloc`.
//! - [`DeallocateIn`] — derives `unmanaged::DeallocateIn<A>` by releasing each field in
//!   declaration order through `&alloc`.
//!
//! `Copy` types already receive blanket implementations of `CloneIn` and `DeallocateIn` (and
//! `DefaultIn` when also `Default`), so they should not derive these traits.
//!
//! # Allocator inference
//!
//! The allocator type `A` is resolved in order:
//!
//! 1. An explicit `#[unmanaged(alloc = Type)]` container attribute.
//! 2. A unique type parameter bounded by `Allocator` (either inline or in the `where` clause).
//! 3. Otherwise, a fresh type parameter added only to the generated `impl`.
//!
//! # Attributes
//!
//! On structs and enums:
//!
//! - `#[unmanaged(alloc = Type)]` — override the allocator type.
//! - `#[unmanaged(crate = path)]` or `#[unmanaged(crate = "path")]` — override the path to the
//!   `unmanaged` crate (defaults to `::unmanaged`).
//! - `#[unmanaged(bound = "T: Trait, ...")]` — replace the inferred trait bounds on non-allocator
//!   type parameters for all derived traits on this item.
//! - `#[unmanaged(clone_in(bound = "..."))]` — override bounds for `CloneIn` only.
//! - `#[unmanaged(default_in(bound = "..."))]` — override bounds for `DefaultIn` only.
//! - `#[unmanaged(deallocate_in(bound = "..."))]` — override bounds for `DeallocateIn` only.
//!
//! On enum variants:
//!
//! - `#[unmanaged(default)]` — mark the variant constructed by `#[derive(DefaultIn)]`. Exactly
//!   one variant must carry this attribute when deriving `DefaultIn` on an enum.
//!
//! Attributes on struct or variant fields are not supported.

mod attr;
mod expand;

use ::proc_macro::TokenStream;

/// Derives `unmanaged::CloneIn` for a struct or enum.
#[proc_macro_derive(CloneIn, attributes(unmanaged))]
pub fn derive_clone_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_clone_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}

/// Derives `unmanaged::DefaultIn` for a struct or enum.
#[proc_macro_derive(DefaultIn, attributes(unmanaged))]
pub fn derive_default_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_default_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}

/// Derives `unmanaged::DeallocateIn` for a struct or enum.
#[proc_macro_derive(DeallocateIn, attributes(unmanaged))]
pub fn derive_deallocate_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_deallocate_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}
