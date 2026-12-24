//! İspatlayıcının sınırından (10.000 öğe) büyük tablolar: idna_mapping'in metin tablosu, unicode-joining-type'ın blokları.
//! "no proof can be generated yet for so long a string, constant or static". Tablo yalnız kanıtlı hedefte parçalara
//! bölünür ve onu okuyan işlevin ikizi doğru parçadan okur; öbür derlemelerde her şey aynen kalır.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, proof_feature, toks};
use std::collections::HashMap;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

/// Rattle'ın `limits::MAX_PROVED_ELEMENTS`'i.
const LIMIT: usize = 10_000;
const PART: usize = 8_000;
/// `u8` uzunluklu dilim.
const OVERLAP: usize = 255;

enum Kind {
    Array(Vec<std::ops::Range<usize>>, String),
    Text(String),
}

struct Table {
    item: std::ops::Range<usize>,
    kind: Kind,
}

pub(crate) fn split_tables(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (k, (_, t)) in texts.iter_mut().enumerate() {
        let others: Vec<&str> = before.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, (_, t))| t.as_str()).collect();
        let (edits, found) = split(t, &others);
        *t = apply(t, edits);
        n += found;
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("büyük tablo parçalara bölünemedi"));
    }
    Some(Ok(format!("{n} büyük tablo yalnız kanıtlı hedefte parçalara bölündü (ispatlayıcı en çok {LIMIT} öğe alır)")))
}

/// `NAME` metinde kaç kez geçiyor (sözcük olarak).
fn count(text: &str, name: &str) -> usize {
    text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| *w == name).count()
}

fn table(item: &syn::Item) -> Option<(String, Table)> {
    let (ident, ty, value, attrs) = match item {
        syn::Item::Const(c) => (&c.ident, &*c.ty, &*c.expr, &c.attrs),
        syn::Item::Static(s) if matches!(s.mutability, syn::StaticMutability::None) => (&s.ident, &*s.ty, &*s.expr, &s.attrs),
        _ => return None,
    };
    if attrs.iter().any(|a| a.path().is_ident("cfg")) {
        return None;
    }
    let inner = if let syn::Type::Reference(r) = ty { &*r.elem } else { ty };
    let value = if let syn::Expr::Reference(r) = value { &*r.expr } else { value };
    let kind = match (inner, value) {
        (syn::Type::Array(syn::TypeArray { elem, .. }) | syn::Type::Slice(syn::TypeSlice { elem, .. }), syn::Expr::Array(a)) if a.elems.len() > LIMIT => {
            Kind::Array(a.elems.iter().map(|e| e.span().byte_range()).collect(), toks(elem))
        }
        (syn::Type::Path(p), syn::Expr::Lit(l)) if p.path.is_ident("str") => match &l.lit {
            syn::Lit::Str(s) if s.value().len() > LIMIT => Kind::Text(s.value()),
            _ => return None,
        },
        _ => return None,
    };
    let start = start_of(attrs, item.span());
    Some((ident.to_string(), Table { item: start..item.span().byte_range().end, kind }))
}

/// Bir işlevin içindeki okumalar.
struct Reads<'a> {
    text: &'a str,
    tables: &'a HashMap<String, Table>,
    /// `u8` alanından gelen yerel uzunluklar.
    short: Vec<String>,
    edits: Vec<(String, Edit)>,
}

fn plain(e: &syn::Expr) -> &syn::Expr {
    if let syn::Expr::Paren(p) = e { plain(&p.expr) } else { e }
}

