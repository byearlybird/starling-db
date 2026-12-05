//! `#[derive(Collection)]` for starlingdb's typed API (`starlingdb::typed`), which re-exports it.
//!
//! ```ignore
//! #[derive(Serialize, Deserialize, Collection)]
//! #[collection("todos")]
//! struct Todo { title: String, done: bool }
//! ```
//!
//! names the struct's collection and gives it one function per field, `Todo::title()` and
//! `Todo::done()`, each returning that field typed for queries and updates.
//!
//! A field is stored under the name serde gives it, so the macro reads serde's attributes too. It
//! follows `rename = "…"` and the skips, and refuses the ones that would make its names wrong.
use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use quote::quote;
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{Attribute, Data, DeriveInput, Error, Fields, LitStr, Result};

#[proc_macro_derive(Collection, attributes(collection))]
pub fn derive_collection(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as DeriveInput);
    expand(&input).unwrap_or_else(Error::into_compile_error).into()
}

fn expand(input: &DeriveInput) -> Result<Tokens> {
    let record = &input.ident;
    let Some(attribute) = input.attrs.iter().find(|attribute| attribute.path().is_ident("collection")) else {
        return Err(Error::new(
            record.span(),
            "Collection needs the collection's name: #[collection(\"todos\")]",
        ));
    };
    let collection: LitStr = attribute.parse_args()?;
    if !input.generics.params.is_empty() {
        return Err(Error::new(
            input.generics.span(),
            "Collection cannot be derived for a generic struct",
        ));
    }
    let Data::Struct(data) = &input.data else {
        return Err(Error::new(record.span(), "Collection can only be derived for a struct"));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(Error::new(record.span(), "Collection needs a struct with named fields"));
    };
    for attribute in &input.attrs {
        // Only field-level attributes are followed, so any struct-level renaming is refused. Passing
        // `rename_all` as the renaming key makes `serde_naming` report it as `Renamed`.
        if let Naming::Renamed(_) | Naming::Skipped = serde_naming(attribute, "rename_all")? {
            return Err(Error::new(
                attribute.span(),
                "Collection does not follow this serde attribute on a struct",
            ));
        }
    }

    let mut accessors = Vec::new();
    for field in &fields.named {
        let ident = field.ident.as_ref().expect("named fields have names");
        let mut stored = ident.unraw().to_string();
        let mut skipped = false;
        for attribute in &field.attrs {
            match serde_naming(attribute, "rename")? {
                Naming::Unchanged => {}
                Naming::Renamed(name) => stored = name,
                Naming::Skipped => skipped = true,
            }
        }
        if skipped {
            continue;
        }
        let (visibility, value) = (&field.vis, &field.ty);
        let doc = format!("The `{stored}` field, for queries and updates.");
        accessors.push(quote! {
            #[doc = #doc]
            // Every field gets one, and an app may use only some.
            #[allow(dead_code)]
            #visibility fn #ident() -> ::starlingdb::typed::Field<#record, #value> {
                ::starlingdb::typed::Field::new(#stored)
            }
        });
    }

    Ok(quote! {
        impl ::starlingdb::typed::Collection for #record {
            const NAME: &'static str = #collection;
        }
        impl #record {
            #(#accessors)*
        }
    })
}

enum Naming {
    Unchanged,
    Renamed(String),
    /// Never stored, or never read back: not a field to query or set.
    Skipped,
}

/// What one attribute does to a field's stored name, if it is a `#[serde(…)]` at all. `rename_key`
/// is the key whose string value renames. Attributes that would change names in a way this does
/// not follow are refused.
fn serde_naming(attribute: &Attribute, rename_key: &str) -> Result<Naming> {
    let mut naming = Naming::Unchanged;
    if !attribute.path().is_ident("serde") {
        return Ok(naming);
    }
    attribute.parse_nested_meta(|meta| {
        let is = |key: &str| meta.path.is_ident(key);
        if is(rename_key) {
            // `rename(serialize = …, deserialize = …)` has no `=`, and fails here: one name is needed.
            let name: LitStr = meta.value()?.parse()?;
            naming = Naming::Renamed(name.value());
            return Ok(());
        }
        if is("flatten") || is("rename_all") || is("rename_all_fields") {
            return Err(meta.error("Collection does not follow this serde attribute"));
        }
        if is("skip") || is("skip_serializing") || is("skip_deserializing") {
            naming = Naming::Skipped;
            return Ok(());
        }
        // Anything else leaves names alone; its value is read past.
        if meta.input.peek(syn::Token![=]) {
            meta.value()?.parse::<syn::Lit>()?;
        } else if meta.input.peek(syn::token::Paren) {
            let content;
            syn::parenthesized!(content in meta.input);
            content.parse::<Tokens>()?;
        }
        Ok(())
    })?;
    Ok(naming)
}
