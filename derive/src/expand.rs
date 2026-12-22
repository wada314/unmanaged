//! Code generation for `CloneIn`, `DefaultIn`, and `DeallocateIn`.

use ::std::collections::BTreeSet;

use ::proc_macro2::{Span, TokenStream};
use ::quote::{format_ident, quote};
use ::syn::punctuated::Punctuated;
use ::syn::{
    Attribute, Data, DeriveInput, Error, Fields, GenericParam, Generics, Ident, Index, LitStr,
    Meta, Path, Result, Token, TraitBoundModifier, Type, TypeParam, TypeParamBound, WherePredicate,
};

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
}

struct AllocSpec {
    ty: Type,
    /// `true` when a fresh allocator type parameter must be inserted into `impl<...>`.
    is_fresh: bool,
    /// Bare type parameter ident if the allocator is one of the item's type parameters.
    alloc_param_ident: Option<Ident>,
    /// `true` when an existing allocator type parameter already carries a `Clone` bound.
    has_clone_bound: bool,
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
    if let Data::Union(data) = &input.data {
        return Err(Error::new_spanned(
            data.union_token,
            "unmanaged derive macros do not support unions",
        ));
    }

    reject_nested_unmanaged_attrs(input)?;
    let crate_path = match parse_unmanaged_crate_path(&input.attrs)? {
        Some(path) => quote!(#path),
        None => quote!(::unmanaged),
    };
    let alloc_ident = Ident::new("__unmanaged_alloc", Span::mixed_site());

    let body = match kind {
        TraitKind::Clone => build_clone_in_body(input, &crate_path, &alloc_ident)?,
        TraitKind::Default => build_default_in_body(input, &crate_path, &alloc_ident)?,
        TraitKind::Deallocate => build_deallocate_in_body(input, &crate_path, &alloc_ident)?,
    };

    let alloc = resolve_alloc(&input.generics, input.ident.span())?;
    let trait_ident = kind.trait_ident();
    let item_ident = &input.ident;
    let alloc_ty = &alloc.ty;

    let (_, ty_generics, _) = input.generics.split_for_impl();
    let mut impl_generics_src = input.generics.clone();
    if alloc.is_fresh {
        let ident = bare_type_param_ident(alloc_ty)
            .expect("fresh allocator type is always a bare identifier");
        // Insert after lifetimes so the generated parameter order stays valid
        // across Rust versions.
        let insert_idx = impl_generics_src
            .params
            .iter()
            .position(|p| !matches!(p, GenericParam::Lifetime(_)))
            .unwrap_or(impl_generics_src.params.len());
        impl_generics_src.params.insert(
            insert_idx,
            GenericParam::Type(TypeParam::from(ident.clone())),
        );
    }

    let mut extra_predicates: Vec<WherePredicate> = Vec::new();
    let needs_clone = kind.requires_alloc_clone() && !alloc.has_clone_bound;
    match (alloc.is_fresh, needs_clone) {
        (true, true) => extra_predicates.push(::syn::parse_quote!(
            #alloc_ty: #crate_path::__private::Allocator + ::core::clone::Clone
        )),
        (true, false) => extra_predicates.push(::syn::parse_quote!(
            #alloc_ty: #crate_path::__private::Allocator
        )),
        (false, true) => extra_predicates.push(::syn::parse_quote!(
            #alloc_ty: ::core::clone::Clone
        )),
        (false, false) => {}
    }

    for param in &input.generics.params {
        if let GenericParam::Type(ty_param) = param {
            if alloc.alloc_param_ident.as_ref() != Some(&ty_param.ident) {
                let ident = &ty_param.ident;
                extra_predicates.push(::syn::parse_quote!(
                    #ident: #crate_path::#trait_ident<#alloc_ty>
                ));
            }
        }
    }

    if !extra_predicates.is_empty() {
        impl_generics_src
            .make_where_clause()
            .predicates
            .extend(extra_predicates);
    }

    let (impl_generics, _, where_clause) = impl_generics_src.split_for_impl();

    let method = match kind {
        TraitKind::Clone => quote! {
            #[inline]
            fn clone_in(&self, #alloc_ident: #alloc_ty) -> Self {
                #body
            }
        },
        TraitKind::Default => quote! {
            #[inline]
            fn default_in(#alloc_ident: #alloc_ty) -> Self {
                #body
            }
        },
        TraitKind::Deallocate => quote! {
            #[inline]
            unsafe fn deallocate_in(self, #alloc_ident: &#alloc_ty) {
                #body
            }
        },
    };

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics #crate_path::#trait_ident<#alloc_ty> for #item_ident #ty_generics #where_clause {
            #method
        }
    })
}

