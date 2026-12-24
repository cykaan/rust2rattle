//! Kendi belleğini bayt dizisi diye gösteren tür (utf_types'ın `as_bytes(&self) -> &[u8; 2]`'si). Kanıtlı hedefte tür
//! baytlarını ayrıca taşır ve onları gösterir; alansız enum hazır tablodan okur. Rust'ta ve kanıtsız hedefte aynen kalır.

use crate::dilim::{Texts, items_deep};
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, byte_views)
}

fn byte_views(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut names = vec![];
    for (_, t) in &mut texts {
        if let Some((found, edits)) = view_edits(t) {
            names.extend(found);
            *t = apply(t, edits);
        }
    }
    if names.is_empty() {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("bayt görünümleri kanıtlı hedef için yazılamadı"));
    }
    Some(Ok(format!("`{}` bayt görünümünü kanıtlı hedefte kendi alanından veriyor (ham gösterici yerine)", names.join("`, `"))))
}

const FIELD: &str = "__r2r_bytes";
const VIEW: &str = "__r2r_view";
const CAST: &str = "*const Self = core::ptr::from_ref(self);";

/// `at`'teki `{`'in kapandığı yerin sonrası.
fn closes(text: &str, at: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in text[at..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at + i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

struct Shape<'a> {
    items: Vec<&'a syn::Item>,
    impls: Vec<&'a syn::ItemImpl>,
}

impl Shape<'_> {
    fn is_plain_enum(&self, name: &str) -> bool {
        self.items.iter().any(|i| matches!(i, syn::Item::Enum(e) if e.ident == name && e.variants.iter().all(|v| v.fields.is_empty())))
    }
}

fn has_repr(attrs: &[syn::Attribute], what: &str) -> bool {
    attrs.iter().any(|a| toks(a).replace(' ', "") == format!("#[repr({what})]"))
}

