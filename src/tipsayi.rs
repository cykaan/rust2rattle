//! Değeri tip parametresinden hesaplanan ilişkili sabitler (typenum: `const U8: u8 = B::U8 | U::U8 << 1;`): Rattle bir
//! sabitin tip parametresine dayanmasını kabul etmez. Trait aynı değeri veren bir işlev de taşıyorsa (`U8` ↔ `to_u8()`),
//! sabitler Rattle'da kapanır ve hesap işlevin gövdesine geçer: her sayı için ayrı bir tablo gerekmez.

use crate::dilim::{Texts, items_deep, write_all};
use crate::sargi::{Fix, follow, named, start_of};
use crate::soyut::{Edit, apply, each_crate, toks};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::Visit;

const OFF: &str = "#[cfg(not(feature = \"rattle\"))]";
const ON: &str = "#[cfg(feature = \"rattle\")]";

fn function_of(constant: &str) -> String {
    format!("to_{}", constant.to_lowercase())
}

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = numbers(root);
    out.extend(users(root));
    out.extend(each_crate(root, |before: &Texts, _, attempt| {
        let methods = by_value_methods(before);
        let mut texts = before.clone();
        let mut n = 0;
        for (_, t) in &mut texts {
            let edits = bound_calls(t, &methods);
            n += edits.len();
            *t = apply(t, edits);
        }
        if n == 0 {
            return None;
        }
        Some(if attempt(&texts) {
            Ok(format!("{n} çağrıda yöntemi veren sınır açık yazıldı (`<Self as Trait<A>>::m(self, ..)`)"))
        } else {
            Err("sınırın verdiği yöntemler açık yazılamadı")
        })
    }));
    out
}

const WIDTHS: [&str; 12] = ["U8", "U16", "U32", "U64", "U128", "USIZE", "I8", "I16", "I32", "I64", "I128", "ISIZE"];

/// typenum'a dayanan crate'lerde genel sayının sabiti (`BS::USIZE`): Rattle'daki typenum'da yoktur, `BS::to_usize()` vardır.
/// Somut sayının sabiti (`U32::USIZE`) orada da durur. Bir `const fn` bunu çağıramaz: Rattle'da `const`'suz ikizi olur.
fn users(root: &Path) -> Vec<String> {
    each_crate(root, |before: &Texts, li, attempt| {
        let names = ["typenum", "hybrid_array", "crypto_common", "block_buffer", "digest"];
        let deps = crate::uyum::dependency_names(before[li].0.parent()?.parent()?);
        if before.iter().any(|(_, t)| t.contains("pub struct UInt<U, B> {")) || !names.iter().any(|n| deps.contains(*n)) {
            return None;
        }
        // `const`'u kalkanı çağıranın da `const`'u kalkar.
        let mut plain = HashSet::new();
        loop {
            let n = plain.len();
            for (_, t) in before {
                const_fns(t, &mut plain);
            }
            if plain.len() == n {
                break;
            }
        }
        let mut texts = before.clone();
        let mut n = 0;
        for (_, t) in &mut texts {
            let edits = user_edits(t, &plain);
            n += edits.len();
            *t = apply(t, edits);
        }
        if n == 0 {
            return None;
        }
        Some(if attempt(&texts) {
            Ok("tip düzeyindeki sayının değeri sabitten değil işlevden (`N::USIZE` → `N::to_usize()`)".into())
        } else {
            Err("tip düzeyindeki sayıların değeri işleve çevrilemedi")
        })
    })
}

