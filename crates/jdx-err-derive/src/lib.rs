//! Derive macro for `jdx_err::Diagnostic`.
//!
//! Designed to pair cleanly with `#[derive(thiserror::Error)]` without triggering
//! `unused_assignments` warnings on struct or enum fields.

use proc_macro::TokenStream;
use proc_macro2::{Span as ProcSpan, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Data, DeriveInput, Fields, Ident, LitInt, LitStr, Path, Token, parse_macro_input,
};

/// Derives `jdx_err::Diagnostic` for structs and enums that implement `std::error::Error`.
///
/// # Type / Variant Attributes
///
/// ```ignore
/// #[diagnostic(
///     code(my_app::config::parse),          // or code("MY_ERR_CODE")
///     severity(error),                      // error | warning | advice
///     url("https://example.com/docs"),      // supports "{field}" interpolation
///     help("fix `{field}` in config.toml"), // supports "{field}" interpolation
///     exit_code(2),                         // optional process exit code
///     cancelled,                            // marks error as user cancellation
///     transparent,                          // delegates to single inner Diagnostic field
/// )]
/// ```
///
/// # Field Attributes
///
/// - `#[source_code]` — `Source`, `Option<Source>`, or `Box<Source>`
/// - `#[label]` / `#[label("msg")]` / `#[label(primary, "msg")]` / `#[label(secondary, "msg")]`
///   — works on `Span`, `Range<usize>`, `usize`, `Label`, `Vec<Label>`, and `Option<T>`
/// - `#[help]` — dynamic help (`String`, `&str`, `Cow<str>`, or `Option<T>`)
/// - `#[code]` — dynamic code (`String`, `&str`, `Cow<str>`, or `Option<T>`)
/// - `#[url]` — dynamic url (`String`, `&str`, `Cow<str>`, or `Option<T>`)
/// - `#[related]` — child diagnostics (`Vec<D>`, `Option<D>`)
/// - `#[diagnostic_source]` — delegates `diagnostic_source()` to that field
#[proc_macro_derive(
    Diagnostic,
    attributes(
        diagnostic,
        source_code,
        label,
        help,
        code,
        url,
        related,
        diagnostic_source
    )
)]
pub fn derive_diagnostic(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand(&input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

#[derive(Default)]
struct DiagAttr {
    code: Option<String>,
    severity: Option<Ident>,
    help: Option<String>,
    url: Option<String>,
    exit_code: Option<i32>,
    cancelled: bool,
    transparent: bool,
}

enum DiagArg {
    Code(String),
    Severity(Ident),
    Help(String),
    Url(String),
    ExitCode(i32),
    Cancelled,
    Transparent,
}

impl Parse for DiagArg {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let key: Ident = input.parse()?;
        match key.to_string().as_str() {
            "cancelled" => Ok(Self::Cancelled),
            "transparent" => Ok(Self::Transparent),
            "code" => {
                let content;
                syn::parenthesized!(content in input);
                if content.peek(LitStr) {
                    let lit: LitStr = content.parse()?;
                    Ok(Self::Code(lit.value()))
                } else {
                    let path: Path = content.parse()?;
                    let rendered = path
                        .segments
                        .iter()
                        .map(|seg| seg.ident.to_string())
                        .collect::<Vec<_>>()
                        .join("::");
                    Ok(Self::Code(rendered))
                }
            }
            "severity" => {
                let content;
                syn::parenthesized!(content in input);
                let ident: Ident = content.parse()?;
                Ok(Self::Severity(ident))
            }
            "help" => {
                let content;
                syn::parenthesized!(content in input);
                let lit: LitStr = content.parse()?;
                Ok(Self::Help(lit.value()))
            }
            "url" => {
                let content;
                syn::parenthesized!(content in input);
                let lit: LitStr = content.parse()?;
                Ok(Self::Url(lit.value()))
            }
            "exit_code" => {
                let content;
                syn::parenthesized!(content in input);
                let lit: LitInt = content.parse()?;
                let code = lit.base10_parse::<i32>()?;
                Ok(Self::ExitCode(code))
            }
            other => Err(syn::Error::new(
                key.span(),
                format!("unknown #[diagnostic(...)] argument `{other}`"),
            )),
        }
    }
}

fn parse_diag_attrs(attrs: &[Attribute]) -> syn::Result<DiagAttr> {
    let mut out = DiagAttr::default();
    for attr in attrs {
        if !attr.path().is_ident("diagnostic") {
            continue;
        }
        if matches!(attr.meta, syn::Meta::Path(_)) {
            continue;
        }
        let args = attr.parse_args_with(Punctuated::<DiagArg, Token![,]>::parse_terminated)?;
        for arg in args {
            match arg {
                DiagArg::Code(c) => out.code = Some(c),
                DiagArg::Severity(s) => out.severity = Some(s),
                DiagArg::Help(h) => out.help = Some(h),
                DiagArg::Url(u) => out.url = Some(u),
                DiagArg::ExitCode(e) => out.exit_code = Some(e),
                DiagArg::Cancelled => out.cancelled = true,
                DiagArg::Transparent => out.transparent = true,
            }
        }
    }
    Ok(out)
}

#[derive(Clone)]
struct LabelSpec {
    primary: bool,
    message: Option<String>,
}

fn parse_label_attr(attr: &Attribute) -> syn::Result<LabelSpec> {
    if matches!(attr.meta, syn::Meta::Path(_)) {
        return Ok(LabelSpec {
            primary: true,
            message: None,
        });
    }
    attr.parse_args_with(|input: ParseStream<'_>| {
        let mut primary = true;
        let mut message = None;
        if input.peek(Ident) {
            let kind: Ident = input.parse()?;
            match kind.to_string().as_str() {
                "primary" => primary = true,
                "secondary" => primary = false,
                other => {
                    return Err(syn::Error::new(
                        kind.span(),
                        format!("expected `primary` or `secondary`, found `{other}`"),
                    ));
                }
            }
            if input.peek(Token![,]) {
                let _: Token![,] = input.parse()?;
                if !input.is_empty() {
                    let lit: LitStr = input.parse()?;
                    message = Some(lit.value());
                }
            }
        } else if !input.is_empty() {
            let lit: LitStr = input.parse()?;
            message = Some(lit.value());
        }
        Ok(LabelSpec { primary, message })
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldRole {
    SourceCode,
    Help,
    Code,
    Url,
    Related,
    DiagnosticSource,
}

struct FieldInfo {
    /// Original field name for named fields, or `None` for tuple fields.
    name: Option<Ident>,
    /// Local binding variable name used in generated match patterns.
    binding: Ident,
    roles: Vec<FieldRole>,
    labels: Vec<LabelSpec>,
}

impl FieldInfo {
    fn has_role(&self, role: FieldRole) -> bool {
        self.roles.contains(&role)
    }
}

fn collect_fields(fields: &Fields) -> syn::Result<Vec<FieldInfo>> {
    let mut infos = Vec::new();
    for (idx, field) in fields.iter().enumerate() {
        let binding = match &field.ident {
            Some(ident) => ident.clone(),
            None => format_ident!("__field_{idx}"),
        };
        let mut info = FieldInfo {
            name: field.ident.clone(),
            binding,
            roles: Vec::new(),
            labels: Vec::new(),
        };
        for attr in &field.attrs {
            if attr.path().is_ident("source_code") {
                info.roles.push(FieldRole::SourceCode);
            } else if attr.path().is_ident("label") {
                info.labels.push(parse_label_attr(attr)?);
            } else if attr.path().is_ident("help") {
                info.roles.push(FieldRole::Help);
            } else if attr.path().is_ident("code") {
                info.roles.push(FieldRole::Code);
            } else if attr.path().is_ident("url") {
                info.roles.push(FieldRole::Url);
            } else if attr.path().is_ident("related") {
                info.roles.push(FieldRole::Related);
            } else if attr.path().is_ident("diagnostic_source") {
                info.roles.push(FieldRole::DiagnosticSource);
            }
        }
        infos.push(info);
    }
    Ok(infos)
}

struct ArmSpec {
    pattern: TokenStream2,
    diag: DiagAttr,
    fields: Vec<FieldInfo>,
}

fn build_pattern(path: &TokenStream2, fields: &Fields, infos: &[FieldInfo]) -> TokenStream2 {
    match fields {
        Fields::Unit => quote! { #path },
        Fields::Unnamed(_) => {
            let bindings = infos.iter().map(|f| &f.binding);
            quote! { #path( #( #bindings ),* ) }
        }
        Fields::Named(_) => {
            let bindings = infos.iter().map(|f| {
                let name = f.name.as_ref().expect("named field has ident");
                quote! { #name }
            });
            quote! { #path { #( #bindings ),* } }
        }
    }
}

/// Renders a template string like `"invalid {field}"` or `"bad {0}"` into an expression
/// returning `::std::borrow::Cow<'_, str>`, or a plain `String` when `owned` is true.
fn format_template(template: &str, fields: &[FieldInfo], as_cow: bool) -> TokenStream2 {
    if !template.contains('{') {
        return if as_cow {
            quote! { ::std::borrow::Cow::Borrowed(#template) }
        } else {
            quote! { ::std::string::String::from(#template) }
        };
    }

    // Replace positional `{0}`, `{1}` placeholders with `{__field_0}`, `{__field_1}` so
    // `format!` can reference tuple bindings cleanly.
    let mut rewritten = template.to_string();
    for (idx, field) in fields.iter().enumerate() {
        if field.name.is_none() {
            let needle = format!("{{{idx}}}");
            let replacement = format!("{{{}}}", field.binding);
            rewritten = rewritten.replace(&needle, &replacement);
            let needle_fmt = format!("{{{idx}:");
            let replacement_fmt = format!("{{{}:", field.binding);
            rewritten = rewritten.replace(&needle_fmt, &replacement_fmt);
        }
    }

    if as_cow {
        quote! { ::std::borrow::Cow::Owned(::std::format!(#rewritten)) }
    } else {
        quote! { ::std::format!(#rewritten) }
    }
}

fn severity_expr(ident: &Ident) -> syn::Result<TokenStream2> {
    match ident.to_string().to_ascii_lowercase().as_str() {
        "error" => Ok(quote! { ::jdx_err::Severity::Error }),
        "warning" | "warn" => Ok(quote! { ::jdx_err::Severity::Warning }),
        "advice" | "info" => Ok(quote! { ::jdx_err::Severity::Advice }),
        other => Err(syn::Error::new(
            ident.span(),
            format!("unknown severity `{other}`; expected `error`, `warning`, or `advice`"),
        )),
    }
}

fn wrap_match(arms: &[TokenStream2]) -> TokenStream2 {
    quote! {
        #[allow(unused_variables)]
        match self {
            #( #arms, )*
        }
    }
}

fn gen_opt_str_method(
    arms: &[ArmSpec],
    role: FieldRole,
    attr_getter: impl Fn(&DiagAttr) -> Option<&str>,
) -> TokenStream2 {
    let arm_tokens = arms
        .iter()
        .map(|arm| {
            let pat = &arm.pattern;
            let body = if let Some(field) = arm.fields.iter().find(|f| f.has_role(role)) {
                let b = &field.binding;
                quote! { ::jdx_err::__private::AsOptStr::as_opt_str(#b) }
            } else if let Some(template) = attr_getter(&arm.diag) {
                let expr = format_template(template, &arm.fields, true);
                quote! { ::std::option::Option::Some(#expr) }
            } else {
                quote! { ::std::option::Option::None }
            };
            quote! { #pat => { #body } }
        })
        .collect::<Vec<_>>();
    wrap_match(&arm_tokens)
}

fn gen_severity_method(arms: &[ArmSpec]) -> syn::Result<TokenStream2> {
    let mut arm_tokens = Vec::with_capacity(arms.len());
    for arm in arms {
        let pat = &arm.pattern;
        let body = if let Some(s) = &arm.diag.severity {
            severity_expr(s)?
        } else {
            quote! { ::jdx_err::Severity::Error }
        };
        arm_tokens.push(quote! { #pat => { #body } });
    }
    Ok(wrap_match(&arm_tokens))
}

fn gen_labels_method(arms: &[ArmSpec]) -> TokenStream2 {
    let arm_tokens = arms
        .iter()
        .map(|arm| {
            let pat = &arm.pattern;
            let pushes: Vec<TokenStream2> = arm
                .fields
                .iter()
                .flat_map(|field| {
                    let b = &field.binding;
                    field.labels.iter().map(move |spec| {
                        let primary = spec.primary;
                        let msg_expr = if let Some(msg) = &spec.message {
                            let rendered = format_template(msg, &arm.fields, false);
                            quote! { ::std::option::Option::Some(#rendered) }
                        } else {
                            quote! { ::std::option::Option::None }
                        };
                        quote! {
                            __labels.extend(::jdx_err::__private::ToLabels::to_labels(#b, #primary, #msg_expr));
                        }
                    })
                })
                .collect();
            if pushes.is_empty() {
                quote! { #pat => ::std::vec::Vec::new() }
            } else {
                quote! {
                    #pat => {
                        let mut __labels = ::std::vec::Vec::new();
                        #( #pushes )*
                        __labels
                    }
                }
            }
        })
        .collect::<Vec<_>>();
    wrap_match(&arm_tokens)
}

fn gen_related_method(arms: &[ArmSpec]) -> TokenStream2 {
    let arm_tokens = arms
        .iter()
        .map(|arm| {
            let pat = &arm.pattern;
            let pushes: Vec<TokenStream2> = arm
                .fields
                .iter()
                .filter(|f| f.has_role(FieldRole::Related))
                .map(|field| {
                    let b = &field.binding;
                    quote! {
                        __related.extend(::jdx_err::__private::AsRelated::as_related(#b));
                    }
                })
                .collect();
            if pushes.is_empty() {
                quote! { #pat => ::std::vec::Vec::new() }
            } else {
                quote! {
                    #pat => {
                        let mut __related = ::std::vec::Vec::new();
                        #( #pushes )*
                        __related
                    }
                }
            }
        })
        .collect::<Vec<_>>();
    wrap_match(&arm_tokens)
}

fn gen_diag_source_method(arms: &[ArmSpec]) -> TokenStream2 {
    let arm_tokens = arms
        .iter()
        .map(|arm| {
            let pat = &arm.pattern;
            let explicit = arm
                .fields
                .iter()
                .find(|f| f.has_role(FieldRole::DiagnosticSource));
            let transparent_single = if arm.diag.transparent && arm.fields.len() == 1 {
                arm.fields.first()
            } else {
                None
            };
            let body = if let Some(field) = explicit.or(transparent_single) {
                let b = &field.binding;
                quote! { ::jdx_err::__private::AsDiagnosticSource::as_diagnostic_source(#b) }
            } else {
                quote! { ::std::option::Option::None }
            };
            quote! { #pat => { #body } }
        })
        .collect::<Vec<_>>();
    wrap_match(&arm_tokens)
}

fn collect_arms(input: &DeriveInput) -> syn::Result<Vec<ArmSpec>> {
    match &input.data {
        Data::Struct(data) => {
            let diag = parse_diag_attrs(&input.attrs)?;
            let fields = collect_fields(&data.fields)?;
            let pattern = build_pattern(&quote! { Self }, &data.fields, &fields);
            Ok(vec![ArmSpec {
                pattern,
                diag,
                fields,
            }])
        }
        Data::Enum(data) => {
            let mut list = Vec::with_capacity(data.variants.len());
            for variant in &data.variants {
                let diag = parse_diag_attrs(&variant.attrs)?;
                let fields = collect_fields(&variant.fields)?;
                let v_ident = &variant.ident;
                let pattern = build_pattern(&quote! { Self::#v_ident }, &variant.fields, &fields);
                list.push(ArmSpec {
                    pattern,
                    diag,
                    fields,
                });
            }
            Ok(list)
        }
        Data::Union(_) => Err(syn::Error::new(
            ProcSpan::call_site(),
            "#[derive(Diagnostic)] cannot be derived for unions",
        )),
    }
}

fn expand(input: &DeriveInput) -> syn::Result<TokenStream2> {
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let arms = collect_arms(input)?;

    let code_body = gen_opt_str_method(&arms, FieldRole::Code, |d| d.code.as_deref());
    let severity_body = gen_severity_method(&arms)?;
    let help_body = gen_opt_str_method(&arms, FieldRole::Help, |d| d.help.as_deref());
    let url_body = gen_opt_str_method(&arms, FieldRole::Url, |d| d.url.as_deref());

    let source_code_body = wrap_match(
        &arms
            .iter()
            .map(|arm| {
                let pat = &arm.pattern;
                let body = if let Some(field) = arm
                    .fields
                    .iter()
                    .find(|f| f.has_role(FieldRole::SourceCode))
                {
                    let b = &field.binding;
                    quote! { ::jdx_err::__private::AsOptSource::as_opt_source(#b) }
                } else {
                    quote! { ::std::option::Option::None }
                };
                quote! { #pat => { #body } }
            })
            .collect::<Vec<_>>(),
    );

    let labels_body = gen_labels_method(&arms);
    let related_body = gen_related_method(&arms);

    let exit_code_body = wrap_match(
        &arms
            .iter()
            .map(|arm| {
                let pat = &arm.pattern;
                let body = if let Some(c) = arm.diag.exit_code {
                    quote! { ::std::option::Option::Some(#c) }
                } else {
                    quote! { ::std::option::Option::None }
                };
                quote! { #pat => #body }
            })
            .collect::<Vec<_>>(),
    );

    let cancelled_body = wrap_match(
        &arms
            .iter()
            .map(|arm| {
                let pat = &arm.pattern;
                let val = arm.diag.cancelled;
                quote! { #pat => #val }
            })
            .collect::<Vec<_>>(),
    );

    let diag_source_body = gen_diag_source_method(&arms);

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics ::jdx_err::Diagnostic for #ident #ty_generics #where_clause {
            fn code(&self) -> ::std::option::Option<::std::borrow::Cow<'_, str>> {
                #code_body
            }

            fn severity(&self) -> ::jdx_err::Severity {
                #severity_body
            }

            fn help(&self) -> ::std::option::Option<::std::borrow::Cow<'_, str>> {
                #help_body
            }

            fn url(&self) -> ::std::option::Option<::std::borrow::Cow<'_, str>> {
                #url_body
            }

            fn source_code(&self) -> ::std::option::Option<&::jdx_err::Source> {
                #source_code_body
            }

            fn labels(&self) -> ::std::vec::Vec<::jdx_err::Label> {
                #labels_body
            }

            fn related(&self) -> ::std::vec::Vec<&dyn ::jdx_err::Diagnostic> {
                #related_body
            }

            fn exit_code(&self) -> ::std::option::Option<i32> {
                #exit_code_body
            }

            fn is_cancelled(&self) -> bool {
                #cancelled_body
            }

            fn diagnostic_source(&self) -> ::std::option::Option<&dyn ::jdx_err::Diagnostic> {
                #diag_source_body
            }
        }
    })
}