impl<'ast> Visit<'ast> for Reads<'_> {
    fn visit_local(&mut self, l: &'ast syn::Local) {
        if let (syn::Pat::Ident(p), Some(i)) = (&l.pat, &l.init)
            && let syn::Expr::Cast(c) = &*i.expr
            && let syn::Expr::Field(f) = &*c.expr
            && let syn::Member::Named(m) = &f.member
        {
            let all = self.text.lines().map(|l| l.trim().trim_start_matches("pub ").replace(' ', "")).filter(|l| l.starts_with(&format!("{m}:"))).collect::<Vec<_>>();
            let u8s = all.iter().filter(|l| l.trim_end_matches(',') == format!("{m}:u8")).count();
            // Alanın tanımı; öbür `alan: değer` satırları kurucudur.
            if u8s == 1 && !all.iter().any(|l| ["u16", "u32", "u64", "usize"].iter().any(|t| l.trim_end_matches(',') == format!("{m}:{t}"))) {
                self.short.push(p.ident.to_string());
            }
        }
        visit::visit_local(self, l);
    }
    fn visit_expr_index(&mut self, x: &'ast syn::ExprIndex) {
        if let syn::Expr::Path(p) = &*x.expr
            && let Some(name) = p.path.get_ident().map(|i| i.to_string())
            && let Some(t) = self.tables.get(&name)
        {
            let r = x.span().byte_range();
            let of = |e: &syn::Expr| self.text[e.span().byte_range()].to_string();
            let low = name.to_lowercase();
            match (&t.kind, plain(&x.index)) {
                (Kind::Array(..), i) if !matches!(i, syn::Expr::Range(_)) => {
                    self.edits.push((name, (r, format!("(*__r2r_{low}({}))", of(i)))));
                }
                // `[a..(a + len)]`, `len` en çok 255.
                (Kind::Text(_), syn::Expr::Range(i)) if matches!(i.limits, syn::RangeLimits::HalfOpen(_)) => {
                    if let (Some(a), Some(b)) = (&i.start, &i.end)
                        && let syn::Expr::Binary(s) = plain(b)
                        && matches!(s.op, syn::BinOp::Add(_))
                        && toks(&s.left) == toks(&**a)
                        && matches!(&**a, syn::Expr::Path(_))
                        && self.short.contains(&toks(&s.right))
                    {
                        self.edits.push((name, (r, format!("(*__r2r_{low}({}, {}))", of(a), of(&s.right)))));
                    }
                }
                _ => {}
            }
        }
        visit::visit_expr_index(self, x);
    }
}