/// `N::USIZE`'ların yeri ve yenisi; dizi boyunda (`[T; N::USIZE]`) ve somut sayıda (`U32::USIZE`, `$n::USIZE`) dokunulmaz.
fn values(tokens: proc_macro2::TokenStream, out: &mut Vec<Edit>) {
    use proc_macro2::{Delimiter, TokenTree};
    let t: Vec<TokenTree> = tokens.into_iter().collect();
    let punct = |i: usize, c: char| matches!(t.get(i), Some(TokenTree::Punct(p)) if p.as_char() == c);
    for (i, x) in t.iter().enumerate() {
        match x {
            TokenTree::Group(g) => {
                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                let semi = inner.iter().position(|x| matches!(x, TokenTree::Punct(p) if p.as_char() == ';'));
                match semi {
                    Some(at) if g.delimiter() == Delimiter::Bracket => values(inner[..at].iter().cloned().collect(), out),
                    _ => values(g.stream(), out),
                }
            }
            TokenTree::Ident(w) if i >= 3 && punct(i - 1, ':') && punct(i - 2, ':') && WIDTHS.iter().any(|n| w == n) => {
                let concrete = match &t[i - 3] {
                    TokenTree::Ident(b) => {
                        let b = b.to_string();
                        i >= 4 && punct(i - 4, '$') || b.strip_prefix(['U', 'P', 'N']).is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
                    }
                    TokenTree::Punct(p) => p.as_char() != '>',
                    _ => true,
                };
                if !concrete && !matches!(t.get(i + 1), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis) {
                    out.push((w.span().byte_range(), format!("{}()", function_of(&w.to_string()))));
                }
            }
            _ => {}
        }
    }
}

fn value_edits(text: &str) -> Vec<Edit> {
    let mut out = vec![];
    if let Ok(t) = text.parse() {
        values(t, &mut out);
    }
    out
}

struct Fns<'a>(Vec<(&'a [syn::Attribute], &'a syn::Signature, std::ops::Range<usize>)>);
impl<'ast> Visit<'ast> for Fns<'ast> {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.0.push((&f.attrs, &f.sig, f.span().byte_range()));
    }
    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        self.0.push((&f.attrs, &f.sig, f.span().byte_range()));
    }
}

/// Rattle'da `const` kalamayacak işlevlerin adları.
fn const_fns(text: &str, plain: &mut HashSet<String>) {
    let Ok(ast) = syn::parse_file(text) else { return };
    let mut v = Fns(vec![]);
    v.visit_file(&ast);
    for (attrs, sig, r) in v.0 {
        let body = &text[r];
        let calls = |n: &String| body.contains(&format!(".{n}(")) || body.contains(&format!("::{n}("));
        if sig.constness.is_some() && !crate::uyum::off_in_rattle(attrs) && (!value_edits(body).is_empty() || plain.iter().any(calls)) {
            plain.insert(sig.ident.to_string());
        }
    }
}

fn user_edits(text: &str, plain: &HashSet<String>) -> Vec<Edit> {
    let mut out = value_edits(text);
    let Ok(ast) = syn::parse_file(text) else { return out };
    let mut v = Fns(vec![]);
    v.visit_file(&ast);
    for (attrs, sig, r) in v.0 {
        // Yalnız Rust'ta duran işlev (`const`'suz ikizi zaten var) olduğu gibi kalır.
        if crate::uyum::off_in_rattle(attrs) {
            out.retain(|(x, _)| x.start < r.start || x.end > r.end);
            continue;
        }
        let Some(c) = sig.constness.filter(|_| plain.contains(&sig.ident.to_string())) else { continue };
        let at = attrs.first().map_or(r.start, |_| start_of(attrs, sig.span())).min(r.start);
        let word = c.span().byte_range();
        let word = word.start..word.end + 1;
        if attrs.iter().any(|a| toks(a).replace(' ', "") == ON.replace(' ', "")) {
            out.push((word, String::new()));
            continue;
        }
        // Rust'ta aynen kalır.
        let (inside, rest): (Vec<Edit>, Vec<Edit>) = out.into_iter().partition(|(x, _)| x.start >= r.start && x.end <= r.end);
        out = rest;
        let moved = inside.into_iter().chain([(word, String::new())]).map(|(x, n)| (x.start - at..x.end - at, n)).collect();
        let twin = apply(&text[at..r.end], moved);
        out.push((at..at, format!("{OFF}\n    ")));
        out.push((r.end..r.end, format!("\n\n    {ON}\n    {twin}")));
    }
    out
}

