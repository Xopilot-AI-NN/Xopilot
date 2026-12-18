use super::Reply;
use subrust::{
    check::{TY_I32, TY_STR, TY_UNIT},
    platform::{
        HostDef, HostFnDef, Platform, SR_E_LIMIT, SR_OK,
        SrErr, ht,
    },
};

const API: HostDef = HostDef {
    structs: &[],
    fns: &[
        HostFnDef {
            name: "print_str",
            params: &[ht(TY_STR)],
            ret: ht(TY_UNIT),
        },
        HostFnDef {
            name: "print_i32",
            params: &[ht(TY_I32)],
            ret: ht(TY_UNIT),
        },
    ],
};
struct Host<'a> {
    reply: &'a mut Reply,
    types: &'a subrust::Chk,
}
impl Platform for Host<'_> {
    fn host_call(
        &mut self,
        id: u16,
        args: &[u64],
        _ret: &mut [u64],
    ) -> SrErr {
        match id {
            0 => {
                self.reply.append(&String::from_utf8_lossy(
                    self.types.str_bytes(args[0] as u32),
                ))
            }
            1 => self
                .reply
                .append(&(args[0] as i32).to_string()),
            _ => return subrust::platform::SR_E_HOST,
        }
        if self.reply.limit { SR_E_LIMIT } else { SR_OK }
    }
}

pub(super) fn run(source: &str, reply: &mut Reply) {
    let lowered = match lower_print(source) {
        Ok(code) => code,
        Err(error) => {
            reply.line = Some(error.span().start().line);
            reply.fail(&error.to_string());
            return;
        }
    };
    let source = lowered.as_str();
    let mut mem = Box::new(subrust::MEM_INIT);
    let mut types = Box::new(subrust::CHK_INIT);
    if !subrust::check_source(
        source, &mut mem, &mut types, &API,
    ) {
        let d = mem.diags[0];
        let offset = (d.span.lo as usize).min(source.len());
        reply.line = Some(
            1 + source.as_bytes()[..offset]
                .iter()
                .filter(|&&b| b == b'\n')
                .count(),
        );
        reply.fail(subrust::diag::diag_text(d.code));
        return;
    }
    let mut instance = Box::new(subrust::INSTANCE_INIT);
    let mut host = Host {
        reply,
        types: &types,
    };
    match subrust::call(
        source,
        &mem,
        &types,
        &mut instance,
        &mut host,
        "main",
        &[],
        1_000_000,
    ) {
        SR_OK => {}
        SR_E_LIMIT => {
            reply.limit = true;
            reply.fail("Execution limit exceeded");
        }
        subrust::platform::SR_E_LINK => {
            reply.fail("Expected fn main()")
        }
        subrust::platform::SR_E_TRAP => {
            reply.limit = instance.trap_code
                == subrust::diag::E_T_FUEL;
            let offset = (instance.trap_lo as usize)
                .min(source.len());
            reply.line = Some(
                1 + source.as_bytes()[..offset]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count(),
            );
            reply.fail(subrust::diag::diag_text(
                instance.trap_code,
            ));
        }
        _ => reply.fail("Rust runtime error"),
    }
}

// Subrust has no macros. Lower only ordinary print calls, using the parser's
// byte ranges so comments, string contents and unrelated macros remain intact.
fn lower_print(source: &str) -> syn::Result<String> {
    use syn::{
        Expr, Lit, Token, punctuated::Punctuated,
        spanned::Spanned, visit::Visit,
    };
    struct Prints<'a> {
        source: &'a str,
        changes: Vec<(std::ops::Range<usize>, String)>,
        error: Option<syn::Error>,
    }
    impl Prints<'_> {
        fn expand(
            &self,
            mac: &syn::Macro,
        ) -> syn::Result<String> {
            let args = mac.parse_body_with(Punctuated::<Expr,Token![,]>::parse_terminated)?;
            let mut args = args.iter();
            let fmt = match args.next() {
                Some(Expr::Lit(syn::ExprLit {
                    lit: Lit::Str(s),
                    ..
                })) => s.value(),
                None => String::new(),
                _ => {
                    return Err(syn::Error::new(
                        mac.span(),
                        "Expected a format string",
                    ));
                }
            };
            let mut out = String::from("{ ");
            let mut parts = fmt.split("{}").peekable();
            while let Some(part) = parts.next() {
                if part.contains(['{', '}']) {
                    return Err(syn::Error::new(
                        mac.span(),
                        "Only {} placeholders are supported",
                    ));
                }
                if !part.is_empty() {
                    out.push_str(&format!(
                        "print_str({part:?}); "
                    ));
                }
                if parts.peek().is_some() {
                    let expr =
                        args.next().ok_or_else(|| {
                            syn::Error::new(
                                mac.span(),
                                "Missing format argument",
                            )
                        })?;
                    let name = if matches!(
                        expr,
                        Expr::Lit(syn::ExprLit {
                            lit: Lit::Str(_),
                            ..
                        })
                    ) {
                        "print_str"
                    } else {
                        "print_i32"
                    };
                    let range: std::ops::Range<usize> =
                        expr.span().byte_range();
                    out.push_str(&format!(
                        "{name}({}); ",
                        &self.source[range]
                    ));
                }
            }
            if args.next().is_some() {
                return Err(syn::Error::new(
                    mac.span(),
                    "Unused format argument",
                ));
            }
            if mac.path.is_ident("println") {
                out.push_str(r#"print_str("\n");"#);
            }
            out.push('}');
            Ok(out)
        }
    }
    impl<'ast> Visit<'ast> for Prints<'_> {
        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            if mac.path.is_ident("print")
                || mac.path.is_ident("println")
            {
                match self.expand(mac) {
                    Ok(expansion) => self.changes.push((
                        mac.span().byte_range(),
                        expansion,
                    )),
                    Err(err) => self.error = Some(err),
                }
            }
        }
    }
    let file = syn::parse_str::<syn::File>(source)?;
    let mut visitor = Prints {
        source,
        changes: vec![],
        error: None,
    };
    visitor.visit_file(&file);
    if let Some(error) = visitor.error {
        return Err(error);
    }
    let mut out = source.to_owned();
    for (range, expanded) in
        visitor.changes.into_iter().rev()
    {
        out.replace_range(range, &expanded);
    }
    Ok(out)
}
