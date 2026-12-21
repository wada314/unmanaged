//! Procedural derive macros for the `unmanaged` crate.
//!
//! Normally used through the `derive` feature of `unmanaged`:
//!
//! ```toml
//! [dependencies]
//! unmanaged = { version = "0.2", features = ["derive"] }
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
//!   for SemVer stability if fields are later added); they clone `alloc` per field and expect
//!   `alloc.clone()` to yield an equivalent allocator.
//! - `DeallocateIn` requires only `A: Allocator`, releases fields in declaration order, and
//!   triggers E0509 for `Drop` types that have at least one non-`Copy` field. `Drop` types with
//!   zero fields or only `Copy` fields (for example raw-pointer handles) still compile and run
//!   `Drop::drop` at the end of `deallocate_in`, so implement `DeallocateIn` manually for those.
//! - If a field panics mid-`clone_in`, mid-`default_in`, or mid-`deallocate_in` (for example on
//!   OOM), unwinding implicitly drops already-constructed or remaining unmanaged fields, which will
//!   double-panic and abort (matching `UnmanagedBox::default_in` and `UnmanagedVec::clone_in`).
//!
//! # Manual implementation
//!
//! Implement the traits manually for unsupported cases such as unions, multiple `Allocator` type
//! parameters, concrete allocators (for example `Global`), custom bounds (for example
//! `PhantomData<NonImpl>` or associated types), or a renamed `unmanaged` dependency.
//!
//! Standard non-`Copy` containers such as `Option<UnmanagedString<A>>` or tuples/arrays holding
//! unmanaged values do not implement `CloneIn`, `DefaultIn`, or `DeallocateIn` because of the
//! `Copy` blanket implementations; wrap them in a local derived enum/struct or implement the
//! traits manually.

mod expand;

use ::proc_macro::TokenStream;

/// Derives `unmanaged::CloneIn<A>` for a struct or enum by cloning each field in `alloc`.
///
/// The allocator type `A` is inferred from a unique `Allocator`-bounded type parameter (inline or
/// non-HRTB `where`-clause bound); if none is found, a fresh allocator type parameter is added to
/// the generated `impl`. Multiple `Allocator`-bounded parameters produce a compile error.
///
/// # Bounds
///
/// - Requires `A: Allocator + Clone` (including on 0- or 1-field types, for SemVer stability).
/// - Adds `T: CloneIn<A>` for every non-allocator type parameter `T`.
///
/// # Attributes and unsupported cases
///
/// Takes no helper attributes. Implement manually for unions, multiple `Allocator` parameters,
/// concrete allocators, custom bounds, `Drop`/unwinding customization, or a renamed `unmanaged`
/// dependency.
///
/// # Example
///
/// ```ignore
/// use core::alloc::Allocator;
/// use unmanaged::{CloneIn, UnmanagedString, UnmanagedVec};
///
/// #[derive(CloneIn)]
/// struct Record<T, A: Allocator> {
///     label: UnmanagedString<A>,
///     values: UnmanagedVec<T, A>,
/// }
/// ```
///
/// Generates an implementation equivalent to:
///
/// ```ignore
/// impl<T, A: Allocator> unmanaged::CloneIn<A> for Record<T, A>
/// where
///     A: Allocator + Clone,
///     T: unmanaged::CloneIn<A>,
/// {
///     #[inline]
///     fn clone_in(&self, alloc: A) -> Self {
///         Self {
///             label: unmanaged::CloneIn::clone_in(&self.label, alloc.clone()),
///             values: unmanaged::CloneIn::clone_in(&self.values, alloc),
///         }
///     }
/// }
/// ```
#[proc_macro_derive(CloneIn)]
pub fn derive_clone_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_clone_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}