/// Testlerdeki çok derin sayı tipleri (`U2147483648` 32 kat iç içe `UInt`) yalnız kanıtlı test hedefinde kapanır: kanıtın
/// boyu iç içelikle hızla büyür (16 kat bir satır 5 dakika, 32 kat 30 GB'ı aştı). Kanıtsız Rattle testlerinde dururlar.
pub(crate) fn deep_in_tests(root: &Path) -> Vec<String> {
    each_crate(root, |before: &Texts, li, attempt| {
        before.iter().any(|(_, t)| t.contains("pub struct UInt<U, B> {")).then_some(())?;
        let mut texts = before.clone();
        let mut n = 0;
        for (_, t) in &mut texts {
            let edits = deep_statements(t);
            n += edits.len();
            *t = apply(t, edits);
        }
        if n == 0 {
            return None;
        }
        crate::soyut::proof_feature(before, li)?;
        Some(if attempt(&texts) {
            Ok(format!("testlerde {n} satır (12 bitten derin sayı tipi) kanıtlı test hedefinde kapalı"))
        } else {
            Err("derin sayı tipli test satırları kapatılamadı")
        })
    })
}

fn deep_statements(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl<'ast> Visit<'ast> for V {
        fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
            if !f.attrs.iter().any(|a| a.path().is_ident("test")) {
                return;
            }
            for s in &f.block.stmts {
                let t = toks(s);
                let deep = |w: &str| w.strip_prefix(['U', 'P', 'N']).and_then(|n| n.parse::<u128>().ok()).is_some_and(|n| n >= 1 << 12);
                if matches!(s, syn::Stmt::Macro(_) | syn::Stmt::Expr(_, Some(_))) && !t.contains("cfg") && crate::soyut::words(&t).any(deep) {
                    let at = s.span().byte_range().start;
                    self.0.push((at..at, format!("#[cfg(not(feature = \"{}\"))]\n        ", crate::soyut::PROOF_FEATURE)));
                }
            }
        }
    }
    let mut v = V(vec![]);
    if let Ok(ast) = syn::parse_file(text) {
        v.visit_file(&ast);
    }
    v.0
}

/// Crate'in genel trait'lerinin `self`'i değerle alan yöntemleri: (trait, yöntem).
fn by_value_methods(texts: &Texts) -> HashSet<(String, String)> {
    let mut out = HashSet::new();
    for (_, t) in texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for i in items {
            let syn::Item::Trait(tr) = i else { continue };
            if tr.generics.type_params().next().is_none() {
                continue;
            }
            for x in &tr.items {
                if let syn::TraitItem::Fn(f) = x
                    && matches!(f.sig.inputs.first(), Some(syn::FnArg::Receiver(r)) if r.reference.is_none() && r.colon_token.is_none())
                {
                    out.insert((tr.ident.to_string(), f.sig.ident.to_string()));
                }
            }
        }
    }
    out
}

/// `where UInt<U, B>: PrivateMin<Ur, C>` olan impl'de `self.private_min(rhs)`: Rattle `Ur`'yi sınırdan çıkaramıyor.
fn bound_calls(text: &str, methods: &HashSet<(String, String)>) -> Vec<Edit> {
    struct V<'a>(&'a str, &'a [(String, String)], Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            if toks(&m.receiver) == "self"
                && m.turbofish.is_none()
                && let [(_, bound)] = self.1.iter().filter(|(n, _)| m.method == n).collect::<Vec<_>>()[..]
            {
                let args = if m.args.is_empty() { String::new() } else { format!(", {}", &self.0[m.args.span().byte_range()]) };
                self.2.push((m.span().byte_range(), format!("{bound}::{}(self{args})", m.method)));
            } else {
                syn::visit::visit_expr_method_call(self, m);
            }
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        let own = toks(&im.self_ty);
        let mut given = vec![];
        for w in im.generics.where_clause.iter().flat_map(|w| &w.predicates) {
            let syn::WherePredicate::Type(t) = w else { continue };
            if toks(&t.bounded_ty) != own {
                continue;
            }
            for b in &t.bounds {
                let syn::TypeParamBound::Trait(b) = b else { continue };
                let Some(last) = b.path.segments.last() else { continue };
                if matches!(last.arguments, syn::PathArguments::AngleBracketed(_)) {
                    let bound = format!("<{} as {}>", &text[im.self_ty.span().byte_range()], &text[b.path.span().byte_range()]);
                    given.extend(methods.iter().filter(|(t, _)| last.ident == t).map(|(_, m)| (m.clone(), bound.clone())));
                }
            }
        }
        if !given.is_empty() {
            let mut v = V(text, &given, vec![]);
            v.visit_item_impl(im);
            out.extend(v.2);
        }
    }
    out
}

