//! Crate'in kendi `macro_rules!` makrolarını port sırasında açar (küçük bir makro yorumlayıcısı).
//!
//! Rattle'a özgü kurallar (ör. `inek`: genel `Cow` impl'i) makronun ürettiği impl'leri göremez; serde'nin
//! `deref_impl! { <'a, T> Serialize for Cow<'a, T> where .. }` gibi. Burada yalnız öğe yerindeki çağrılar,
//! yalnız bir kuralın istediği çağrılar (`want`) açılır; açılan metin Rust'ta aynı anlamdadır. Desteklenen:
//! `$x:frag` (tt, ident, lifetime, literal, ve syn'in ayrıştırabildiği ty, path, expr, meta, vis, item, block,
//! pat, stmt), `$( .. ) sep? *|+|?` yinelemeleri, `$crate`. Desteklenmeyen bir şey görülürse açılmaz.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;

/// Crate dosyalarındaki üst düzey `macro_rules!` tanımları, adıyla.
pub(crate) fn crate_macros(files: &[PathBuf]) -> HashMap<String, Macro> {
    let mut macros = HashMap::new();
    for f in files {
        if let Ok(t) = fs::read_to_string(f)
            && let Ok(ast) = syn::parse_file(&t)
        {
            for item in &ast.items {
                if let syn::Item::Macro(im) = item
                    && im.mac.path.is_ident("macro_rules")
                    && let Some(id) = &im.ident
                    && let Some(mac) = parse_macro(im.mac.tokens.clone())
                {
                    macros.insert(id.to_string(), mac);
                }
            }
        }
    }
    macros
}

/// Öğe yerindeki yerel makro çağrılarından `want(belirteçler (boşluksuz), açılım)` olanları açar.
pub(crate) fn open_calls(text: &str, macros: &HashMap<String, Macro>, why: &str, want: &dyn Fn(&str, &syn::File) -> bool) -> (String, usize) {
    let Ok(ast) = syn::parse_file(text) else { return (text.to_string(), 0) };
    let mut spans: Vec<(usize, usize, String)> = vec![];
    for item in &ast.items {
        let syn::Item::Macro(im) = item else { continue };
        if im.ident.is_some() || crate::uyum::off_in_rattle(&im.attrs) {
            continue;
        }
        let Some(name) = im.mac.path.get_ident().map(|i| i.to_string()) else { continue };
        let Some(mac) = macros.get(&name) else { continue };
        let tokens = im.mac.tokens.to_string().replace(' ', "");
        let Some(exp) = mac.expand(im.mac.tokens.clone()) else { continue };
        let Ok(file) = syn::parse2::<syn::File>(exp) else { continue };
        if !want(&tokens, &file) {
            continue;
        }
        let start = im.attrs.first().map_or(im.mac.path.span().start().line, |a| a.span().start().line);
        let start = start.min(im.mac.path.span().start().line);
        let attrs: String = im.attrs.iter().map(|a| quote::ToTokens::to_token_stream(a).to_string() + " ").collect();
        let body: Vec<String> = file.items.iter().map(|i| format!("{attrs}{}", quote::ToTokens::to_token_stream(i))).collect();
        spans.push((start, im.span().end().line, format!("// rust2rattle: `{name}!` çağrısı açıldı ({why}).\n{}", body.join("\n"))));
    }
    if spans.is_empty() {
        return (text.to_string(), 0);
    }
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    spans.sort_by_key(|s| std::cmp::Reverse(s.0));
    let n = spans.len();
    for (start, end, body) in spans {
        lines.splice(start - 1..end, [body]);
    }
    (lines.join("\n") + "\n", n)
}