fn split(text: &str, others: &[&str]) -> (Vec<Edit>, usize) {
    let none = (vec![], 0);
    if text.len() < LIMIT {
        return none;
    }
    let Ok(ast) = syn::parse_file(text) else { return none };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    // Yalnız kökte duran ve başka dosyada adı geçmeyen tablolar.
    let mut tables: HashMap<String, Table> = ast.items.iter().filter_map(table).filter(|(n, _)| others.iter().all(|t| !defines_use(t, n))).collect();
    if tables.is_empty() {
        return none;
    }
    struct Fns<'a>(Vec<(&'a [syn::Attribute], proc_macro2::Span, &'a syn::Block)>);
    let mut fns = Fns(vec![]);
    for i in &items {
        match i {
            syn::Item::Fn(f) if f.sig.constness.is_none() => fns.0.push((&f.attrs, f.span(), &f.block)),
            syn::Item::Impl(i) => {
                for x in &i.items {
                    if let syn::ImplItem::Fn(f) = x
                        && f.sig.constness.is_none()
                    {
                        fns.0.push((&f.attrs, f.span(), &f.block));
                    }
                }
            }
            _ => {}
        }
    }
    let mut per_fn = vec![];
    for (attrs, span, block) in fns.0 {
        let mut r = Reads { text, tables: &tables, short: vec![], edits: vec![] };
        r.visit_block(block);
        if !r.edits.is_empty() {
            per_fn.push((start_of(attrs, span), span.byte_range().end, r.edits));
        }
    }
    // Bir kullanım bile tanınmadıysa tabloya dokunulmaz.
    let used = |n: &str| per_fn.iter().flat_map(|(_, _, e)| e).filter(|(m, _)| m == n).count();
    let bad: Vec<String> = tables.keys().filter(|n| used(n) == 0 || used(n) + 1 != count(text, n)).cloned().collect();
    for b in &bad {
        tables.remove(b);
    }
    let mut out: Vec<Edit> = vec![];
    for (from, to, edits) in per_fn {
        let mut edits: Vec<Edit> = edits.into_iter().filter(|(n, _)| tables.contains_key(n)).map(|(_, (r, s))| (r.start - from..r.end - from, s)).collect();
        if edits.is_empty() {
            continue;
        }
        edits.sort_by_key(|e| e.0.start);
        let twin = apply(&text[from..to], edits);
        out.push((from..from, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n")));
        out.push((to..to, format!("\n\n#[cfg(feature = \"{PROOF_FEATURE}\")]\n{twin}")));
    }
    let n = tables.len();
    for (name, t) in tables {
        out.push((t.item.start..t.item.start, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n")));
        out.push((t.item.end..t.item.end, parts(text, &name, &t.kind)));
    }
    (out, n)
}

/// Başka dosya bu adı tablo olarak kullanıyor mu; kendi aynı adlı tanımı varsa saymaz.
fn defines_use(text: &str, name: &str) -> bool {
    let own = text.contains(&format!("static {name}:")) || text.contains(&format!("const {name}:"));
    !own && count(text, name) > 0
}

fn parts(text: &str, name: &str, kind: &Kind) -> String {
    let low = name.to_lowercase();
    let on = format!("#[cfg(feature = \"{PROOF_FEATURE}\")]");
    let mut out = format!("\n// rust2rattle: ispatlayıcı en çok {LIMIT} öğelik sabit alır; kanıtlı hedefte tablo parça parça.");
    match kind {
        Kind::Array(elems, ty) => {
            let chunks: Vec<_> = elems.chunks(PART).collect();
            for (k, c) in chunks.iter().enumerate() {
                let body = &text[c[0].start..c[c.len() - 1].end];
                out.push_str(&format!("\n{on}\nstatic __R2R_{name}_{k}: [{ty}; {}] = [\n{body}\n];", c.len()));
            }
            out.push_str(&format!("\n{on}\nfn __r2r_{low}(i: usize) -> &'static {ty} {{\n    match i / {PART} {{\n"));
            for k in 0..chunks.len() {
                out.push_str(&format!("        {k} => &__R2R_{name}_{k}[i % {PART}],\n"));
            }
            out.push_str(&format!("        _ => panic!(\"index out of bounds: the len is {} but the index is {{}}\", i),\n    }}\n}}", elems.len()));
        }
        Kind::Text(s) => {
            let floor = |mut at: usize| {
                while !s.is_char_boundary(at) {
                    at -= 1;
                }
                at
            };
            let ceil = |at: usize| {
                let mut at = at.min(s.len());
                while !s.is_char_boundary(at) {
                    at += 1;
                }
                at
            };
            let starts: Vec<usize> = (0..s.len()).step_by(PART).map(floor).collect();
            let mut arms = String::new();
            for (k, b) in starts.iter().enumerate() {
                let end = starts.get(k + 1).map_or(s.len(), |e| ceil(e + OVERLAP));
                out.push_str(&format!(
                    "\n{on}\nstatic __R2R_{name}_{k}: &str = \"{}\";",
                    s[*b..end].chars().map(|c| if c.is_ascii_graphic() && c != '"' && c != '\\' { c.to_string() } else { format!("\\u{{{:x}}}", c as u32) }).collect::<String>()
                ));
                arms = match starts.get(k + 1) {
                    Some(next) => format!("{arms}if start < {next} {{\n        &__R2R_{name}_{k}[start - {b}..start - {b} + len]\n    }} else "),
                    None => format!("{arms}{{\n        &__R2R_{name}_{k}[start - {b}..start - {b} + len]\n    }}"),
                };
            }
            out.push_str(&format!("\n/// Parçalar {OVERLAP} bayt üst üste biner: `len` bir `u8`'den geldiğinden dilim hep tek parçaya sığar.\n{on}\nfn __r2r_{low}(start: usize, len: usize) -> &'static str {{\n    {arms}\n}}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_tables_are_split() {
        let elems = (0..17000).map(|i| (i % 7).to_string()).collect::<Vec<_>>().join(",");
        let src = format!("const T: [u8; 17000] = [{elems}];\nfn g(i: usize) -> u8 {{ T[i + 1] }}\n");
        let (e, n) = split(&src, &[]);
        let t = apply(&src, e);
        assert_eq!(n, 1);
        assert!(t.contains("static __R2R_T_2: [u8; 1000]") && t.contains("(*__r2r_t(i + 1))") && t.contains("{ T[i + 1] }"), "{}", &t[t.len() - 900..]);
        assert!(syn::parse_file(&t).is_ok());
        // Tanınmayan kullanım varsa dokunulmaz.
        assert_eq!(split(&format!("{src}fn h() -> usize {{ T.len() }}"), &[]).1, 0);
        assert_eq!(split(&src, &["fn k() { crate::T[1]; }"]).1, 0);
    }

    #[test]
    fn big_text_is_split() {
        let long = "aé".repeat(5000);
        let src = format!(
            "static S: &str = \"{long}\";\nstruct R {{\n    n: u8,\n    w: u16,\n}}\nfn f(r: &R, a: usize) -> &'static str {{ let len = r.n as usize; &S[a..(a + len)] }}\n"
        );
        let (e, n) = split(&src, &[]);
        let t = apply(&src, e);
        assert_eq!(n, 1);
        assert!(t.contains("&(*__r2r_s(a, len))") && t.contains("static __R2R_S_1"));
        assert_eq!(split(&src.replace("r.n", "r.w"), &[]).1, 0);
    }
}