fn numbers(root: &Path) -> Vec<String> {
    each_crate(root, |before: &Texts, li, attempt| {
        let traits = paired_traits(before);
        if traits.is_empty() {
            return None;
        }
        let names: HashSet<String> = traits.values().flatten().cloned().collect();
        let mut texts = before.clone();
        for (_, t) in &mut texts {
            let edits = edits(t, &traits, &names);
            *t = apply(t, edits);
        }
        // Adı olan somut sayıların `USIZE`'ı durur: dizi boyu olarak yazılır (`[u8; U32::USIZE]`).
        let mut named: Vec<u64> = vec![];
        for (_, t) in before {
            named.extend(t.lines().filter_map(|l| l.trim().strip_prefix("pub type U")?.split_once([' ', '='])?.0.parse::<u64>().ok()));
        }
        named.sort_unstable();
        named.dedup();
        if !named.is_empty() && before.iter().any(|(_, t)| t.contains("pub struct UInt<U, B> {")) {
            let rows: String = named.iter().map(|n| format!("    U{n} = {n};\n")).collect();
            texts[li].1 += &format!(
                "\n/// rust2rattle: somut sayıların sabitleri; genel sayınınki `to_usize()`.\n{ON}\nmod concrete {{\n    macro_rules! named {{\n        ($($name:ident = $value:literal;)*) => {{ $(impl crate::consts::$name {{\n            /// Sayının değeri.\n            pub const USIZE: usize = $value;\n        }})* }};\n    }}\n    named! {{\n{rows}    }}\n}}\n"
            );
        }
        // Başka yerlerdeki `T::USIZE`: yerlerini rustc söyler.
        crate::kapat::ensure_rattle_feature(&before[li].0.parent()?.parent()?.join("Cargo.toml"));
        write_all(&texts);
        let dir = before[li].0.parent()?.parent()?;
        follow(dir, &|m| gone_constant(dir, m, &names));
        for (f, t) in &mut texts {
            *t = std::fs::read_to_string(f).ok()?;
        }
        Some(if attempt(&texts) {
            Ok(format!("{} sabit Rattle'da yok, aynı değeri veren işlevleri var (`T::USIZE` → `T::to_usize()`)", names.len()))
        } else {
            Err("tipten hesaplanan sabitler işleve çevrilemedi")
        })
    })
}

/// Her sabitinin aynı tipte bir `to_…()` işlevi olan ve genel bir impl'i bulunan trait'ler → sabitleri.
fn paired_traits(texts: &Texts) -> HashMap<String, Vec<String>> {
    let (mut found, mut generic) = (HashMap::new(), HashSet::new());
    for (_, t) in texts {
        if t.contains(&format!("{OFF} // sabit yerine")) {
            return HashMap::new();
        }
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for i in items {
            match i {
                syn::Item::Trait(tr) => {
                    let returns = |name: &str| {
                        tr.items.iter().find_map(|x| match x {
                            syn::TraitItem::Fn(f) if f.sig.ident == name && f.sig.inputs.is_empty() => match &f.sig.output {
                                syn::ReturnType::Type(_, ty) => Some(toks(ty)),
                                syn::ReturnType::Default => None,
                            },
                            _ => None,
                        })
                    };
                    let consts: Vec<_> = tr.items.iter().filter_map(|x| if let syn::TraitItem::Const(c) = x { Some(c) } else { None }).collect();
                    if !consts.is_empty() && consts.iter().all(|c| c.default.is_none() && returns(&function_of(&c.ident.to_string())) == Some(toks(&c.ty))) {
                        found.insert(tr.ident.to_string(), consts.iter().map(|c| c.ident.to_string()).collect());
                    }
                }
                syn::Item::Impl(im) if im.items.iter().any(|x| matches!(x, syn::ImplItem::Const(_))) => {
                    if let (Some(t), true) = (trait_name(im), im.generics.type_params().next().is_some()) {
                        generic.insert(t);
                    }
                }
                _ => {}
            }
        }
    }
    found.retain(|t, _| generic.contains(t));
    found
}

fn trait_name(im: &syn::ItemImpl) -> Option<String> {
    im.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string())
}