/// Modül tanımlayan yerel makro çağrılarını açar (serde_core'un `crate_root!()`): Rattle makronun tanımladığı
/// modülleri okumuyor; port'un diğer adımları da (modül ağacı, kabuk) ancak açılmış hâlini görür.
pub(crate) fn open_module_macros(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: std::collections::HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let macros = crate_macros(&files);
        if macros.is_empty() {
            continue;
        }
        for f in &files {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let (new, n) = open_calls(&text, &macros, "Rattle makronun tanımladığı modülleri okumuyor", &|_, file| file.items.iter().any(|i| matches!(i, syn::Item::Mod(_))));
            if n > 0 {
                fs::write(f, new).ok();
                out.push(format!("{} {}: modül tanımlayan {n} makro çağrısı açıldı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
enum Bind {
    One(Vec<TokenTree>),
    Many(Vec<Bind>),
}

#[derive(Debug)]
enum Pat {
    Tok(TokenTree),
    Group(Delimiter, Vec<Pat>),
    Var(String, String),
    Rep(Vec<Pat>, Option<TokenTree>, char),
}

pub(crate) struct Macro {
    rules: Vec<(Vec<Pat>, TokenStream)>,
}

/// `macro_rules! ad { (..) => { .. }; .. }` gövdesinden.
pub(crate) fn parse_macro(body: TokenStream) -> Option<Macro> {
    let toks: Vec<TokenTree> = body.into_iter().collect();
    let mut rules = vec![];
    let mut i = 0;
    while i < toks.len() {
        let TokenTree::Group(m) = &toks[i] else { return None };
        let (TokenTree::Punct(a), TokenTree::Punct(b)) = (toks.get(i + 1)?, toks.get(i + 2)?) else { return None };
        if a.as_char() != '=' || b.as_char() != '>' {
            return None;
        }
        let TokenTree::Group(t) = toks.get(i + 3)? else { return None };
        rules.push((parse_pat(&m.stream().into_iter().collect::<Vec<_>>())?, t.stream()));
        i += 4;
        if matches!(toks.get(i), Some(TokenTree::Punct(p)) if p.as_char() == ';') {
            i += 1;
        }
    }
    Some(Macro { rules })
}

fn parse_pat(t: &[TokenTree]) -> Option<Vec<Pat>> {
    let mut out = vec![];
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            TokenTree::Punct(p) if p.as_char() == '$' => match t.get(i + 1)? {
                TokenTree::Ident(id) if id == "crate" => {
                    out.push(Pat::Tok(t[i].clone()));
                    out.push(Pat::Tok(t[i + 1].clone()));
                    i += 2;
                }
                TokenTree::Ident(id) => {
                    let (TokenTree::Punct(c), TokenTree::Ident(frag)) = (t.get(i + 2)?, t.get(i + 3)?) else { return None };
                    if c.as_char() != ':' {
                        return None;
                    }
                    out.push(Pat::Var(id.to_string(), frag.to_string()));
                    i += 4;
                }
                TokenTree::Group(g) if g.delimiter() == Delimiter::Parenthesis => {
                    let inner = parse_pat(&g.stream().into_iter().collect::<Vec<_>>())?;
                    let mut j = i + 2;
                    let mut sep = None;
                    let op = match t.get(j)? {
                        TokenTree::Punct(p) if matches!(p.as_char(), '*' | '+' | '?') => p.as_char(),
                        other => {
                            sep = Some(other.clone());
                            j += 1;
                            match t.get(j)? {
                                TokenTree::Punct(p) if matches!(p.as_char(), '*' | '+' | '?') => p.as_char(),
                                _ => return None,
                            }
                        }
                    };
                    out.push(Pat::Rep(inner, sep, op));
                    i = j + 1;
                }
                _ => return None,
            },
            TokenTree::Group(g) => {
                out.push(Pat::Group(g.delimiter(), parse_pat(&g.stream().into_iter().collect::<Vec<_>>())?));
                i += 1;
            }
            other => {
                out.push(Pat::Tok(other.clone()));
                i += 1;
            }
        }
    }
    Some(out)
}

fn same(a: &TokenTree, b: &TokenTree) -> bool {
    match (a, b) {
        (TokenTree::Ident(x), TokenTree::Ident(y)) => x == y,
        (TokenTree::Punct(x), TokenTree::Punct(y)) => x.as_char() == y.as_char(),
        (TokenTree::Literal(x), TokenTree::Literal(y)) => x.to_string() == y.to_string(),
        _ => false,
    }
}

/// Bir parça (`frag`) için olası uzunluklar, uzundan kısaya.
fn frag_lens(frag: &str, t: &[TokenTree]) -> Vec<usize> {
    let one = |ok: bool| if ok && !t.is_empty() { vec![1] } else { vec![] };
    match frag {
        "tt" => one(true),
        "ident" => one(matches!(t.first(), Some(TokenTree::Ident(_)))),
        "literal" => one(matches!(t.first(), Some(TokenTree::Literal(_)))),
        "lifetime" => {
            if matches!((t.first(), t.get(1)), (Some(TokenTree::Punct(p)), Some(TokenTree::Ident(_))) if p.as_char() == '\'') {
                vec![2]
            } else {
                vec![]
            }
        }
        _ => {
            let mut v = vec![];
            // rustc gibi: parça okunabildiği kadar okunur. Kısa girdide kısa eşleşmeler de denenir; uzun listede
            // (hybrid-array'in 500 satırlık boy tablosu) her öğe için bütün listeyi denemek bitmez.
            if t.len() > 64 {
                return longest(frag, t).into_iter().chain((frag == "vis").then_some(0)).collect();
            }
            for n in (1..=t.len()).rev() {
                let s: TokenStream = t[..n].iter().cloned().collect();
                let ok = match frag {
                    "ty" => syn::parse2::<syn::Type>(s).is_ok(),
                    "path" => syn::parse2::<syn::Path>(s).is_ok(),
                    "expr" => syn::parse2::<syn::Expr>(s).is_ok(),
                    "meta" => syn::parse2::<syn::Meta>(s).is_ok(),
                    "vis" => syn::parse2::<syn::Visibility>(s).is_ok(),
                    "item" => syn::parse2::<syn::Item>(s).is_ok(),
                    "block" => syn::parse2::<syn::Block>(s).is_ok(),
                    "pat" | "pat_param" => syn::parse::Parser::parse2(syn::Pat::parse_single, s).is_ok(),
                    "stmt" => syn::parse2::<syn::Stmt>(s).is_ok(),
                    _ => return vec![],
                };
                if ok {
                    v.push(n);
                }
            }
            if frag == "vis" {
                v.push(0);
            }
            v
        }
    }
}

/// Parçanın dizinin başından okunabilen uzunluğu.
fn longest(frag: &str, t: &[TokenTree]) -> Option<usize> {
    use syn::parse::{ParseStream, Parser};
    fn read<T>(t: &[TokenTree], parse: impl FnOnce(ParseStream) -> syn::Result<T>) -> Option<usize> {
        let left = (|i: ParseStream| {
            parse(i)?;
            Ok(i.parse::<TokenStream>()?.into_iter().count())
        })
        .parse2(t.iter().cloned().collect())
        .ok()?;
        Some(t.len() - left).filter(|n| *n > 0)
    }
    match frag {
        "ty" => read(t, |i| i.parse::<syn::Type>()),
        "path" => read(t, |i| i.parse::<syn::Path>()),
        "expr" => read(t, |i| i.parse::<syn::Expr>()),
        "meta" => read(t, |i| i.parse::<syn::Meta>()),
        "vis" => read(t, |i| i.parse::<syn::Visibility>()),
        "item" => read(t, |i| i.parse::<syn::Item>()),
        "block" => read(t, |i| i.parse::<syn::Block>()),
        "pat" | "pat_param" => read(t, syn::Pat::parse_single),
        "stmt" => read(t, |i| i.parse::<syn::Stmt>()),
        _ => None,
    }
}

/// `pats`'ı `t`'nin tamamıyla eşler.
fn m(pats: &[Pat], t: &[TokenTree], b: &mut HashMap<String, Bind>, budget: &mut u32) -> bool {
    *budget = budget.saturating_sub(1);
    if *budget == 0 {
        return false;
    }
    let Some((p, rest)) = pats.split_first() else { return t.is_empty() };
    match p {
        Pat::Tok(tok) => !t.is_empty() && same(tok, &t[0]) && m(rest, &t[1..], b, budget),
        Pat::Group(d, inner) => match t.first() {
            Some(TokenTree::Group(g)) if g.delimiter() == *d => {
                let saved = b.clone();
                let it: Vec<TokenTree> = g.stream().into_iter().collect();
                if m(inner, &it, b, budget) && m(rest, &t[1..], b, budget) {
                    return true;
                }
                *b = saved;
                false
            }
            _ => false,
        },
        Pat::Var(name, frag) => {
            for n in frag_lens(frag, t) {
                let saved = b.clone();
                b.insert(name.clone(), Bind::One(t[..n].to_vec()));
                if m(rest, &t[n..], b, budget) {
                    return true;
                }
                *b = saved;
            }
            false
        }
        Pat::Rep(inner, sep, op) => rep(inner, sep.as_ref(), *op, rest, t, b, vec![], budget),
    }
}

#[allow(clippy::too_many_arguments)]
fn rep(inner: &[Pat], sep: Option<&TokenTree>, op: char, rest: &[Pat], t: &[TokenTree], b: &mut HashMap<String, Bind>, done: Vec<HashMap<String, Bind>>, budget: &mut u32) -> bool {
    let names = var_names(inner);
    // Bir yineleme daha (açgözlü), olmazsa burada bitir.
    if op != '?' || done.is_empty() {
        let start = if !done.is_empty() && sep.is_some() { if t.first().is_some_and(|x| same(x, sep.unwrap())) { Some(1) } else { None } } else { Some(0) };
        if let Some(s) = start {
            // Uzun listede yineleme ayraçta biter: önce en yakın ayraçlar, sonra öbür yerler.
            let near: Vec<usize> = match sep {
                Some(x) if t.len() > 64 => (s + 1..=t.len()).filter(|&e| e == t.len() || same(x, &t[e])).collect(),
                _ => vec![],
            };
            let others: Vec<usize> = (s + 1..=t.len()).rev().filter(|e| !near.contains(e)).collect();
            for end in near.into_iter().chain(others) {
                let mut one = HashMap::new();
                if m(inner, &t[s..end], &mut one, budget) {
                    let mut d = done.clone();
                    d.push(one);
                    let saved = b.clone();
                    if rep(inner, sep, op, rest, &t[end..], b, d, budget) {
                        return true;
                    }
                    *b = saved;
                }
                if *budget == 0 {
                    return false;
                }
            }
        }
    }
    if op == '+' && done.is_empty() {
        return false;
    }
    let saved = b.clone();
    for n in &names {
        b.insert(n.clone(), Bind::Many(done.iter().map(|d| d.get(n).cloned().unwrap_or(Bind::Many(vec![]))).collect()));
    }
    if m(rest, t, b, budget) {
        return true;
    }
    *b = saved;
    false
}

fn var_names(p: &[Pat]) -> Vec<String> {
    let mut v = vec![];
    for x in p {
        match x {
            Pat::Var(n, _) => v.push(n.clone()),
            Pat::Group(_, i) | Pat::Rep(i, _, _) => v.extend(var_names(i)),
            Pat::Tok(_) => {}
        }
    }
    v
}

fn transcribe(t: &[TokenTree], b: &HashMap<String, Bind>) -> Option<TokenStream> {
    let mut out: Vec<TokenTree> = vec![];
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            TokenTree::Punct(p) if p.as_char() == '$' => match t.get(i + 1)? {
                TokenTree::Ident(id) if id == "crate" => {
                    out.push(TokenTree::Ident(proc_macro2::Ident::new("crate", id.span())));
                    i += 2;
                }
                TokenTree::Ident(id) if !b.contains_key(&id.to_string()) => {
                    // Bağlı değil: iç içe bir `macro_rules!`'in kendi değişkeni; olduğu gibi kalır.
                    out.push(t[i].clone());
                    out.push(t[i + 1].clone());
                    i += 2;
                }
                TokenTree::Ident(id) => {
                    let Bind::One(v) = b.get(&id.to_string())? else { return None };
                    // Parçalar tek grup gibi davranır; ifade/tip için parantezle korunur.
                    out.extend(v.iter().cloned());
                    i += 2;
                }
                TokenTree::Group(g) if g.delimiter() == Delimiter::Parenthesis => {
                    let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                    let mut j = i + 2;
                    let mut sep = None;
                    match t.get(j)? {
                        TokenTree::Punct(p) if matches!(p.as_char(), '*' | '+' | '?') => {}
                        other => {
                            sep = Some(other.clone());
                            j += 1;
                        }
                    }
                    let names: Vec<String> = used_vars(&inner).into_iter().filter(|n| matches!(b.get(n), Some(Bind::Many(_)))).collect();
                    if names.is_empty() {
                        // İç içe makronun yinelemesi: olduğu gibi (`$` ve grup), içindeki bağlı değişkenler açılarak.
                        out.push(t[i].clone());
                        let mut ng = proc_macro2::Group::new(g.delimiter(), transcribe(&inner, b)?);
                        ng.set_span(g.span());
                        out.push(TokenTree::Group(ng));
                        i += 2;
                        continue;
                    }
                    let count = names.iter().filter_map(|n| if let Some(Bind::Many(v)) = b.get(n) { Some(v.len()) } else { None }).max()?;
                    for k in 0..count {
                        if k > 0
                            && let Some(s) = &sep
                        {
                            out.push(s.clone());
                        }
                        let mut bk = b.clone();
                        for n in &names {
                            if let Some(Bind::Many(v)) = b.get(n) {
                                bk.insert(n.clone(), v.get(k)?.clone());
                            }
                        }
                        out.extend(transcribe(&inner, &bk)?);
                    }
                    i = j + 1;
                }
                _ => return None,
            },
            TokenTree::Group(g) => {
                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                let mut ng = proc_macro2::Group::new(g.delimiter(), transcribe(&inner, b)?);
                ng.set_span(g.span());
                out.push(TokenTree::Group(ng));
                i += 1;
            }
            other => {
                out.push(other.clone());
                i += 1;
            }
        }
    }
    Some(out.into_iter().collect())
}

fn used_vars(t: &[TokenTree]) -> Vec<String> {
    let mut v = vec![];
    for (i, x) in t.iter().enumerate() {
        match x {
            TokenTree::Punct(p) if p.as_char() == '$' => {
                if let Some(TokenTree::Ident(id)) = t.get(i + 1)
                    && id != "crate"
                {
                    v.push(id.to_string());
                }
            }
            TokenTree::Group(g) => v.extend(used_vars(&g.stream().into_iter().collect::<Vec<_>>())),
            _ => {}
        }
    }
    v
}

impl Macro {
    /// Çağrının açılımı (ilk eşleşen kural).
    pub(crate) fn expand(&self, input: TokenStream) -> Option<TokenStream> {
        let t: Vec<TokenTree> = input.into_iter().collect();
        for (pat, body) in &self.rules {
            let mut b = HashMap::new();
            let mut budget = 200_000;
            if m(pat, &t, &mut b, &mut budget) {
                return transcribe(&body.clone().into_iter().collect::<Vec<_>>(), &b);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_table_opens_at_once() {
        let mac = crate_macros_of("macro_rules! sizes { ($name:ident, $($len:expr => $ty:ident),+ $(,)?) => { $(impl Size for $ty { type A = [u8; $len]; })+ mod $name {} } }");
        let rows: String = (0..600).map(|n| format!("{n} => U{n}, ")).collect();
        let t = std::time::Instant::now();
        let out = mac.expand(format!("base, {rows}").parse().unwrap()).unwrap().to_string();
        assert_eq!(out.matches("impl Size").count(), 600);
        assert!(out.contains("for U599 { type A = [u8 ; 599] ; }"), "{}", &out[out.len() - 200..]);
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    }

    fn crate_macros_of(text: &str) -> Macro {
        let ast = syn::parse_file(text).unwrap();
        let syn::Item::Macro(m) = &ast.items[0] else { panic!() };
        parse_macro(m.mac.tokens.clone()).unwrap()
    }

    #[test]
    fn serde_deref_impl() {
        let mac: syn::ItemMacro =
            syn::parse_str("macro_rules! deref_impl { ( $(#[$attr:meta])* <$($desc:tt)+ ) => { $(#[$attr])* impl <$($desc)+ { fn f(&self) { (**self).g() } } }; }").unwrap();
        let m = parse_macro(mac.mac.tokens).unwrap();
        let call: TokenStream = "#[cfg(feature = \"std\")] <'a, T> Serialize for Cow<'a, T> where T: ?Sized + Serialize + ToOwned".parse().unwrap();
        let out = m.expand(call).unwrap().to_string();
        assert!(out.replace(' ', "").starts_with("#[cfg(feature=\"std\")]impl<'a,T>Serialize for Cow<'a,T>where".replace(' ', "").as_str()), "{out}");
        let item: syn::ItemImpl = syn::parse_str(&out).unwrap();
        assert!(item.trait_.is_some());
    }

    #[test]
    fn ayiricili_yineleme() {
        let mac: syn::ItemMacro = syn::parse_str("macro_rules! m { ($($t:ty),* ; $e:expr) => { $(impl X for $t { const N: u8 = $e; })* }; }").unwrap();
        let m = parse_macro(mac.mac.tokens).unwrap();
        let out = m.expand("u8, Vec<u16> ; 1 + 2".parse().unwrap()).unwrap().to_string();
        assert_eq!(out.matches("impl X for").count(), 2, "{out}");
        assert!(out.contains("Vec < u16 >"), "{out}");
    }
}
