//! Code generation for `CloneIn`, `DefaultIn`, and `DeallocateIn`.

use ::std::collections::BTreeSet;

use ::proc_macro2::{Span, TokenStream};
use ::quote::{format_ident, quote};
use ::syn::punctuated::Punctuated;
use ::syn::{
    Data, DeriveInput, Error, Fields, GenericArgument, GenericParam, Generics, Ident, Index, Path,
    PathArguments, Result, Token, TraitBoundModifier, Type, TypeParam, TypeParamBound,
    WherePredicate,
};

use crate::attr::{parse_variant_default, reject_field_attrs, ContainerAttrs};

#[derive(Clone, Copy)]
enum TraitKind {
    Clone,
    Default,
    Deallocate,
}

impl TraitKind {
    fn trait_ident(self) -> Ident {
        match self {
            Self::Clone => format_ident!("CloneIn"),
            Self::Default => format_ident!("DefaultIn"),
            Self::Deallocate => format_ident!("DeallocateIn"),
        }
    }

    fn requires_alloc_clone(self) -> bool {
        matches!(self, Self::Clone | Self::Default)
    }

    fn bound_override(
        self,
        attrs: &ContainerAttrs,
    ) -> Option<&Punctuated<WherePredicate, Token![,]>> {
        let per_trait = match self {
            Self::Clone => attrs.clone_in_bound.as_ref(),
            Self::Default => attrs.default_in_bound.as_ref(),
            Self::Deallocate => attrs.deallocate_in_bound.as_ref(),
        };
        per_trait.or(attrs.bound.as_ref())
    }
}

struct AllocSpec {
    ty: Type,
    /// `true` when a fresh allocator type parameter must be appended to `impl<...>`.
    is_fresh: bool,
    /// Bare type parameter ident if the allocator is one of the item's type parameters.
    alloc_param_ident: Option<Ident>,
    /// Whether `#ty: Allocator` (and `: Clone` for `CloneIn`/`DefaultIn`) should be emitted.
    needs_alloc_bound: bool,
}

pub(crate) fn expand_clone_in(input: &DeriveInput) -> Result<TokenStream> {
    expand(input, TraitKind::Clone)
}

pub(crate) fn expand_default_in(input: &DeriveInput) -> Result<TokenStream> {
    expand(input, TraitKind::Default)
}

pub(crate) fn expand_deallocate_in(input: &DeriveInput) -> Result<TokenStream> {
    expand(input, TraitKind::Deallocate)
}