fn edits(text: &str, traits: &HashMap<String, Vec<String>>, names: &HashSet<String>) -> Vec<Edit> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut out = vec![];
    let mut close = |attrs: &[syn::Attribute], span: proc_macro2::Span| {
        let at = start_of(attrs, span);
        out.push((at..at, format!("{OFF} // sabit yerine `to_…()`\n    ")));
    };
    let mut copies = vec![];
    for i in items {
        match i {
            syn::Item::Trait(tr) if traits.contains_key(&tr.ident.to_string()) => {
                for x in &tr.items {
                    if let syn::TraitItem::Const(c) = x {
                        close(&c.attrs, c.span());
                    }
                }
            }
            syn::Item::Impl(im) if trait_name(im).is_some_and(|t| traits.contains_key(&t)) => {
                // `U: Unsigned` olan parametreler; `B: Bit`'in sabitleri durur.
                let mut bounded: HashSet<String> = HashSet::from(["Self".to_string()]);
                let mut bound = |name: String, b: String| {
                    if crate::soyut::words(&b).any(|w| traits.contains_key(w)) {
                        bounded.insert(name);
                    }
                };
                im.generics.type_params().for_each(|p| bound(p.ident.to_string(), toks(&p.bounds)));
                for w in im.generics.where_clause.iter().flat_map(|w| &w.predicates) {
                    if let syn::WherePredicate::Type(t) = w {
                        bound(toks(&t.bounded_ty), toks(&t.bounds));
                    }
                }
                let consts: HashMap<String, &syn::Expr> =
                    im.items.iter().filter_map(|x| if let syn::ImplItem::Const(c) = x { Some((c.ident.to_string(), &c.expr)) } else { None }).collect();
                for x in &im.items {
                    match x {
                        syn::ImplItem::Const(c) => close(&c.attrs, c.span()),
                        syn::ImplItem::Fn(f) => {
                            let own = consts.iter().find(|(c, _)| f.sig.ident == function_of(c) && toks(&f.block).replace(' ', "") == format!("{{Self::{c}}}"));
                            let at = start_of(&f.attrs, f.span());
                            let whole = &text[at..f.span().byte_range().end];
                            let new = if let Some((_, e)) = own {
                                let b = f.block.span().byte_range();
                                format!("{}{{\n        {}\n    }}", &text[at..b.start], with_functions(text, e, &bounded, names))
                            } else {
                                let e = syn::Expr::Block(syn::ExprBlock { attrs: vec![], label: None, block: f.block.clone() });
                                let b = f.block.span().byte_range();
                                format!("{}{}", &text[at..b.start], with_functions(text, &e, &bounded, names))
                            };
                            if new != whole {
                                copies.push((at, f.span().byte_range().end, new));
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    for (at, end, new) in copies {
        out.push((at..at, format!("{OFF}\n    ")));
        out.push((end..end, format!("\n    {ON}\n    {new}")));
    }
    out
}

/// İfadenin metni, `P::C` yerine `P::to_c()` ile.
fn with_functions(text: &str, e: &syn::Expr, bounded: &HashSet<String>, names: &HashSet<String>) -> String {
    struct V<'a>(&'a HashSet<String>, &'a HashSet<String>, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
            let s: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
            if let ([t, c], None) = (&s[..], &p.qself)
                && self.0.contains(t)
                && self.1.contains(c)
            {
                self.2.push((p.path.segments[1].span().byte_range(), format!("{}()", function_of(c))));
            }
        }
    }
    let mut v = V(bounded, names, vec![]);
    v.visit_expr(e);
    let r = e.span().byte_range();
    apply(&text[r.clone()], v.2.into_iter().map(|(x, n)| (x.start - r.start..x.end - r.start, n)).collect())
}

fn gone_constant(dir: &Path, m: &serde_json::Value, names: &HashSet<String>) -> Option<Fix> {
    if !matches!(m["code"]["code"].as_str()?, "E0599" | "E0576") {
        return None;
    }
    let s = m["spans"].as_array()?.iter().find(|s| s["is_primary"] == true)?;
    let file = named(dir, s["file_name"].as_str()?)?;
    let (a, b) = (s["byte_start"].as_u64()? as usize, s["byte_end"].as_u64()? as usize);
    let word = std::fs::read_to_string(&file).ok()?.get(a..b)?.to_string();
    names.contains(&word).then(|| (file, (a, b), format!("{}()", function_of(&word))))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUMBERS: &str = "pub trait Bit { const U8: u8; fn to_u8() -> u8; }
impl Bit for B1 { const U8: u8 = 1; fn to_u8() -> u8 { 1 } }
pub trait Unsigned { const U8: u8; fn to_u8() -> u8; }
impl<U: Unsigned, B: Bit> Unsigned for UInt<U, B> {
    const U8: u8 = B::U8 | U::U8 << 1;
    #[inline]
    fn to_u8() -> u8 {
        Self::U8
    }
}
";

    #[test]
    fn the_sum_moves_into_the_function() {
        let texts = vec![("a.rs".into(), NUMBERS.to_string())];
        let traits = paired_traits(&texts);
        // `Bit`'in genel impl'i yok: sabitleri kalır.
        assert_eq!(traits, HashMap::from([("Unsigned".to_string(), vec!["U8".to_string()])]));
        let t = apply(NUMBERS, edits(NUMBERS, &traits, &HashSet::from(["U8".to_string()])));
        assert!(t.contains("#[cfg(feature = \"rattle\")]\n    #[inline]\n    fn to_u8() -> u8 {\n        B::U8 | U::to_u8() << 1\n    }"), "{t}");
        assert_eq!(t.matches(OFF).count(), 3, "{t}");
        assert!(paired_traits(&vec![("a.rs".into(), t)]).is_empty());
    }

    #[test]
    fn generic_values_come_from_functions() {
        let t = "impl<N: Unsigned> A<N> {
    /// Uzunluk.
    pub const fn len(&self) -> usize { N::USIZE }
    pub const fn twice(&self) -> usize { self.len() * 2 }
    fn plain(&self) -> usize { let _ = [0; sizes::U4::USIZE]; let _: [u8; U8::USIZE] = [0; M::USIZE]; Quot::<N, M>::USIZE + Self::BlockSize::U64 as usize }
}";
        let mut plain = HashSet::new();
        const_fns(t, &mut plain);
        const_fns(t, &mut plain);
        assert_eq!(plain, HashSet::from(["len".to_string(), "twice".to_string()]));
        let new = apply(t, user_edits(t, &plain));
        assert!(new.contains("pub const fn len(&self) -> usize { N::USIZE }"), "{new}");
        assert!(new.contains("#[cfg(feature = \"rattle\")]\n    /// Uzunluk.\n    pub fn len(&self) -> usize { N::to_usize() }"), "{new}");
        assert!(new.contains("pub fn twice(&self) -> usize { self.len() * 2 }"), "{new}");
        assert!(new.contains("let _ = [0; sizes::U4::USIZE]; let _: [u8; U8::USIZE] = [0; M::USIZE]; Quot::<N, M>::to_usize() + Self::BlockSize::to_u64() as usize"), "{new}");
        syn::parse_file(&new).unwrap();
        assert!(value_edits("macro_rules! m { ($n:ident) => { [0u8; sizes::$n::USIZE]; sizes::$n::USIZE } }").is_empty());
    }

    #[test]
    fn only_deep_numbers_leave_the_proved_tests() {
        let t = "#[test] fn a() { assert_eq!(N128::to_i8(), 1); assert_eq!(N32768::to_i16(), 1); f::<U2147483648>(\"1\"); let u = U4096::new(); } fn b() { f::<U4096>(); }";
        let new = apply(t, deep_statements(t));
        assert_eq!(new.matches("r2r_kanit").count(), 2, "{new}");
        assert!(deep_statements(&new).is_empty());
    }

    #[test]
    fn a_method_from_a_bound_names_the_bound() {
        let t = "trait PM<R, C> { fn pm(self, r: R) -> R; fn by_ref(&self); }
impl<U, R> Min<R> for UInt<U> where UInt<U>: Cmp<R> + PM<R, C<U, R>>, { fn min(self, r: R) -> R { self.by_ref(); self.pm(r) } }
impl<U, R> Max<R> for UInt<U> { fn max(self, r: R) -> R { self.pm(r) } }";
        let new = apply(t, bound_calls(t, &by_value_methods(&vec![("a.rs".into(), t.to_string())])));
        assert_eq!(new, t.replacen("self.pm(r)", "<UInt<U> as PM<R, C<U, R>>>::pm(self, r)", 1));
    }
}