fn resolve_alloc(generics: &Generics, span: Span) -> Result<AllocSpec> {
    let type_params: BTreeSet<String> = generics
        .params
        .iter()
        .filter_map(|p| match p {
            GenericParam::Type(tp) => Some(tp.ident.to_string()),
            _ => None,
        })
        .collect();

    // Type and const parameters share the same namespace in Rust, so both
    // must be avoided when picking a fresh allocator parameter name.
    let existing_idents: BTreeSet<String> = generics
        .params
        .iter()
        .filter_map(|p| match p {
            GenericParam::Type(tp) => Some(tp.ident.to_string()),
            GenericParam::Const(cp) => Some(cp.ident.to_string()),
            GenericParam::Lifetime(_) => None,
        })
        .collect();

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
                if pred_ty.lifetimes.is_none() {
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
    }

    match matches.len() {
        1 => {
            let ident = matches.pop().expect("len checked to be 1");
            let has_clone_bound = param_has_clone_bound(generics, &ident);
            Ok(AllocSpec {
                ty: ::syn::parse_quote!(#ident),
                is_fresh: false,
                alloc_param_ident: Some(ident),
                has_clone_bound,
            })
        }
        0 => {
            let fresh = pick_fresh_ident(&existing_idents, span);
            Ok(AllocSpec {
                ty: ::syn::parse_quote!(#fresh),
                is_fresh: true,
                alloc_param_ident: None,
                has_clone_bound: false,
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
                     implement the trait manually"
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
        if trait_bound.lifetimes.is_some()
            || !matches!(trait_bound.modifier, TraitBoundModifier::None)
        {
            return false;
        }
        trait_bound
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "Allocator" && seg.arguments.is_empty())
    })
}

fn path_is_std_clone(path: &Path) -> bool {
    if path.segments.iter().any(|seg| !seg.arguments.is_empty()) {
        return false;
    }
    match path.segments.len() {
        1 => path.leading_colon.is_none() && path.segments[0].ident == "Clone",
        3 => {
            (path.segments[0].ident == "core" || path.segments[0].ident == "std")
                && path.segments[1].ident == "clone"
                && path.segments[2].ident == "Clone"
        }
        _ => false,
    }
}

fn bounds_include_clone(bounds: &Punctuated<TypeParamBound, Token![+]>) -> bool {
    bounds.iter().any(|bound| {
        let TypeParamBound::Trait(trait_bound) = bound else {
            return false;
        };
        if trait_bound.lifetimes.is_some()
            || !matches!(trait_bound.modifier, TraitBoundModifier::None)
        {
            return false;
        }
        path_is_std_clone(&trait_bound.path)
    })
}

fn param_has_clone_bound(generics: &Generics, ident: &Ident) -> bool {
    for param in &generics.params {
        if let GenericParam::Type(tp) = param {
            if tp.ident == *ident && bounds_include_clone(&tp.bounds) {
                return true;
            }
        }
    }
    if let Some(where_clause) = &generics.where_clause {
        for pred in &where_clause.predicates {
            if let WherePredicate::Type(pred_ty) = pred {
                if pred_ty.lifetimes.is_none()
                    && bare_type_param_ident(&pred_ty.bounded_ty) == Some(ident)
                    && bounds_include_clone(&pred_ty.bounds)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn parse_unmanaged_crate_path(attrs: &[Attribute]) -> Result<Option<Path>> {
    let mut crate_path = None;
    for attr in attrs {
        if !attr.path().is_ident("unmanaged") {
            continue;
        }
        if !matches!(attr.meta, Meta::List(_)) {
            return Err(Error::new_spanned(
                attr,
                "expected `#[unmanaged(crate = path::to::unmanaged)]`",
            ));
        }
        let mut saw_option = false;
        attr.parse_nested_meta(|meta| {
            saw_option = true;
            if meta.path.is_ident("crate") {
                if crate_path.is_some() {
                    return Err(meta.error("duplicate `crate` option in `#[unmanaged(...)]`"));
                }
                let value = meta.value()?;
                if value.peek(LitStr) {
                    return Err(value.error(
                        "expected a path without quotes, e.g. `#[unmanaged(crate = ::my_unmanaged)]`",
                    ));
                }
                let path = value.call(Path::parse_mod_style)?;
                validate_crate_path(&path)?;
                crate_path = Some(path);
                Ok(())
            } else {
                Err(meta.error(
                    "unsupported `#[unmanaged(...)]` option; expected `crate = path::to::unmanaged`",
                ))
            }
        })?;
        if !saw_option {
            return Err(Error::new_spanned(
                attr,
                "`#[unmanaged(...)]` requires at least one option, e.g. `crate = path::to::unmanaged`",
            ));
        }
    }
    Ok(crate_path)
}

fn validate_crate_path(path: &Path) -> Result<()> {
    let mut saw_non_relative_prefix = path.leading_colon.is_some();
    for (idx, seg) in path.segments.iter().enumerate() {
        let ident = &seg.ident;
        if ident == "Self" {
            return Err(Error::new_spanned(
                ident,
                "`Self` cannot be used in `#[unmanaged(crate = ...)]`",
            ));
        }
        if ident == "crate" || ident == "self" {
            if path.leading_colon.is_some() || idx > 0 {
                return Err(Error::new_spanned(
                    ident,
                    "invalid module path in `#[unmanaged(crate = ...)]`",
                ));
            }
            if ident == "crate" {
                saw_non_relative_prefix = true;
            }
        } else if ident == "super" {
            if saw_non_relative_prefix {
                return Err(Error::new_spanned(
                    ident,
                    "invalid module path in `#[unmanaged(crate = ...)]`",
                ));
            }
        } else {
            saw_non_relative_prefix = true;
        }
    }
    Ok(())
}

fn reject_unmanaged_attr(attrs: &[Attribute]) -> Result<()> {
    for attr in attrs {
        if attr.path().is_ident("unmanaged") {
            return Err(Error::new_spanned(
                attr,
                "`#[unmanaged(...)]` is only valid on structs and enums",
            ));
        }
    }
    Ok(())
}

fn reject_nested_unmanaged_attrs(input: &DeriveInput) -> Result<()> {
    for param in &input.generics.params {
        match param {
            GenericParam::Lifetime(p) => reject_unmanaged_attr(&p.attrs)?,
            GenericParam::Type(p) => reject_unmanaged_attr(&p.attrs)?,
            GenericParam::Const(p) => reject_unmanaged_attr(&p.attrs)?,
        }
    }
    match &input.data {
        Data::Struct(data) => {
            for field in &data.fields {
                reject_unmanaged_attr(&field.attrs)?;
            }
        }
        Data::Enum(data) => {
            for variant in &data.variants {
                reject_unmanaged_attr(&variant.attrs)?;
                for field in &variant.fields {
                    reject_unmanaged_attr(&field.attrs)?;
                }
            }
        }
        Data::Union(_) => unreachable!("unions rejected in expand()"),
    }
    Ok(())
}

fn field_binding(index: usize) -> Ident {
    Ident::new(&format!("__unmanaged_field_{index}"), Span::mixed_site())
}

fn parse_default_attr(attrs: &[Attribute]) -> Result<Option<Span>> {
    let mut found = None;
    for attr in attrs {
        if !attr.path().is_ident("default") {
            continue;
        }
        if !matches!(attr.meta, Meta::Path(_)) {
            return Err(Error::new_spanned(
                &attr.meta,
                "`#[default]` does not take arguments",
            ));
        }
        if found.is_some() {
            return Err(Error::new_spanned(attr, "duplicate `#[default]` attribute"));
        }
        found = Some(
            attr.path()
                .get_ident()
                .map_or_else(Span::call_site, Ident::span),
        );
    }
    Ok(found)
}

fn reject_default_attr(attrs: &[Attribute]) -> Result<()> {
    for attr in attrs {
        if attr.path().is_ident("default") {
            return Err(Error::new_spanned(
                attr,
                "`#[default]` is only valid on enum variants",
            ));
        }
    }
    Ok(())
}

fn reject_field_default_attrs(fields: &Fields) -> Result<()> {
    for field in fields {
        reject_default_attr(&field.attrs)?;
    }
    Ok(())
}

fn alloc_arg(alloc_ident: &Ident, index: usize, total: usize) -> TokenStream {
    if index + 1 < total {
        quote!(::core::clone::Clone::clone(&#alloc_ident))
    } else {
        quote!(#alloc_ident)
    }
}

fn build_clone_in_body(
    input: &DeriveInput,
    crate_path: &TokenStream,
    alloc_ident: &Ident,
) -> Result<TokenStream> {
    match &input.data {
        Data::Struct(data) => Ok(clone_in_struct(&data.fields, crate_path, alloc_ident)),
        Data::Enum(data) => {
            if data.variants.is_empty() {
                return Ok(quote! {
                    let _ = #alloc_ident;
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
                        let bindings: Vec<Ident> =
                            (0..fields.unnamed.len()).map(field_binding).collect();
                        let exprs: Vec<TokenStream> = bindings
                            .iter()
                            .enumerate()
                            .map(|(i, b)| {
                                let alloc = alloc_arg(alloc_ident, i, total);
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
                            let binding = field_binding(i);
                            let alloc = alloc_arg(alloc_ident, i, total);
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
                quote!(let _ = #alloc_ident;)
            };
            Ok(quote! {
                #unused
                match self {
                    #(#arms,)*
                }
            })
        }
        Data::Union(_) => unreachable!("unions rejected in expand()"),
    }
}

fn clone_in_struct(fields: &Fields, crate_path: &TokenStream, alloc_ident: &Ident) -> TokenStream {
    let total = fields.len();
    match fields {
        Fields::Unit => quote! {
            let _ = #alloc_ident;
            Self
        },
        Fields::Unnamed(fields) => {
            if fields.unnamed.is_empty() {
                return quote! {
                    let _ = #alloc_ident;
                    Self()
                };
            }
            let exprs: Vec<TokenStream> = (0..total)
                .map(|i| {
                    let idx = Index::from(i);
                    let alloc = alloc_arg(alloc_ident, i, total);
                    quote!(#crate_path::CloneIn::clone_in(&self.#idx, #alloc))
                })
                .collect();
            quote!(Self(#(#exprs),*))
        }
        Fields::Named(fields) => {
            if fields.named.is_empty() {
                return quote! {
                    let _ = #alloc_ident;
                    Self {}
                };
            }
            let inits: Vec<TokenStream> = fields
                .named
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    let fname = field.ident.as_ref().expect("named field has ident");
                    let alloc = alloc_arg(alloc_ident, i, total);
                    quote!(#fname: #crate_path::CloneIn::clone_in(&self.#fname, #alloc))
                })
                .collect();
            quote!(Self { #(#inits),* })
        }
    }
}

fn build_default_in_body(
    input: &DeriveInput,
    crate_path: &TokenStream,
    alloc_ident: &Ident,
) -> Result<TokenStream> {
    reject_default_attr(&input.attrs)?;

    match &input.data {
        Data::Struct(data) => {
            reject_field_default_attrs(&data.fields)?;
            Ok(default_in_fields(
                quote!(Self),
                &data.fields,
                crate_path,
                alloc_ident,
            ))
        }
        Data::Enum(data) => {
            let mut default_variant = None;
            for variant in &data.variants {
                reject_field_default_attrs(&variant.fields)?;
                if let Some(span) = parse_default_attr(&variant.attrs)? {
                    if default_variant.is_some() {
                        return Err(Error::new(
                            span,
                            "multiple variants marked with `#[default]`",
                        ));
                    }
                    default_variant = Some(variant);
                }
            }
            let Some(variant) = default_variant else {
                return Err(Error::new_spanned(
                    &input.ident,
                    "`#[derive(DefaultIn)]` on an enum requires one variant marked with `#[default]`",
                ));
            };
            let vident = &variant.ident;
            Ok(default_in_fields(
                quote!(Self::#vident),
                &variant.fields,
                crate_path,
                alloc_ident,
            ))
        }
        Data::Union(_) => unreachable!("unions rejected in expand()"),
    }
}

fn default_in_fields(
    ctor: TokenStream,
    fields: &Fields,
    crate_path: &TokenStream,
    alloc_ident: &Ident,
) -> TokenStream {
    let total = fields.len();
    match fields {
        Fields::Unit => quote! {
            let _ = #alloc_ident;
            #ctor
        },
        Fields::Unnamed(fields) => {
            if fields.unnamed.is_empty() {
                return quote! {
                    let _ = #alloc_ident;
                    #ctor()
                };
            }
            let exprs: Vec<TokenStream> = (0..total)
                .map(|i| {
                    let alloc = alloc_arg(alloc_ident, i, total);
                    quote!(#crate_path::DefaultIn::default_in(#alloc))
                })
                .collect();
            quote!(#ctor(#(#exprs),*))
        }
        Fields::Named(fields) => {
            if fields.named.is_empty() {
                return quote! {
                    let _ = #alloc_ident;
                    #ctor {}
                };
            }
            let inits: Vec<TokenStream> = fields
                .named
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    let fname = field.ident.as_ref().expect("named field has ident");
                    let alloc = alloc_arg(alloc_ident, i, total);
                    quote!(#fname: #crate_path::DefaultIn::default_in(#alloc))
                })
                .collect();
            quote!(#ctor { #(#inits),* })
        }
    }
}

fn build_deallocate_in_body(
    input: &DeriveInput,
    crate_path: &TokenStream,
    alloc_ident: &Ident,
) -> Result<TokenStream> {
    match &input.data {
        Data::Struct(data) => Ok(deallocate_in_struct(&data.fields, crate_path, alloc_ident)),
        Data::Enum(data) => {
            if data.variants.is_empty() {
                return Ok(quote! {
                    let _ = #alloc_ident;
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
                        let bindings: Vec<Ident> =
                            (0..fields.unnamed.len()).map(field_binding).collect();
                        let calls = deallocate_calls(&bindings, crate_path, alloc_ident);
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
                            let binding = field_binding(i);
                            pats.push(quote!(#fname: #binding));
                            bindings.push(binding);
                        }
                        let calls = deallocate_calls(&bindings, crate_path, alloc_ident);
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
                quote!(let _ = #alloc_ident;)
            };
            Ok(quote! {
                #unused
                match self {
                    #(#arms,)*
                }
            })
        }
        Data::Union(_) => unreachable!("unions rejected in expand()"),
    }
}

fn deallocate_in_struct(
    fields: &Fields,
    crate_path: &TokenStream,
    alloc_ident: &Ident,
) -> TokenStream {
    match fields {
        Fields::Unit => quote! {
            let Self = self;
            let _ = #alloc_ident;
        },
        Fields::Unnamed(fields) => {
            if fields.unnamed.is_empty() {
                return quote! {
                    let Self() = self;
                    let _ = #alloc_ident;
                };
            }
            let bindings: Vec<Ident> = (0..fields.unnamed.len()).map(field_binding).collect();
            let calls = deallocate_calls(&bindings, crate_path, alloc_ident);
            quote! {
                let Self(#(#bindings),*) = self;
                #(#calls)*
            }
        }
        Fields::Named(fields) => {
            if fields.named.is_empty() {
                return quote! {
                    let Self {} = self;
                    let _ = #alloc_ident;
                };
            }
            let mut pats = Vec::with_capacity(fields.named.len());
            let mut bindings = Vec::with_capacity(fields.named.len());
            for (i, field) in fields.named.iter().enumerate() {
                let fname = field.ident.as_ref().expect("named field has ident");
                let binding = field_binding(i);
                pats.push(quote!(#fname: #binding));
                bindings.push(binding);
            }
            let calls = deallocate_calls(&bindings, crate_path, alloc_ident);
            quote! {
                let Self { #(#pats),* } = self;
                #(#calls)*
            }
        }
    }
}

fn deallocate_calls(
    bindings: &[Ident],
    crate_path: &TokenStream,
    alloc_ident: &Ident,
) -> Vec<TokenStream> {
    // Generated calls forward the caller's `DeallocateIn::deallocate_in` safety
    // obligation on `#alloc_ident` for each destructured field in order.
    bindings
        .iter()
        .map(|binding| {
            quote! {
                unsafe {
                    #crate_path::DeallocateIn::deallocate_in(#binding, #alloc_ident)
                };
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ::syn::DeriveInput;

    use crate::expand::{expand_clone_in, expand_deallocate_in, expand_default_in, resolve_alloc};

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

        let attr_union = parse("#[default] union U { a: u32 }");
        assert_err_contains(expand_default_in(&attr_union).unwrap_err(), "unions");
    }

    #[test]
    fn default_in_enum_requires_single_default_variant() {
        let none = parse("enum E { A, B }");
        assert_err_contains(expand_default_in(&none).unwrap_err(), "#[default]");

        let multiple = parse("enum E { #[default] A, #[default] B }");
        assert_err_contains(
            expand_default_in(&multiple).unwrap_err(),
            "multiple variants",
        );
    }

    #[test]
    fn rejects_ambiguous_allocator_params() {
        let inline = parse("struct S<A1: Allocator, A2: Allocator> { a: A1, b: A2 }");
        assert_err_contains(
            expand_clone_in(&inline).unwrap_err(),
            "multiple `Allocator`-bounded type parameters",
        );

        let mixed = parse("struct S<A1: Allocator, A2> where A2: Allocator { a: A1, b: A2 }");
        assert_err_contains(
            expand_clone_in(&mixed).unwrap_err(),
            "multiple `Allocator`-bounded type parameters",
        );

        let hrtb = parse("struct S<A> where for<'a> A: Allocator { a: A }");
        let spec = resolve_alloc(&hrtb.generics, hrtb.ident.span()).expect("should succeed");
        assert!(spec.is_fresh);

        let inline_hrtb = parse("struct S<A: for<'a> Allocator> { a: A }");
        let spec =
            resolve_alloc(&inline_hrtb.generics, inline_hrtb.ident.span()).expect("should succeed");
        assert!(spec.is_fresh);

        let where_bound_hrtb = parse("struct S<A> where A: for<'a> Allocator { a: A }");
        let spec = resolve_alloc(&where_bound_hrtb.generics, where_bound_hrtb.ident.span())
            .expect("should succeed");
        assert!(spec.is_fresh);
    }

    #[test]
    fn rejects_misplaced_and_malformed_default_attr() {
        let on_struct = parse("#[default] struct S;");
        assert_err_contains(
            expand_default_in(&on_struct).unwrap_err(),
            "only valid on enum variants",
        );

        let on_struct_field = parse("struct S { #[default] x: u32 }");
        assert_err_contains(
            expand_default_in(&on_struct_field).unwrap_err(),
            "only valid on enum variants",
        );

        let on_variant_field = parse("enum E { A(#[default] u32) }");
        assert_err_contains(
            expand_default_in(&on_variant_field).unwrap_err(),
            "only valid on enum variants",
        );

        let with_value = parse("enum E { #[default = true] A }");
        assert_err_contains(
            expand_default_in(&with_value).unwrap_err(),
            "does not take arguments",
        );

        let with_list = parse("enum E { #[default()] A }");
        assert_err_contains(
            expand_default_in(&with_list).unwrap_err(),
            "does not take arguments",
        );

        let dup_on_variant = parse("enum E { #[default] #[default] A }");
        assert_err_contains(
            expand_default_in(&dup_on_variant).unwrap_err(),
            "duplicate `#[default]`",
        );
    }

    #[test]
    fn pick_fresh_ident_avoids_type_and_const_params() {
        let ty_collision = parse("struct S<__UnmanagedAlloc>(__UnmanagedAlloc);");
        let spec = resolve_alloc(&ty_collision.generics, ty_collision.ident.span())
            .expect("should pick fresh ident");
        assert!(spec.is_fresh);
        let ty = &spec.ty;
        assert_eq!(::quote::quote!(#ty).to_string(), "__UnmanagedAlloc0");

        let const_collision =
            parse("struct S<const __UnmanagedAlloc: usize>([u8; __UnmanagedAlloc]);");
        let spec = resolve_alloc(&const_collision.generics, const_collision.ident.span())
            .expect("should pick fresh ident");
        assert!(spec.is_fresh);
        let ty = &spec.ty;
        assert_eq!(::quote::quote!(#ty).to_string(), "__UnmanagedAlloc0");
    }

    #[test]
    fn omits_redundant_allocator_and_clone_bounds() {
        let alloc_only = parse("struct S<A: Allocator> { x: u32 }");
        let dealloc = expand_deallocate_in(&alloc_only).unwrap().to_string();
        assert!(
            !dealloc.contains("where"),
            "unexpected where clause: {dealloc}"
        );
        let clone = expand_clone_in(&alloc_only).unwrap().to_string();
        assert!(
            clone.contains("where A : :: core :: clone :: Clone"),
            "expected only Clone bound, got: {clone}"
        );
        assert!(
            !clone.contains("__private :: Allocator"),
            "unexpected Allocator bound: {clone}"
        );
        let default = expand_default_in(&alloc_only).unwrap().to_string();
        assert!(
            default.contains("where A : :: core :: clone :: Clone"),
            "expected only Clone bound, got: {default}"
        );
        assert!(
            !default.contains("__private :: Allocator"),
            "unexpected Allocator bound: {default}"
        );

        let empty_where = parse("struct S<A: Allocator> where { x: u32 }");
        let empty_where_dealloc = expand_deallocate_in(&empty_where).unwrap().to_string();
        assert!(
            !empty_where_dealloc.contains("where"),
            "unexpected dangling where clause: {empty_where_dealloc}"
        );

        let inline_both = parse("struct S<A: Allocator + Clone = Global> { x: u32 }");
        for out in [
            expand_clone_in(&inline_both).unwrap().to_string(),
            expand_default_in(&inline_both).unwrap().to_string(),
            expand_deallocate_in(&inline_both).unwrap().to_string(),
        ] {
            assert!(!out.contains("where"), "unexpected where clause: {out}");
        }

        let where_both = parse("struct S<A> where A: Allocator + ::core::clone::Clone { x: u32 }");
        let where_core = parse("struct S<A> where A: Allocator + core::clone::Clone { x: u32 }");
        let mixed_std = parse("struct S<A: Allocator> where A: std::clone::Clone { x: u32 }");
        let mixed_abs_std = parse("struct S<A: Allocator> where A: ::std::clone::Clone { x: u32 }");
        let split_where = parse("struct S<A> where A: Allocator, A: Clone { x: u32 }");
        let mixed_rev = parse("struct S<A: Clone> where A: Allocator { x: u32 }");
        for (input, expected_where_clones) in [
            (&where_both, 1),
            (&where_core, 1),
            (&mixed_std, 1),
            (&mixed_abs_std, 1),
            (&split_where, 1),
            (&mixed_rev, 0),
        ] {
            for out in [
                expand_clone_in(input).unwrap().to_string(),
                expand_default_in(input).unwrap().to_string(),
                expand_deallocate_in(input).unwrap().to_string(),
            ] {
                let (_, after_where) = out.split_once("where").expect("input has where clause");
                let (where_clause, _) = after_where
                    .split_once('{')
                    .expect("impl has body starting with `{`");
                assert!(
                    !where_clause.contains("__private :: Allocator"),
                    "unexpected duplicate Allocator in: {out}"
                );
                assert_eq!(
                    where_clause.matches("Clone").count(),
                    expected_where_clones,
                    "unexpected Clone count in where clause: {out}"
                );
            }
        }
    }

    #[test]
    fn keeps_clone_bound_for_non_std_or_hrtb_clone() {
        let non_std = parse("struct S<A: Allocator + my_mod::Clone> { x: u32 }");
        let hrtb_where = parse("struct S<A: Allocator> where for<'a> A: Clone { x: u32 }");
        let hrtb_inline = parse("struct S<A: Allocator + for<'a> Clone> { x: u32 }");
        let abs_single = parse("struct S<A: Allocator + ::Clone> { x: u32 }");
        let with_args = parse("struct S<A: Allocator + Clone<u32>> { x: u32 }");
        let maybe_bound = parse("struct S<A: Allocator + ?Clone> { x: u32 }");
        let other_param = parse("struct S<T: Clone, A: Allocator> { t: T }");
        let non_bare_ty = parse("struct S<A: Allocator> where &'static A: Clone { x: u32 }");

        for input in [
            &non_std,
            &hrtb_where,
            &hrtb_inline,
            &abs_single,
            &with_args,
            &maybe_bound,
            &other_param,
            &non_bare_ty,
        ] {
            for out in [
                expand_clone_in(input).unwrap().to_string(),
                expand_default_in(input).unwrap().to_string(),
            ] {
                assert!(
                    out.contains("A : :: core :: clone :: Clone"),
                    "expected explicit core Clone bound in: {out}"
                );
            }
        }
    }

    #[test]
    fn fresh_allocator_emits_combined_bounds() {
        let unit = parse("struct Unit;");
        let clone = expand_clone_in(&unit).unwrap().to_string();
        assert!(
            clone.contains(
                "__UnmanagedAlloc : :: unmanaged :: __private :: Allocator + :: core :: clone :: Clone"
            ),
            "unexpected clone output: {clone}"
        );
        let default = expand_default_in(&unit).unwrap().to_string();
        assert!(
            default.contains(
                "__UnmanagedAlloc : :: unmanaged :: __private :: Allocator + :: core :: clone :: Clone"
            ),
            "unexpected default output: {default}"
        );
        let dealloc = expand_deallocate_in(&unit).unwrap().to_string();
        assert!(
            dealloc.contains("__UnmanagedAlloc : :: unmanaged :: __private :: Allocator"),
            "unexpected dealloc output: {dealloc}"
        );
        assert!(
            !dealloc.contains("Clone"),
            "dealloc should not require Clone: {dealloc}"
        );
    }

    #[test]
    fn crate_path_override_rewrites_all_generated_paths() {
        let input =
            parse("#[unmanaged(crate = ::custom::reexport)] struct S<T, A: Allocator> { a: T }");
        for out in [
            expand_clone_in(&input).unwrap().to_string(),
            expand_default_in(&input).unwrap().to_string(),
            expand_deallocate_in(&input).unwrap().to_string(),
        ] {
            assert!(
                out.contains(":: custom :: reexport ::"),
                "expected custom path in: {out}"
            );
            assert!(
                !out.contains(":: unmanaged"),
                "unexpected default ::unmanaged path in: {out}"
            );
        }

        let enum_input = parse(
            "#[unmanaged(crate = ::custom::reexport)] enum E<T, A: Allocator> { #[default] Unit, Tuple(T), Named { x: A } }",
        );
        for out in [
            expand_clone_in(&enum_input).unwrap().to_string(),
            expand_default_in(&enum_input).unwrap().to_string(),
            expand_deallocate_in(&enum_input).unwrap().to_string(),
        ] {
            assert!(
                out.contains(":: custom :: reexport ::"),
                "expected custom path in enum output: {out}"
            );
            assert!(
                !out.contains(":: unmanaged"),
                "unexpected default ::unmanaged path in enum output: {out}"
            );
        }

        let fresh = parse("#[unmanaged(crate = ::custom::reexport)] struct Fresh<T>(T);");
        for out in [
            expand_clone_in(&fresh).unwrap().to_string(),
            expand_default_in(&fresh).unwrap().to_string(),
            expand_deallocate_in(&fresh).unwrap().to_string(),
        ] {
            assert!(
                out.contains(":: custom :: reexport :: __private :: Allocator"),
                "expected custom __private::Allocator path in: {out}"
            );
            assert!(
                !out.contains(":: unmanaged"),
                "unexpected default ::unmanaged path in: {out}"
            );
        }

        let valid_paths = [
            ("crate", "crate ::"),
            ("crate::reexport", "crate :: reexport ::"),
            ("self::reexport", "self :: reexport ::"),
            ("super::super::reexport", "super :: super :: reexport ::"),
            ("self::super::reexport", "self :: super :: reexport ::"),
            ("::r#type::reexport", ":: r#type :: reexport ::"),
        ];
        for (path, expected) in valid_paths {
            let src = format!("#[unmanaged(crate = {path})] struct P<A: Allocator>(A);");
            let parsed = parse(&src);
            let out = expand_clone_in(&parsed).unwrap().to_string();
            assert!(
                out.contains(expected),
                "expected {expected:?} for {path:?}, got: {out}"
            );
        }

        let trailing =
            parse("#[unmanaged(crate = ::custom::reexport,)] struct Tr<A: Allocator>(A);");
        assert!(expand_deallocate_in(&trailing)
            .unwrap()
            .to_string()
            .contains(":: custom :: reexport ::"));
    }

    #[test]
    fn rejects_malformed_and_misplaced_unmanaged_attr() {
        let bare = parse("#[unmanaged] struct S;");
        assert_err_contains(expand_clone_in(&bare).unwrap_err(), "expected");

        let name_value = parse("#[unmanaged = ::foo] struct S;");
        assert_err_contains(expand_default_in(&name_value).unwrap_err(), "expected");

        let empty = parse("#[unmanaged()] struct S;");
        assert_err_contains(
            expand_deallocate_in(&empty).unwrap_err(),
            "at least one option",
        );

        let valid_then_empty = parse("#[unmanaged(crate = ::a)] #[unmanaged()] struct S;");
        assert_err_contains(
            expand_clone_in(&valid_then_empty).unwrap_err(),
            "at least one option",
        );

        let unknown = parse("#[unmanaged(foo = ::bar)] struct S;");
        assert_err_contains(expand_clone_in(&unknown).unwrap_err(), "unsupported");

        let missing_value = parse("#[unmanaged(crate)] struct S;");
        assert_err_contains(expand_clone_in(&missing_value).unwrap_err(), "expected `=`");

        let quoted = parse("#[unmanaged(crate = \"::foo\")] struct S;");
        assert_err_contains(expand_clone_in(&quoted).unwrap_err(), "without quotes");

        let syntax_errors = [
            "#[unmanaged(crate = )] struct S;",
            "#[unmanaged(crate = ::foo::)] struct S;",
            "#[unmanaged(crate = ::foo::<u32>)] struct S;",
            "#[unmanaged(crate = ::foo<u32>)] struct S;",
            "#[unmanaged(crate(foo))] struct S;",
        ];
        for src in syntax_errors {
            let input = parse(src);
            assert!(
                expand_clone_in(&input).is_err(),
                "expected syntax error for {src}"
            );
        }

        let invalid_self_paths = [
            "#[unmanaged(crate = Self)] struct S;",
            "#[unmanaged(crate = ::Self)] struct S;",
            "#[unmanaged(crate = foo::Self)] struct S;",
        ];
        for src in invalid_self_paths {
            let input = parse(src);
            assert_err_contains(expand_clone_in(&input).unwrap_err(), "`Self`");
        }

        let invalid_keyword_paths = [
            "#[unmanaged(crate = ::crate)] struct S;",
            "#[unmanaged(crate = ::self)] struct S;",
            "#[unmanaged(crate = ::super)] struct S;",
            "#[unmanaged(crate = foo::crate)] struct S;",
            "#[unmanaged(crate = foo::self)] struct S;",
            "#[unmanaged(crate = foo::super)] struct S;",
            "#[unmanaged(crate = crate::super)] struct S;",
        ];
        for src in invalid_keyword_paths {
            let input = parse(src);
            assert_err_contains(expand_clone_in(&input).unwrap_err(), "invalid module path");
        }

        let dup_same = parse("#[unmanaged(crate = ::a, crate = ::b)] struct S;");
        assert_err_contains(expand_clone_in(&dup_same).unwrap_err(), "duplicate `crate`");

        let dup_two = parse("#[unmanaged(crate = ::a)] #[unmanaged(crate = ::b)] struct S;");
        assert_err_contains(
            expand_deallocate_in(&dup_two).unwrap_err(),
            "duplicate `crate`",
        );

        let attr_union = parse("#[unmanaged(crate = ::a)] union U { x: u32 }");
        assert_err_contains(expand_clone_in(&attr_union).unwrap_err(), "unions");
        assert_err_contains(expand_default_in(&attr_union).unwrap_err(), "unions");
        assert_err_contains(expand_deallocate_in(&attr_union).unwrap_err(), "unions");

        let misplaced_cases = [
            "struct S { #[unmanaged(crate = ::a)] x: u32 }",
            "enum E { #[unmanaged(crate = ::a)] #[default] A }",
            "enum E { #[default] A(#[unmanaged(crate = ::a)] u32) }",
            "struct S<#[unmanaged(crate = ::a)] A: Allocator> { x: u32 }",
            "struct S<#[unmanaged(crate = ::a)] 'a, A: Allocator> { x: &'a A }",
            "struct S<#[unmanaged(crate = ::a)] const N: usize>([u8; N]);",
        ];
        for src in misplaced_cases {
            let input = parse(src);
            assert_err_contains(
                expand_clone_in(&input).unwrap_err(),
                "only valid on structs and enums",
            );
            assert_err_contains(
                expand_default_in(&input).unwrap_err(),
                "only valid on structs and enums",
            );
            assert_err_contains(
                expand_deallocate_in(&input).unwrap_err(),
                "only valid on structs and enums",
            );
        }
    }
}