fn expand(input: &DeriveInput, kind: TraitKind) -> Result<TokenStream> {
    let attrs = ContainerAttrs::parse(&input.attrs)?;
    validate_item_attrs(input)?;

    let alloc = resolve_alloc(&input.generics, &attrs, input.ident.span())?;
    let crate_path = &attrs.crate_path;
    let trait_ident = kind.trait_ident();
    let item_ident = &input.ident;
    let alloc_ty = &alloc.ty;

    let (_, ty_generics, _) = input.generics.split_for_impl();
    let mut impl_generics_src = input.generics.clone();
    if alloc.is_fresh {
        let ident = bare_type_param_ident(alloc_ty)
            .expect("fresh allocator type is always a bare identifier");
        impl_generics_src
            .params
            .push(GenericParam::Type(TypeParam::from(ident.clone())));
    }

    let predicates = &mut impl_generics_src.make_where_clause().predicates;
    if alloc.needs_alloc_bound {
        predicates.push(::syn::parse_quote!(#alloc_ty: #crate_path::__private::Allocator));
        if kind.requires_alloc_clone() {
            predicates.push(::syn::parse_quote!(#alloc_ty: ::core::clone::Clone));
        }
    }

    if let Some(bound_override) = kind.bound_override(&attrs) {
        for pred in bound_override {
            predicates.push(pred.clone());
        }
    } else {
        for param in &input.generics.params {
            if let GenericParam::Type(ty_param) = param {
                if alloc.alloc_param_ident.as_ref() != Some(&ty_param.ident) {
                    let ident = &ty_param.ident;
                    predicates.push(::syn::parse_quote!(
                        #ident: #crate_path::#trait_ident<#alloc_ty>
                    ));
                }
            }
        }
    }

    let (impl_generics, _, where_clause) = impl_generics_src.split_for_impl();

    let method = match kind {
        TraitKind::Clone => {
            let body = build_clone_in_body(input, crate_path)?;
            quote! {
                #[inline]
                fn clone_in(&self, __unmanaged_alloc: #alloc_ty) -> Self {
                    #body
                }
            }
        }
        TraitKind::Default => {
            let body = build_default_in_body(input, crate_path)?;
            quote! {
                #[inline]
                fn default_in(__unmanaged_alloc: #alloc_ty) -> Self {
                    #body
                }
            }
        }
        TraitKind::Deallocate => {
            let body = build_deallocate_in_body(input, crate_path)?;
            quote! {
                #[inline]
                unsafe fn deallocate_in(self, __unmanaged_alloc: &#alloc_ty) {
                    #body
                }
            }
        }
    };

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics #crate_path::#trait_ident<#alloc_ty> for #item_ident #ty_generics #where_clause {
            #method
        }
    })
}

/// Validates variant and field attributes across all derives so combining
/// `#[derive(CloneIn, DefaultIn, DeallocateIn)]` behaves consistently.
fn validate_item_attrs(input: &DeriveInput) -> Result<()> {
    match &input.data {
        Data::Struct(data) => reject_field_attrs(&data.fields),
        Data::Enum(data) => {
            for variant in &data.variants {
                let _ = parse_variant_default(variant)?;
                reject_field_attrs(&variant.fields)?;
            }
            Ok(())
        }
        Data::Union(data) => Err(Error::new_spanned(
            data.union_token,
            "unmanaged derive macros do not support unions",
        )),
    }
}

fn resolve_alloc(generics: &Generics, attrs: &ContainerAttrs, span: Span) -> Result<AllocSpec> {
    let type_params: BTreeSet<String> = generics
        .params
        .iter()
        .filter_map(|p| match p {
            GenericParam::Type(tp) => Some(tp.ident.to_string()),
            _ => None,
        })
        .collect();

    if let Some(ty) = &attrs.alloc {
        let alloc_param_ident = bare_type_param_ident(ty)
            .filter(|ident| type_params.contains(&ident.to_string()))
            .cloned();
        let needs_alloc_bound = type_mentions_any_type_param(ty, &type_params);
        return Ok(AllocSpec {
            ty: ty.clone(),
            is_fresh: false,
            alloc_param_ident,
            needs_alloc_bound,
        });
    }

    let mut matches: Vec<Ident> = Vec::new();
    for param in &generics.params {
        if let GenericParam::Type(tp) = param {
            if bounds_include_allocator(&tp.bounds) {
                matches.push(tp.ident.clone());
            }
        }
    }

    if let Some(where_clause) = &generics.where_clause {
        for pred in &where_clause.predicates {
            if let WherePredicate::Type(pred_ty) = pred {
                if let Some(ident) = bare_type_param_ident(&pred_ty.bounded_ty) {
                    if type_params.contains(&ident.to_string())
                        && bounds_include_allocator(&pred_ty.bounds)
                        && !matches.iter().any(|existing| existing == ident)
                    {
                        matches.push(ident.clone());
                    }
                }
            }
        }
    }

    match matches.len() {
        1 => {
            let ident = matches.pop().expect("len checked to be 1");
            Ok(AllocSpec {
                ty: ::syn::parse_quote!(#ident),
                is_fresh: false,
                alloc_param_ident: Some(ident),
                needs_alloc_bound: true,
            })
        }
        0 => {
            let fresh = pick_fresh_ident(&type_params, span);
            Ok(AllocSpec {
                ty: ::syn::parse_quote!(#fresh),
                is_fresh: true,
                alloc_param_ident: None,
                needs_alloc_bound: true,
            })
        }
        _ => {
            let names = matches
                .iter()
                .map(Ident::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            Err(Error::new(
                span,
                format!(
                    "multiple `Allocator`-bounded type parameters found ({names}); \
                     disambiguate with `#[unmanaged(alloc = ...)]`"
                ),
            ))
        }
    }
}

fn pick_fresh_ident(existing: &BTreeSet<String>, span: Span) -> Ident {
    let base = "__UnmanagedAlloc";
    if !existing.contains(base) {
        return Ident::new(base, span);
    }
    for n in 0usize.. {
        let candidate = format!("{base}{n}");
        if !existing.contains(&candidate) {
            return Ident::new(&candidate, span);
        }
    }
    unreachable!("usize space exhausted while picking fresh type parameter")
}

fn bare_type_param_ident(ty: &Type) -> Option<&Ident> {
    let Type::Path(type_path) = ty else {
        return None;
    };
    if type_path.qself.is_some() || type_path.path.leading_colon.is_some() {
        return None;
    }
    if type_path.path.segments.len() != 1 {
        return None;
    }
    let seg = &type_path.path.segments[0];
    if seg.arguments.is_empty() {
        Some(&seg.ident)
    } else {
        None
    }
}

fn bounds_include_allocator(bounds: &Punctuated<TypeParamBound, Token![+]>) -> bool {
    bounds.iter().any(|bound| {
        let TypeParamBound::Trait(trait_bound) = bound else {
            return false;
        };
        if !matches!(trait_bound.modifier, TraitBoundModifier::None) {
            return false;
        }
        trait_bound
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "Allocator" && seg.arguments.is_empty())
    })
}

fn type_mentions_any_type_param(ty: &Type, type_params: &BTreeSet<String>) -> bool {
    match ty {
        Type::Array(arr) => type_mentions_any_type_param(&arr.elem, type_params),
        Type::BareFn(bare_fn) => {
            bare_fn
                .inputs
                .iter()
                .any(|arg| type_mentions_any_type_param(&arg.ty, type_params))
                || match &bare_fn.output {
                    ::syn::ReturnType::Default => false,
                    ::syn::ReturnType::Type(_, out) => {
                        type_mentions_any_type_param(out, type_params)
                    }
                }
        }
        Type::Group(group) => type_mentions_any_type_param(&group.elem, type_params),
        Type::ImplTrait(impl_trait) => {
            bounds_mention_any_type_param(&impl_trait.bounds, type_params)
        }
        Type::Paren(paren) => type_mentions_any_type_param(&paren.elem, type_params),
        Type::Path(type_path) => {
            if let Some(qself) = &type_path.qself {
                if type_mentions_any_type_param(&qself.ty, type_params) {
                    return true;
                }
            } else if type_path.path.leading_colon.is_none() {
                if let Some(first) = type_path.path.segments.first() {
                    if type_params.contains(&first.ident.to_string()) {
                        return true;
                    }
                }
            }
            type_path
                .path
                .segments
                .iter()
                .any(|seg| match &seg.arguments {
                    PathArguments::None => false,
                    PathArguments::AngleBracketed(args) => args.args.iter().any(|arg| match arg {
                        GenericArgument::Type(t) => type_mentions_any_type_param(t, type_params),
                        GenericArgument::AssocType(assoc) => {
                            type_mentions_any_type_param(&assoc.ty, type_params)
                        }
                        GenericArgument::Constraint(constraint) => {
                            bounds_mention_any_type_param(&constraint.bounds, type_params)
                        }
                        _ => false,
                    }),
                    PathArguments::Parenthesized(args) => {
                        args.inputs
                            .iter()
                            .any(|t| type_mentions_any_type_param(t, type_params))
                            || match &args.output {
                                ::syn::ReturnType::Default => false,
                                ::syn::ReturnType::Type(_, out) => {
                                    type_mentions_any_type_param(out, type_params)
                                }
                            }
                    }
                })
        }
        Type::Ptr(ptr) => type_mentions_any_type_param(&ptr.elem, type_params),
        Type::Reference(reference) => type_mentions_any_type_param(&reference.elem, type_params),
        Type::Slice(slice) => type_mentions_any_type_param(&slice.elem, type_params),
        Type::TraitObject(trait_obj) => {
            bounds_mention_any_type_param(&trait_obj.bounds, type_params)
        }
        Type::Tuple(tuple) => tuple
            .elems
            .iter()
            .any(|elem| type_mentions_any_type_param(elem, type_params)),
        _ => false,
    }
}

fn bounds_mention_any_type_param(
    bounds: &Punctuated<TypeParamBound, Token![+]>,
    type_params: &BTreeSet<String>,
) -> bool {
    bounds.iter().any(|bound| {
        let TypeParamBound::Trait(trait_bound) = bound else {
            return false;
        };
        trait_bound
            .path
            .segments
            .iter()
            .any(|seg| match &seg.arguments {
                PathArguments::None => false,
                PathArguments::AngleBracketed(args) => args.args.iter().any(|arg| match arg {
                    GenericArgument::Type(t) => type_mentions_any_type_param(t, type_params),
                    GenericArgument::AssocType(assoc) => {
                        type_mentions_any_type_param(&assoc.ty, type_params)
                    }
                    GenericArgument::Constraint(constraint) => {
                        bounds_mention_any_type_param(&constraint.bounds, type_params)
                    }
                    _ => false,
                }),
                PathArguments::Parenthesized(args) => {
                    args.inputs
                        .iter()
                        .any(|t| type_mentions_any_type_param(t, type_params))
                        || match &args.output {
                            ::syn::ReturnType::Default => false,
                            ::syn::ReturnType::Type(_, out) => {
                                type_mentions_any_type_param(out, type_params)
                            }
                        }
                }
            })
    })
}

fn alloc_arg(index: usize, total: usize) -> TokenStream {
    if index + 1 < total {
        quote!(::core::clone::Clone::clone(&__unmanaged_alloc))
    } else {
        quote!(__unmanaged_alloc)
    }
}

fn build_clone_in_body(input: &DeriveInput, crate_path: &Path) -> Result<TokenStream> {
    match &input.data {
        Data::Struct(data) => Ok(clone_in_struct(&data.fields, crate_path)),
        Data::Enum(data) => {
            if data.variants.is_empty() {
                return Ok(quote! {
                    let _ = __unmanaged_alloc;
                    match *self {}
                });
            }
            let any_fields = data.variants.iter().any(|v| !v.fields.is_empty());
            let mut arms = Vec::with_capacity(data.variants.len());
            for variant in &data.variants {
                let vident = &variant.ident;
                let total = variant.fields.len();
                match &variant.fields {
                    Fields::Unit => arms.push(quote!(Self::#vident => Self::#vident)),
                    Fields::Unnamed(fields) => {
                        let bindings: Vec<Ident> = (0..fields.unnamed.len())
                            .map(|i| format_ident!("__unmanaged_field_{i}"))
                            .collect();
                        let exprs: Vec<TokenStream> = bindings
                            .iter()
                            .enumerate()
                            .map(|(i, b)| {
                                let alloc = alloc_arg(i, total);
                                quote!(#crate_path::CloneIn::clone_in(#b, #alloc))
                            })
                            .collect();
                        arms.push(quote!(
                            Self::#vident(#(#bindings),*) => Self::#vident(#(#exprs),*)
                        ));
                    }
                    Fields::Named(fields) => {
                        let mut pats = Vec::with_capacity(total);
                        let mut inits = Vec::with_capacity(total);
                        for (i, field) in fields.named.iter().enumerate() {
                            let fname = field.ident.as_ref().expect("named field has ident");
                            let binding = format_ident!("__unmanaged_field_{i}");
                            let alloc = alloc_arg(i, total);
                            pats.push(quote!(#fname: #binding));
                            inits.push(
                                quote!(#fname: #crate_path::CloneIn::clone_in(#binding, #alloc)),
                            );
                        }
                        arms.push(quote!(
                            Self::#vident { #(#pats),* } => Self::#vident { #(#inits),* }
                        ));
                    }
                }
            }
            let unused = if any_fields {
                quote!()
            } else {
                quote!(let _ = __unmanaged_alloc;)
            };
            Ok(quote! {
                #unused
                match self {
                    #(#arms,)*
                }
            })
        }
        Data::Union(data) => Err(Error::new_spanned(
            data.union_token,
            "unmanaged derive macros do not support unions",
        )),
    }
}

fn clone_in_struct(fields: &Fields, crate_path: &Path) -> TokenStream {
    let total = fields.len();
    match fields {
        Fields::Unit => quote! {
            let _ = __unmanaged_alloc;
            Self
        },
        Fields::Unnamed(fields) => {
            if fields.unnamed.is_empty() {
                return quote! {
                    let _ = __unmanaged_alloc;
                    Self()
                };
            }
            let exprs: Vec<TokenStream> = (0..total)
                .map(|i| {
                    let idx = Index::from(i);
                    let alloc = alloc_arg(i, total);
                    quote!(#crate_path::CloneIn::clone_in(&self.#idx, #alloc))
                })
                .collect();
            quote!(Self(#(#exprs),*))
        }
        Fields::Named(fields) => {
            if fields.named.is_empty() {
                return quote! {
                    let _ = __unmanaged_alloc;
                    Self {}
                };
            }
            let inits: Vec<TokenStream> = fields
                .named
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    let fname = field.ident.as_ref().expect("named field has ident");
                    let alloc = alloc_arg(i, total);
                    quote!(#fname: #crate_path::CloneIn::clone_in(&self.#fname, #alloc))
                })
                .collect();
            quote!(Self { #(#inits),* })
        }
    }
}

fn build_default_in_body(input: &DeriveInput, crate_path: &Path) -> Result<TokenStream> {
    match &input.data {
        Data::Struct(data) => Ok(default_in_fields(quote!(Self), &data.fields, crate_path)),
        Data::Enum(data) => {
            let mut default_variant = None;
            for variant in &data.variants {
                if let Some(span) = parse_variant_default(variant)? {
                    if default_variant.is_some() {
                        return Err(Error::new(
                            span,
                            "multiple variants marked with `#[unmanaged(default)]`",
                        ));
                    }
                    default_variant = Some(variant);
                }
            }
            let Some(variant) = default_variant else {
                return Err(Error::new_spanned(
                    &input.ident,
                    "`#[derive(DefaultIn)]` on an enum requires one variant marked with `#[unmanaged(default)]`",
                ));
            };
            let vident = &variant.ident;
            Ok(default_in_fields(
                quote!(Self::#vident),
                &variant.fields,
                crate_path,
            ))
        }
        Data::Union(data) => Err(Error::new_spanned(
            data.union_token,
            "unmanaged derive macros do not support unions",
        )),
    }
}

fn default_in_fields(ctor: TokenStream, fields: &Fields, crate_path: &Path) -> TokenStream {
    let total = fields.len();
    match fields {
        Fields::Unit => quote! {
            let _ = __unmanaged_alloc;
            #ctor
        },
        Fields::Unnamed(fields) => {
            if fields.unnamed.is_empty() {
                return quote! {
                    let _ = __unmanaged_alloc;
                    #ctor()
                };
            }
            let exprs: Vec<TokenStream> = (0..total)
                .map(|i| {
                    let alloc = alloc_arg(i, total);
                    quote!(#crate_path::DefaultIn::default_in(#alloc))
                })
                .collect();
            quote!(#ctor(#(#exprs),*))
        }
        Fields::Named(fields) => {
            if fields.named.is_empty() {
                return quote! {
                    let _ = __unmanaged_alloc;
                    #ctor {}
                };
            }
            let inits: Vec<TokenStream> = fields
                .named
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    let fname = field.ident.as_ref().expect("named field has ident");
                    let alloc = alloc_arg(i, total);
                    quote!(#fname: #crate_path::DefaultIn::default_in(#alloc))
                })
                .collect();
            quote!(#ctor { #(#inits),* })
        }
    }
}

fn build_deallocate_in_body(input: &DeriveInput, crate_path: &Path) -> Result<TokenStream> {
    match &input.data {
        Data::Struct(data) => Ok(deallocate_in_struct(&data.fields, crate_path)),
        Data::Enum(data) => {
            if data.variants.is_empty() {
                return Ok(quote! {
                    let _ = __unmanaged_alloc;
                    match self {}
                });
            }
            let any_fields = data.variants.iter().any(|v| !v.fields.is_empty());
            let mut arms = Vec::with_capacity(data.variants.len());
            for variant in &data.variants {
                let vident = &variant.ident;
                match &variant.fields {
                    Fields::Unit => arms.push(quote!(Self::#vident => {})),
                    Fields::Unnamed(fields) => {
                        let bindings: Vec<Ident> = (0..fields.unnamed.len())
                            .map(|i| format_ident!("__unmanaged_field_{i}"))
                            .collect();
                        let calls = deallocate_calls(&bindings, crate_path);
                        arms.push(quote!(
                            Self::#vident(#(#bindings),*) => {
                                #(#calls)*
                            }
                        ));
                    }
                    Fields::Named(fields) => {
                        let mut pats = Vec::with_capacity(fields.named.len());
                        let mut bindings = Vec::with_capacity(fields.named.len());
                        for (i, field) in fields.named.iter().enumerate() {
                            let fname = field.ident.as_ref().expect("named field has ident");
                            let binding = format_ident!("__unmanaged_field_{i}");
                            pats.push(quote!(#fname: #binding));
                            bindings.push(binding);
                        }
                        let calls = deallocate_calls(&bindings, crate_path);
                        arms.push(quote!(
                            Self::#vident { #(#pats),* } => {
                                #(#calls)*
                            }
                        ));
                    }
                }
            }
            let unused = if any_fields {
                quote!()
            } else {
                quote!(let _ = __unmanaged_alloc;)
            };
            Ok(quote! {
                #unused
                match self {
                    #(#arms,)*
                }
            })
        }
        Data::Union(data) => Err(Error::new_spanned(
            data.union_token,
            "unmanaged derive macros do not support unions",
        )),
    }
}

fn deallocate_in_struct(fields: &Fields, crate_path: &Path) -> TokenStream {
    match fields {
        Fields::Unit => quote! {
            let Self = self;
            let _ = __unmanaged_alloc;
        },
        Fields::Unnamed(fields) => {
            if fields.unnamed.is_empty() {
                return quote! {
                    let Self() = self;
                    let _ = __unmanaged_alloc;
                };
            }
            let bindings: Vec<Ident> = (0..fields.unnamed.len())
                .map(|i| format_ident!("__unmanaged_field_{i}"))
                .collect();
            let calls = deallocate_calls(&bindings, crate_path);
            quote! {
                let Self(#(#bindings),*) = self;
                #(#calls)*
            }
        }
        Fields::Named(fields) => {
            if fields.named.is_empty() {
                return quote! {
                    let Self {} = self;
                    let _ = __unmanaged_alloc;
                };
            }
            let mut pats = Vec::with_capacity(fields.named.len());
            let mut bindings = Vec::with_capacity(fields.named.len());
            for (i, field) in fields.named.iter().enumerate() {
                let fname = field.ident.as_ref().expect("named field has ident");
                let binding = format_ident!("__unmanaged_field_{i}");
                pats.push(quote!(#fname: #binding));
                bindings.push(binding);
            }
            let calls = deallocate_calls(&bindings, crate_path);
            quote! {
                let Self { #(#pats),* } = self;
                #(#calls)*
            }
        }
    }
}

fn deallocate_calls(bindings: &[Ident], crate_path: &Path) -> Vec<TokenStream> {
    bindings
        .iter()
        .map(|binding| {
            quote! {
                // SAFETY: forwarded to the caller's obligation on `__unmanaged_alloc`.
                unsafe {
                    #crate_path::DeallocateIn::deallocate_in(#binding, __unmanaged_alloc)
                };
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ::syn::DeriveInput;

    use crate::expand::{expand_clone_in, expand_deallocate_in, expand_default_in};

    fn parse(src: &str) -> DeriveInput {
        ::syn::parse_str(src).expect("valid Rust syntax")
    }

    fn assert_err_contains(err: ::syn::Error, needle: &str) {
        let msg = err.to_string();
        assert!(
            msg.contains(needle),
            "expected error containing {needle:?}, got {msg:?}"
        );
    }

    #[test]
    fn rejects_unions_for_all_derives() {
        let input = parse("union U { a: u32, b: f32 }");
        assert_err_contains(expand_clone_in(&input).unwrap_err(), "unions");
        assert_err_contains(expand_default_in(&input).unwrap_err(), "unions");
        assert_err_contains(expand_deallocate_in(&input).unwrap_err(), "unions");
    }

    #[test]
    fn default_in_enum_requires_single_default_variant() {
        let none = parse("enum E { A, B }");
        assert_err_contains(
            expand_default_in(&none).unwrap_err(),
            "#[unmanaged(default)]",
        );

        let multiple = parse("enum E { #[unmanaged(default)] A, #[unmanaged(default)] B }");
        assert_err_contains(
            expand_default_in(&multiple).unwrap_err(),
            "multiple variants",
        );
    }

    #[test]
    fn rejects_ambiguous_allocator_params() {
        let input = parse("struct S<A1: Allocator, A2: Allocator> { a: A1, b: A2 }");
        assert_err_contains(
            expand_clone_in(&input).unwrap_err(),
            "multiple `Allocator`-bounded type parameters",
        );
    }

    #[test]
    fn rejects_duplicate_and_unknown_container_attrs() {
        let dup_alloc = parse("#[unmanaged(alloc = A, alloc = B)] struct S<A, B>(A, B);");
        assert_err_contains(
            expand_clone_in(&dup_alloc).unwrap_err(),
            "duplicate `alloc`",
        );

        let dup_crate = parse("#[unmanaged(crate = foo, crate = bar)] struct S;");
        assert_err_contains(
            expand_clone_in(&dup_crate).unwrap_err(),
            "duplicate `crate`",
        );

        let dup_bound = parse("#[unmanaged(bound = \"\", bound = \"\")] struct S;");
        assert_err_contains(
            expand_clone_in(&dup_bound).unwrap_err(),
            "duplicate `bound`",
        );

        let dup_trait_bound =
            parse("#[unmanaged(clone_in(bound = \"\"), clone_in(bound = \"\"))] struct S;");
        assert_err_contains(
            expand_clone_in(&dup_trait_bound).unwrap_err(),
            "duplicate `clone_in(bound = ...)`",
        );

        let unknown = parse("#[unmanaged(bogus)] struct S;");
        assert_err_contains(expand_clone_in(&unknown).unwrap_err(), "unknown");

        let unknown_nested = parse("#[unmanaged(default_in(foo = \"bar\"))] struct S;");
        assert_err_contains(
            expand_default_in(&unknown_nested).unwrap_err(),
            "unknown `default_in` attribute key",
        );
    }

    #[test]
    fn rejects_misplaced_default_and_field_attrs() {
        let on_struct = parse("#[unmanaged(default)] struct S;");
        assert_err_contains(
            expand_default_in(&on_struct).unwrap_err(),
            "only valid on enum variants",
        );

        let on_struct_field = parse("struct S { #[unmanaged(default)] x: u32 }");
        assert_err_contains(
            expand_default_in(&on_struct_field).unwrap_err(),
            "not supported on fields",
        );

        let on_variant_field = parse("enum E { A(#[unmanaged(default)] u32) }");
        assert_err_contains(
            expand_clone_in(&on_variant_field).unwrap_err(),
            "not supported on fields",
        );

        let dup_variant_default = parse("enum E { #[unmanaged(default, default)] A }");
        assert_err_contains(
            expand_default_in(&dup_variant_default).unwrap_err(),
            "duplicate `default`",
        );

        let unknown_variant = parse("enum E { #[unmanaged(alloc = u32)] A }");
        assert_err_contains(
            expand_clone_in(&unknown_variant).unwrap_err(),
            "unknown `unmanaged` variant attribute",
        );
    }
}
