//! `#[derive(Encode, Decode, Packet)]` for `lux-protocol`.
//!
//! Fields are written in declaration order. Per-field attributes (at most one):
//! `#[varint]` (`i32`), `#[varlong]` (`i64`), `#[max_len = N]` (`EncodeLimited`/`DecodeLimited`,
//! e.g. a string limit in UTF-16 units or a collection limit).
//! Enums: VarInt ordinal, then the variant's fields; unknown ordinals are `DecodeError::BadEnum`.

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Ts;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Error, Expr, Field, Fields, Ident, Result, parse_macro_input};

#[proc_macro_derive(Encode, attributes(varint, varlong, max_len))]
pub fn derive_encode(input: TokenStream) -> TokenStream {
    encode(&parse_macro_input!(input as DeriveInput))
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

#[proc_macro_derive(Decode, attributes(varint, varlong, max_len))]
pub fn derive_decode(input: TokenStream) -> TokenStream {
    decode(&parse_macro_input!(input as DeriveInput))
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// `#[packet(id = EXPR, name = "...", state = Play, flow = Clientbound[, terminal][, skippable])]`
#[proc_macro_derive(Packet, attributes(packet))]
pub fn derive_packet(input: TokenStream) -> TokenStream {
    packet(&parse_macro_input!(input as DeriveInput))
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

enum Kind {
    Plain,
    VarInt,
    VarLong,
    Limited(Box<Expr>),
}

fn kind(f: &Field) -> Result<Kind> {
    let mut k = Kind::Plain;
    for a in &f.attrs {
        let new = if a.path().is_ident("varint") {
            a.meta.require_path_only()?;
            Kind::VarInt
        } else if a.path().is_ident("varlong") {
            a.meta.require_path_only()?;
            Kind::VarLong
        } else if a.path().is_ident("max_len") {
            Kind::Limited(Box::new(a.meta.require_name_value()?.value.clone()))
        } else {
            continue;
        };
        if !matches!(k, Kind::Plain) {
            return Err(Error::new_spanned(
                a,
                "at most one of #[varint], #[varlong], #[max_len] per field",
            ));
        }
        k = new;
    }
    Ok(k)
}

/// `Path { a: __f0, .. }` / `Path(__f0, ..)` / `Path` and the bound names.
fn pattern(path: Ts, fields: &Fields) -> (Ts, Vec<Ident>) {
    let binds: Vec<Ident> = (0..fields.len()).map(|i| format_ident!("__f{i}")).collect();
    let pat = match fields {
        Fields::Named(n) => {
            let names = n.named.iter().map(|f| &f.ident);
            quote!(#path { #(#names: #binds),* })
        }
        Fields::Unnamed(_) => quote!(#path(#(#binds),*)),
        Fields::Unit => path,
    };
    (pat, binds)
}

fn encode_fields(fields: &Fields, binds: &[Ident]) -> Result<Ts> {
    let stmts = fields.iter().zip(binds).map(|(f, b)| {
        Ok(match kind(f)? {
            Kind::Plain => quote!(::lux_protocol::Encode::encode(#b, w)?;),
            Kind::VarInt => quote!(::lux_protocol::codec::write_varint(w, *#b);),
            Kind::VarLong => quote!(::lux_protocol::codec::write_varlong(w, *#b);),
            Kind::Limited(n) => {
                quote!(::lux_protocol::codec::EncodeLimited::encode_limited(#b, w, (#n) as usize)?;)
            }
        })
    });
    stmts.collect()
}

fn decode_fields(path: Ts, fields: &Fields) -> Result<Ts> {
    let exprs = fields
        .iter()
        .map(|f| {
            Ok(match kind(f)? {
                Kind::Plain => quote!(::lux_protocol::Decode::decode(r)?),
                Kind::VarInt => quote!(::lux_protocol::codec::read_varint(r)?),
                Kind::VarLong => quote!(::lux_protocol::codec::read_varlong(r)?),
                Kind::Limited(n) => {
                    quote!(::lux_protocol::codec::DecodeLimited::decode_limited(r, (#n) as usize)?)
                }
            })
        })
        .collect::<Result<Vec<_>>>()?;
    // struct-literal fields evaluate in source order, so wire order is declaration order
    Ok(match fields {
        Fields::Named(n) => {
            let names = n.named.iter().map(|f| &f.ident);
            quote!(#path { #(#names: #exprs),* })
        }
        Fields::Unnamed(_) => quote!(#path(#(#exprs),*)),
        Fields::Unit => path,
    })
}

fn variants(input: &DeriveInput) -> Result<Vec<&syn::Variant>> {
    let Data::Enum(e) = &input.data else {
        unreachable!()
    };
    e.variants
        .iter()
        .map(|v| match &v.discriminant {
            Some((_, d)) => Err(Error::new_spanned(
                d,
                "explicit discriminants are not supported: the wire id is the ordinal",
            )),
            None => Ok(v),
        })
        .collect()
}

fn encode(input: &DeriveInput) -> Result<Ts> {
    let body = match &input.data {
        Data::Struct(s) => {
            let (pat, binds) = pattern(quote!(Self), &s.fields);
            let stmts = encode_fields(&s.fields, &binds)?;
            quote!(#[allow(unused_variables)] let #pat = self; #stmts)
        }
        Data::Enum(_) => {
            let arms = variants(input)?
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let id = &v.ident;
                    let (pat, binds) = pattern(quote!(Self::#id), &v.fields);
                    let stmts = encode_fields(&v.fields, &binds)?;
                    let i = i as i32;
                    Ok(quote!(#pat => { ::lux_protocol::codec::write_varint(w, #i); #stmts }))
                })
                .collect::<Result<Vec<_>>>()?;
            quote!(match self { #(#arms)* })
        }
        Data::Union(_) => return Err(Error::new_spanned(input, "unions are not supported")),
    };
    let name = &input.ident;
    let g = bounded(input, quote!(::lux_protocol::Encode));
    let (ig, tg, wc) = g.split_for_impl();
    Ok(quote! {
        impl #ig ::lux_protocol::Encode for #name #tg #wc {
            fn encode(
                &self,
                w: &mut ::lux_protocol::bytes::BytesMut,
            ) -> ::core::result::Result<(), ::lux_protocol::EncodeError> {
                #body
                ::core::result::Result::Ok(())
            }
        }
    })
}

fn decode(input: &DeriveInput) -> Result<Ts> {
    let body = match &input.data {
        Data::Struct(s) => decode_fields(quote!(Self), &s.fields)?,
        Data::Enum(_) => {
            let arms = variants(input)?
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let id = &v.ident;
                    let expr = decode_fields(quote!(Self::#id), &v.fields)?;
                    let i = i as i32;
                    Ok(quote!(#i => #expr,))
                })
                .collect::<Result<Vec<_>>>()?;
            quote! {
                match ::lux_protocol::codec::read_varint(r)? {
                    #(#arms)*
                    v => return ::core::result::Result::Err(::lux_protocol::DecodeError::BadEnum(v)),
                }
            }
        }
        Data::Union(_) => return Err(Error::new_spanned(input, "unions are not supported")),
    };
    let name = &input.ident;
    let g = bounded(input, quote!(::lux_protocol::Decode));
    let (ig, tg, wc) = g.split_for_impl();
    Ok(quote! {
        impl #ig ::lux_protocol::Decode for #name #tg #wc {
            fn decode(r: &mut &[u8]) -> ::core::result::Result<Self, ::lux_protocol::DecodeError> {
                ::core::result::Result::Ok(#body)
            }
        }
    })
}

/// Like std derives: every type parameter gets the derived trait as a bound.
fn bounded(input: &DeriveInput, bound: Ts) -> syn::Generics {
    let mut g = input.generics.clone();
    for p in g.type_params_mut() {
        p.bounds.push(syn::parse_quote!(#bound));
    }
    g
}

fn packet(input: &DeriveInput) -> Result<Ts> {
    let (mut id, mut name, mut state, mut flow) = (None, None, None, None);
    let (mut terminal, mut skippable) = (false, false);
    let attr = input
        .attrs
        .iter()
        .find(|a| a.path().is_ident("packet"))
        .ok_or_else(|| {
            Error::new_spanned(
                &input.ident,
                "missing #[packet(id = .., name = .., state = .., flow = ..)]",
            )
        })?;
    attr.parse_nested_meta(|m| {
        if m.path.is_ident("id") {
            id = Some(m.value()?.parse::<Expr>()?);
        } else if m.path.is_ident("name") {
            name = Some(m.value()?.parse::<syn::LitStr>()?);
        } else if m.path.is_ident("state") {
            state = Some(m.value()?.parse::<Ident>()?);
        } else if m.path.is_ident("flow") {
            flow = Some(m.value()?.parse::<Ident>()?);
        } else if m.path.is_ident("terminal") {
            terminal = true;
        } else if m.path.is_ident("skippable") {
            skippable = true;
        } else {
            return Err(m.error("expected id, name, state, flow, terminal or skippable"));
        }
        Ok(())
    })?;
    let missing = |what| Error::new_spanned(attr, format!("#[packet] needs `{what} = ..`"));
    let (id, name, state, flow) = (
        id.ok_or_else(|| missing("id"))?,
        name.ok_or_else(|| missing("name"))?,
        state.ok_or_else(|| missing("state"))?,
        flow.ok_or_else(|| missing("flow"))?,
    );
    let terminal = terminal.then(|| {
        quote!(
            fn is_terminal(&self) -> bool {
                true
            }
        )
    });
    let skippable = skippable.then(|| {
        quote!(
            fn is_skippable(&self) -> bool {
                true
            }
        )
    });
    let ty = &input.ident;
    let (ig, tg, wc) = input.generics.split_for_impl();
    Ok(quote! {
        impl #ig ::lux_protocol::Packet for #ty #tg #wc {
            const ID: i32 = #id;
            const NAME: &'static str = #name;
            const PROTOCOL: ::lux_protocol::ConnectionProtocol = ::lux_protocol::ConnectionProtocol::#state;
            const FLOW: ::lux_protocol::PacketFlow = ::lux_protocol::PacketFlow::#flow;
            #terminal
            #skippable
        }
    })
}
