//! Parsing and validation for `#[unmanaged(...)]` attributes.

use ::proc_macro2::Span;
use ::syn::punctuated::Punctuated;
use ::syn::{Attribute, Error, LitStr, Path, Result, Token, Type, Variant, WherePredicate};

/// Parsed container-level `#[unmanaged(...)]` attributes.
pub(crate) struct ContainerAttrs {
    pub(crate) alloc: Option<Type>,
    pub(crate) crate_path: Path,
    has_crate_path: bool,
    pub(crate) bound: Option<Punctuated<WherePredicate, Token![,]>>,
    pub(crate) clone_in_bound: Option<Punctuated<WherePredicate, Token![,]>>,
    pub(crate) default_in_bound: Option<Punctuated<WherePredicate, Token![,]>>,
    pub(crate) deallocate_in_bound: Option<Punctuated<WherePredicate, Token![,]>>,
}

impl Default for ContainerAttrs {
    fn default() -> Self {
        Self {
            alloc: None,
            crate_path: ::syn::parse_quote!(::unmanaged),
            has_crate_path: false,
            bound: None,
            clone_in_bound: None,
            default_in_bound: None,
            deallocate_in_bound: None,
        }
    }
}

impl ContainerAttrs {
    /// Parses all `#[unmanaged(...)]` attributes attached to a struct or enum.
    pub(crate) fn parse(attrs: &[Attribute]) -> Result<Self> {
        let mut out = Self::default();
        for attr in attrs {
            if !attr.path().is_ident("unmanaged") {
                continue;
            }
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("alloc") {
                    if out.alloc.is_some() {
                        return Err(meta.error("duplicate `alloc` attribute"));
                    }
                    let value = meta.value()?;
                    out.alloc = Some(value.parse::<Type>()?);
                    Ok(())
                } else if meta.path.is_ident("crate") {
                    if out.has_crate_path {
                        return Err(meta.error("duplicate `crate` attribute"));
                    }
                    let value = meta.value()?;
                    let path = if value.peek(LitStr) {
                        let lit: LitStr = value.parse()?;
                        lit.parse::<Path>()?
                    } else {
                        value.parse::<Path>()?
                    };
                    out.crate_path = path;
                    out.has_crate_path = true;
                    Ok(())
                } else if meta.path.is_ident("bound") {
                    if out.bound.is_some() {
                        return Err(meta.error("duplicate `bound` attribute"));
                    }
                    out.bound = Some(parse_bound_value(&meta)?);
                    Ok(())
                } else if meta.path.is_ident("clone_in") {
                    parse_trait_bound_override(&meta, "clone_in", &mut out.clone_in_bound)
                } else if meta.path.is_ident("default_in") {
                    parse_trait_bound_override(&meta, "default_in", &mut out.default_in_bound)
                } else if meta.path.is_ident("deallocate_in") {
                    parse_trait_bound_override(&meta, "deallocate_in", &mut out.deallocate_in_bound)
                } else if meta.path.is_ident("default") {
                    Err(meta.error(
                        "`#[unmanaged(default)]` is only valid on enum variants, not containers",
                    ))
                } else {
                    Err(meta.error("unknown `unmanaged` container attribute"))
                }
            })?;
        }
        Ok(out)
    }
}

/// Parses a `trait_name(bound = "...")` nested attribute group.
fn parse_trait_bound_override(
    meta: &::syn::meta::ParseNestedMeta<'_>,
    name: &str,
    slot: &mut Option<Punctuated<WherePredicate, Token![,]>>,
) -> Result<()> {
    meta.parse_nested_meta(|nested| {
        if nested.path.is_ident("bound") {
            if slot.is_some() {
                return Err(nested.error(format!("duplicate `{name}(bound = ...)` attribute")));
            }
            *slot = Some(parse_bound_value(&nested)?);
            Ok(())
        } else {
            Err(nested.error(format!("unknown `{name}` attribute key; expected `bound`")))
        }
    })
}

/// Parses `= "Predicate, ..."` into a punctuated list of where predicates.
fn parse_bound_value(
    meta: &::syn::meta::ParseNestedMeta<'_>,
) -> Result<Punctuated<WherePredicate, Token![,]>> {
    let value = meta.value()?;
    let lit: LitStr = value.parse()?;
    lit.parse_with(Punctuated::<WherePredicate, Token![,]>::parse_terminated)
}

/// Parses `#[unmanaged(...)]` attributes on an enum variant.
///
/// Returns `Some(span)` if `#[unmanaged(default)]` is present, rejecting
/// duplicate `default` attributes and any unknown key.
pub(crate) fn parse_variant_default(variant: &Variant) -> Result<Option<Span>> {
    let mut default_span = None;
    for attr in &variant.attrs {
        if !attr.path().is_ident("unmanaged") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("default") {
                if !meta.input.is_empty() && !meta.input.peek(Token![,]) {
                    return Err(meta.error("`#[unmanaged(default)]` does not take a value"));
                }
                if default_span.is_some() {
                    return Err(meta.error("duplicate `default` attribute on variant"));
                }
                default_span = Some(
                    meta.path
                        .get_ident()
                        .map_or_else(Span::call_site, |i| i.span()),
                );
                Ok(())
            } else {
                Err(meta
                    .error("unknown `unmanaged` variant attribute; only `default` is supported"))
            }
        })?;
    }
    Ok(default_span)
}

/// Rejects any `#[unmanaged(...)]` attribute placed on a struct or variant field.
pub(crate) fn reject_field_attrs(fields: &::syn::Fields) -> Result<()> {
    for field in fields {
        for attr in &field.attrs {
            if attr.path().is_ident("unmanaged") {
                return Err(Error::new_spanned(
                    attr,
                    "`#[unmanaged(...)]` attributes are not supported on fields",
                ));
            }
        }
    }
    Ok(())
}