fn view_edits(text: &str) -> Option<(Vec<String>, Vec<Edit>)> {
    if !text.contains(CAST) || text.contains(VIEW) {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let impls = items.iter().filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None }).filter(|i| i.trait_.is_none()).collect();
    let shape = Shape { items, impls };
    let (on, off) = (format!("#[cfg(feature = \"{PROOF_FEATURE}\")]"), format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]"));

    let mut out: Vec<Edit> = vec![];
    // Türün adı → (öğe türü, uzunluk).
    let mut views: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut methods = vec![];
    for (at, _) in text.match_indices(CAST) {
        let head = text[..at].rfind("fn ")?;
        let open = head + text[head..].find('{')?;
        let close = closes(text, open)?;
        let sig = &text[head..open];
        let (elem, len) = sig.split_once("-> &[")?.1.trim().strip_suffix(']')?.split_once(';')?;
        if !text[open..close].contains("&*ptr.cast()") || !sig.contains("(&self)") {
            return None;
        }
        let elem = elem.trim().to_string();
        let len = len.trim().to_string();
        // Makronun içindeyse onu çağıran her tür, değilse `impl`'in türü.
        let owners: Vec<&&syn::ItemImpl> =
            match ast.items.iter().find_map(|i| if let syn::Item::Macro(m) = i { m.span().byte_range().contains(&at).then_some(m.ident.as_ref()?) } else { None }) {
                Some(name) => shape.impls.iter().filter(|i| i.items.iter().any(|x| matches!(x, syn::ImplItem::Macro(m) if m.mac.path.is_ident(name)))).collect(),
                None => shape.impls.iter().filter(|i| i.span().byte_range().contains(&at)).collect(),
            };
        for i in owners {
            views.insert(toks(&i.self_ty).replace(' ', ""), (elem.clone(), len.clone()));
        }
        methods.push(sig.strip_prefix("fn ")?.split('(').next()?.to_string());
        out.push((
            open..close,
            format!("{{\n            {off}\n            {}\n            {on}\n            {{\n                self.{VIEW}()\n            }}\n        }}", &text[open..close]),
        ));
    }
    // `as_str`: baytların geçerliliği burada denetlenir (Rattle'da `from_utf8` sabit değil).
    for m in &methods {
        let call = format!("unsafe {{ core::str::from_utf8_unchecked(self.{m}()) }}");
        for (at, _) in text.match_indices(&call) {
            let head = text[..at].rfind("pub const fn ")?;
            let open = head + text[head..].find('{')?;
            let close = closes(text, open)?;
            let sig = text[head..open].replacen("const ", "", 1);
            out.push((head..head, format!("{off}\n        ")));
            out.push((
                close..close,
                format!(
                    "\n\n        /// Kanıtlı hedefte baytlar denetlenir.\n        #[inline(always)]\n        {on}\n        {sig}{{\n            match core::str::from_utf8(self.{m}()) {{\n                Ok(text) => text,\n                Err(_) => unreachable!(),\n            }}\n        }}"
                ),
            ));
        }
    }
    for (name, (elem, len)) in &views {
        let it = shape.items.iter().find(|i| matches!(i, syn::Item::Struct(s) if s.ident == name) || matches!(i, syn::Item::Enum(e) if e.ident == name))?;
        let end = it.span().byte_range().end;
        let view = |body: &str, before: &str| {
            format!(
                "\n\n{before}{on}\nimpl {name} {{\n    #[inline(always)]\n    const fn {VIEW}(&self) -> &[{elem}; {}] {{\n        {body}\n    }}\n}}",
                len.replace("Self::", &format!("{name}::"))
            )
        };
        match it {
            syn::Item::Enum(e) => {
                // Değerler 0'dan başlayıp birer artmalı.
                let mut n = 0u32;
                for v in &e.variants {
                    let (_, syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(d), .. })) = v.discriminant.as_ref()? else { return None };
                    if !v.fields.is_empty() || d.base10_parse::<u32>().ok()? != n {
                        return None;
                    }
                    n += 1;
                }
                if !has_repr(&e.attrs, elem) {
                    return None;
                }
                let table = format!("__R2R_{}", name.to_uppercase());
                let rows = (0..n).map(|x| format!("[{x}]")).collect::<Vec<_>>().join(", ");
                out.push((end..end, view(&format!("&{table}[*self as usize]"), &format!("{on}\nstatic {table}: [[{elem}; 1]; {n}] = [{rows}];\n\n"))));
            }
            syn::Item::Struct(s) => {
                let syn::Fields::Named(fields) = &s.fields else { return None };
                if !has_repr(&s.attrs, "C") {
                    return None;
                }
                let of: HashMap<String, String> = fields.named.iter().filter_map(|f| Some((f.ident.as_ref()?.to_string(), toks(&f.ty).replace(' ', "")))).collect();
                let at = fields.brace_token.span.close().byte_range().start;
                let comma = if fields.named.trailing_punct() { "" } else { "," };
                out.push((at..at, format!("{comma}    {on}\n    {FIELD}: [{elem}; {}],\n", of.len())));
                out.push((end..end, view(&format!("&self.{FIELD}"), "")));
                // Kurulduğu her yer.
                struct Built<'a> {
                    name: &'a str,
                    found: Vec<syn::ExprStruct>,
                }
                impl<'ast> Visit<'ast> for Built<'_> {
                    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
                        if toks(&i.self_ty).replace(' ', "") == self.name {
                            visit::visit_item_impl(self, i);
                        }
                    }
                    fn visit_expr_struct(&mut self, e: &'ast syn::ExprStruct) {
                        if e.path.is_ident("Self") || e.path.is_ident(self.name) {
                            self.found.push(e.clone());
                        }
                        visit::visit_expr_struct(self, e);
                    }
                }
                let mut b = Built { name, found: vec![] };
                b.visit_file(&ast);
                for e in &b.found {
                    let mut parts = vec![];
                    // Sıra, türün bildirimindeki sıradır (`repr(C)`).
                    for f in &fields.named {
                        let id = f.ident.as_ref()?;
                        let v = e.fields.iter().find(|x| matches!(&x.member, syn::Member::Named(n) if n == id))?;
                        let v = &text[v.expr.span().byte_range()];
                        parts.push(if shape.is_plain_enum(&of[&id.to_string()]) { format!("({v}) as {elem}") } else { format!("({v}).to_{elem}()") });
                    }
                    let at = e.brace_token.span.close().byte_range().start;
                    let comma = if e.fields.trailing_punct() { "" } else { ", " };
                    out.push((at..at, format!("{comma}{on} {FIELD}: [{}] ", parts.join(", "))));
                }
            }
            _ => return None,
        }
    }
    Some((views.into_keys().collect(), out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "#[repr(u8)] enum L { A = 0, B = 1 }\n#[repr(C)] struct T { x: L, y: L }\nimpl T { const LEN: usize = 2; fn new(y: L, x: L) -> Self { Self { y, x } } pub const fn as_bytes(&self) -> &[u8; Self::LEN] { let ptr: *const Self = core::ptr::from_ref(self); unsafe { &*ptr.cast() } } }";

    #[test]
    fn struct_keeps_its_bytes() {
        let (names, edits) = view_edits(SRC).unwrap();
        let t = apply(SRC, edits);
        assert_eq!(names, ["T"]);
        // Sıra kurucudaki değil, türün bildirimindeki sıradır.
        assert!(t.contains("__r2r_bytes: [(x) as u8, (y) as u8]") && t.contains("-> &[u8; T::LEN]") && t.contains("&self.__r2r_bytes"), "{t}");
        assert!(t.contains("&*ptr.cast()"));
        syn::parse_file(&t).unwrap();
        // Yerleşimi belli olmayan türe dokunulmaz.
        assert!(view_edits(&SRC.replace("#[repr(C)]", "")).is_none());
    }

    #[test]
    fn enum_reads_a_table() {
        let src = "#[repr(u8)] enum L { A = 0, B = 1 }\nimpl L { pub const fn as_bytes(&self) -> &[u8; 1] { let ptr: *const Self = core::ptr::from_ref(self); unsafe { &*ptr.cast() } } }";
        let t = apply(src, view_edits(src).unwrap().1);
        assert!(t.contains("static __R2R_L: [[u8; 1]; 2] = [[0], [1]];") && t.contains("&__R2R_L[*self as usize]"), "{t}");
        assert!(view_edits(&src.replace("B = 1", "B = 2")).is_none());
    }
}