/// Derives `unmanaged::DefaultIn<A>` for a struct or an enum with one `#[default]` variant.
///
/// The allocator type `A` is inferred from a unique `Allocator`-bounded type parameter (inline or
/// non-HRTB `where`-clause bound); if none is found, a fresh allocator type parameter is added to
/// the generated `impl`. Multiple `Allocator`-bounded parameters produce a compile error.
///
/// # Attributes
///
/// On enums, mark exactly one variant (unit, tuple, or struct) with `#[default]`. Structs and
/// fields must not carry `#[default]`.
///
/// # Bounds
///
/// - Requires `A: Allocator + Clone` (including on 0- or 1-field types, for SemVer stability).
/// - Adds `T: DefaultIn<A>` for every non-allocator type parameter `T`.
///
/// # Examples
///
/// ```ignore
/// use core::alloc::Allocator;
/// use unmanaged::{DefaultIn, UnmanagedString, UnmanagedVec};
///
/// #[derive(DefaultIn)]
/// struct Record<T, A: Allocator> {
///     label: UnmanagedString<A>,
///     values: UnmanagedVec<T, A>,
/// }
/// ```
///
/// Generates an implementation equivalent to:
///
/// ```ignore
/// impl<T, A: Allocator> unmanaged::DefaultIn<A> for Record<T, A>
/// where
///     A: Allocator + Clone,
///     T: unmanaged::DefaultIn<A>,
/// {
///     #[inline]
///     fn default_in(alloc: A) -> Self {
///         Self {
///             label: unmanaged::DefaultIn::default_in(alloc.clone()),
///             values: unmanaged::DefaultIn::default_in(alloc),
///         }
///     }
/// }
/// ```
///
/// For an enum with `#[default]`:
///
/// ```ignore
/// use core::alloc::Allocator;
/// use unmanaged::{DefaultIn, UnmanagedString};
///
/// #[derive(DefaultIn)]
/// enum Entry<A: Allocator> {
///     #[default]
///     Empty,
///     Named(UnmanagedString<A>),
/// }
/// ```
///
/// Generates an implementation equivalent to:
///
/// ```ignore
/// impl<A: Allocator> unmanaged::DefaultIn<A> for Entry<A>
/// where
///     A: Allocator + Clone,
/// {
///     #[inline]
///     fn default_in(alloc: A) -> Self {
///         let _ = alloc;
///         Self::Empty
///     }
/// }
/// ```
#[proc_macro_derive(DefaultIn, attributes(default))]
pub fn derive_default_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_default_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}

/// Derives `unmanaged::DeallocateIn<A>` for a struct or enum by releasing each field in
/// declaration order through `&alloc`.
///
/// The allocator type `A` is inferred from a unique `Allocator`-bounded type parameter (inline or
/// non-HRTB `where`-clause bound); if none is found, a fresh allocator type parameter is added to
/// the generated `impl`. Multiple `Allocator`-bounded parameters produce a compile error.
///
/// # Bounds and `Drop`
///
/// - Requires `A: Allocator` (does not require `Clone`).
/// - Adds `T: DeallocateIn<A>` for every non-allocator type parameter `T`.
/// - `Drop` types with at least one non-`Copy` field fail to compile with E0509. `Drop` types
///   with zero fields or only `Copy` fields still compile and run `Drop::drop` at the end of
///   `deallocate_in`, so implement `DeallocateIn` manually for those.
///
/// # Example
///
/// ```ignore
/// use core::alloc::Allocator;
/// use unmanaged::{DeallocateIn, UnmanagedString, UnmanagedVec};
///
/// #[derive(DeallocateIn)]
/// struct Record<T, A: Allocator> {
///     label: UnmanagedString<A>,
///     values: UnmanagedVec<T, A>,
/// }
/// ```
///
/// Generates an implementation equivalent to:
///
/// ```ignore
/// impl<T, A: Allocator> unmanaged::DeallocateIn<A> for Record<T, A>
/// where
///     A: Allocator,
///     T: unmanaged::DeallocateIn<A>,
/// {
///     #[inline]
///     unsafe fn deallocate_in(self, alloc: &A) {
///         let Self { label, values } = self;
///         unsafe { unmanaged::DeallocateIn::deallocate_in(label, alloc) };
///         unsafe { unmanaged::DeallocateIn::deallocate_in(values, alloc) };
///     }
/// }
/// ```
#[proc_macro_derive(DeallocateIn)]
pub fn derive_deallocate_in(input: TokenStream) -> TokenStream {
    let input = ::syn::parse_macro_input!(input as ::syn::DeriveInput);
    crate::expand::expand_deallocate_in(&input)
        .unwrap_or_else(::syn::Error::into_compile_error)
        .into()
}
