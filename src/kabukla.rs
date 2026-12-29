//! Kabukçu (`rust2rattle kabukla`): dış kütüphanelere doğrudan dokunan kodu her dosyanın yanındaki
//! `<ad>_kabuk.rs` dosyasına taşır; geri kalanı düz Rust kalır. Yalnız dolaylı bağımlı olanlar
//! (dışa bağlı bir fonksiyonu çağıranlar) taşınmaz: çağırdıkları kabuğa geçince kendiliğinden
//! taşınabilir olurlar.
//!
//! Taşınan öğe kendi metniyle (yorumları, öznitelikleri) kesilir; erişilebilsin diye görünürlüğü
//! `pub(super)` yapılır (yalnız eski modülü görsün; özel tiplerle birlikte uyarısız). Kabuk alt modüldür (`use super::*`), dosya da `pub use kabuk::*` ile
//! onu geri alır; böylece iki taraf birbirini eskisi gibi görür.

use super::*;
use proc_macro2::{LineColumn, TokenStream, TokenTree};
use quote::ToTokens;
use syn::punctuated::Punctuated;

/// Öznitelikler: dilin kendi öznitelikleri dışındaki her şey (`#[wasm_bindgen]` gibi) dış bağımlılıktır.
pub(crate) const BUILTIN_ATTRS: &[&str] = &[
    "doc",
    "cfg",
    "cfg_attr",
    "test",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "inline",
    "must_use",
    "repr",
    "path",
    "macro_export",
    "macro_use",
    "automatically_derived",
    "non_exhaustive",
    "track_caller",
    "cold",
    "deprecated",
    "rustfmt",
    "clippy",
    "ignore",
    "should_panic",
    "no_mangle",
    "export_name",
    "link",
    "derive",
];
pub(crate) const STD_DERIVES: &[&str] = &["Debug", "Clone", "Copy", "PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Default"];

pub(crate) fn attr_reasons(ctx: &CrateCtx, imports: &HashMap<String, Vec<String>>, globs: &[String], attrs: &[syn::Attribute]) -> BTreeSet<String> {
    let mut b = BodyVisitor::new(ctx, imports, globs, None);
    let segs = |p: &syn::Path| p.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>();
    for a in attrs {
        let p = a.path();
        if p.is_ident("derive") {
            if let Ok(list) = a.parse_args_with(Punctuated::<syn::Path, syn::Token![,]>::parse_terminated) {
                for d in list.iter().filter(|d| !(d.segments.len() == 1 && STD_DERIVES.contains(&d.segments[0].ident.to_string().as_str()))) {
                    b.check(segs(d));
                }
            }
        } else if !(p.segments.len() == 1 && BUILTIN_ATTRS.contains(&p.segments[0].ident.to_string().as_str())) {
            b.check(segs(p));
        }
    }
    b.reasons
}

pub(crate) fn fn_reasons(
    ctx: &CrateCtx,
    imports: &HashMap<String, Vec<String>>,
    globs: &[String],
    impl_ty: Option<String>,
    attrs: &[syn::Attribute],
    sig: &syn::Signature,
    body: &syn::Block,
) -> BTreeSet<String> {
    let mut b = BodyVisitor::new(ctx, imports, globs, impl_ty);
    // `unsafe` kabuk nedeni değil: Rattle onu derler (kanıtlı derlemede ham işaretçi elle kanıt ister;
    // `check` bunu not olarak söyler).
    b.visit_signature(sig);
    b.visit_block(body);
    b.reasons.extend(attr_reasons(ctx, imports, globs, attrs));
    b.reasons
}

/// Kaynak metin: satır/sütun → bayt.
pub(crate) struct Text<'a> {
    pub(crate) s: &'a str,
    starts: Vec<usize>,
}

impl<'a> Text<'a> {
    pub(crate) fn new(s: &'a str) -> Self {
        Text { s, starts: std::iter::once(0).chain(s.match_indices('\n').map(|(i, _)| i + 1)).collect() }
    }
    pub(crate) fn at(&self, lc: LineColumn) -> usize {
        let ls = self.starts[lc.line - 1];
        self.s[ls..].char_indices().nth(lc.column).map_or(self.s.len(), |(i, _)| ls + i)
    }
    /// Öğenin kapladığı yer: hemen üstündeki `//` yorumları ve satır sonu dahil.
    pub(crate) fn extent(&self, ts: TokenStream) -> (usize, usize) {
        let toks: Vec<TokenTree> = ts.into_iter().collect();
        let mut start = self.at(toks[0].span().start());
        let mut end = self.at(toks[toks.len() - 1].span().end());
        let mut ls = self.s[..start].rfind('\n').map_or(0, |i| i + 1);
        if self.s[ls..start].trim().is_empty() {
            start = ls;
            while ls > 0 {
                let prev = self.s[..ls - 1].rfind('\n').map_or(0, |i| i + 1);
                let line = self.s[prev..ls - 1].trim();
                if line.starts_with("//") && !line.starts_with("///") && !line.starts_with("//!") {
                    start = prev;
                    ls = prev;
                } else {
                    break;
                }
            }
        }
        let eol = self.s[end..].find('\n').map_or(self.s.len(), |i| end + i + 1);
        if self.s[end..eol].trim().is_empty() {
            end = eol;
        }
        (start, end)
    }
    /// Özniteliklerden sonraki ilk belirtecin yeri; görünürlüğü yoksa `pub(super) ` buraya girer.
    fn vis_at(&self, ts: TokenStream) -> Option<usize> {
        match after_attrs(ts)? {
            TokenTree::Ident(i) if i == "pub" => None,
            t => Some(self.at(t.span().start())),
        }
    }
    /// `s..e` aralığının metni, `ins` yerlerine `pub(super) ` eklenmiş olarak.
    fn piece(&self, s: usize, e: usize, mut ins: Vec<usize>) -> String {
        ins.sort();
        let (mut out, mut at) = (String::new(), s);
        for i in ins.into_iter().filter(|i| (s..e).contains(i)) {
            out.push_str(&self.s[at..i]);
            out.push_str(RAISED);
            at = i;
        }
        out.push_str(&self.s[at..e]);
        out
    }
}

/// Makro gövdesinde görünürlüksüz tanımlanan adlar: öğeler (`fn f`, `struct S` …) ve
/// `struct`/`union` bloklarındaki alanlar (`ad: Tip`). İkinci değer: alan mı.
fn private_defs(ts: TokenStream) -> Vec<(String, bool)> {
    const KW: &[&str] = &["fn", "struct", "enum", "union", "type", "const", "static", "trait", "mod"];
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    let mut out = Vec::new();
    for (i, tt) in toks.iter().enumerate() {
        match tt {
            TokenTree::Ident(kw) if KW.contains(&kw.to_string().as_str()) => {
                let Some(TokenTree::Ident(name)) = toks.get(i + 1) else {
                    continue;
                };
                // Önce `pub`, `pub(..)` ya da `unsafe`/`const`/`extern` + `pub` olabilir.
                let public = toks[..i].iter().rev().take(4).any(|x| x.to_string() == "pub");
                if !public && name != "_" {
                    out.push((name.to_string(), false));
                }
                // Adsız alanlar: `struct Ad(T, pub U)`; biri gizliyse dosyanın `Ad(..)` kurması kırılır.
                if kw == "struct"
                    && let Some(TokenTree::Group(g)) = toks[i + 2..].iter().find(|x| matches!(x, TokenTree::Group(_)))
                    && g.delimiter() == proc_macro2::Delimiter::Parenthesis
                {
                    let f: Vec<TokenTree> = g.stream().into_iter().collect();
                    let mut starts = vec![0];
                    let mut depth = 0i32;
                    for (j, x) in f.iter().enumerate() {
                        if let TokenTree::Punct(p) = x {
                            match p.as_char() {
                                '<' => depth += 1,
                                '>' => depth -= 1,
                                ',' if depth == 0 => starts.push(j + 1),
                                _ => {}
                            }
                        }
                    }
                    let private = starts.iter().any(|&j| {
                        let mut k = j;
                        while matches!(f.get(k), Some(TokenTree::Punct(p)) if p.as_char() == '#') {
                            k += 2; // `#[...]`
                        }
                        f.get(k).is_some_and(|x| x.to_string() != "pub")
                    });
                    if private {
                        out.push((format!("{name}("), false));
                    }
                }
                // Alanlar: `struct|union Ad { a: T, pub b: U }`.
                if ["struct", "union"].contains(&kw.to_string().as_str())
                    && let Some(TokenTree::Group(g)) = toks[i + 2..].iter().find(|x| matches!(x, TokenTree::Group(_)))
                    && g.delimiter() == proc_macro2::Delimiter::Brace
                {
                    let f: Vec<TokenTree> = g.stream().into_iter().collect();
                    for (j, x) in f.iter().enumerate() {
                        let TokenTree::Ident(id) = x else { continue };
                        let colon = matches!(f.get(j + 1), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == proc_macro2::Spacing::Alone);
                        let after_comma_or_start = j == 0
                            || matches!(&f[j - 1], TokenTree::Punct(p) if p.as_char() == ',')
                            || matches!(&f[j - 1], TokenTree::Group(g) if g.delimiter() == proc_macro2::Delimiter::Bracket);
                        if colon && after_comma_or_start {
                            out.push((id.to_string(), true));
                        }
                    }
                }
            }
            TokenTree::Group(g) => out.extend(private_defs(g.stream())),
            _ => {}
        }
    }
    out
}

/// `text`'te `name` geçiyor mu: alan ise `.name`, değilse tam sözcük olarak.
fn mentions(text: &str, name: &str, field: bool) -> bool {
    let b = text.as_bytes();
    text.match_indices(name).any(|(i, _)| {
        let end = i + name.len();
        let before_ok = if field { i > 0 && b[i - 1] == b'.' } else { i == 0 || !ident_byte(b[i - 1]) };
        before_ok && (name.ends_with('(') || end == b.len() || !ident_byte(b[end]))
    })
}

/// Dalları düz öğe olan makrolar: içlerindeki öğelerin görünürlüğü de yükseltilir. Başka makroların
/// dilbilgisi `pub` kabul etmeyebilir (rand_chacha, tracing), onlara dokunulmaz.
const ITEM_MACROS: &[&str] = &["cfg_if", "cfg_select", "cfg_match"];

/// Görünürlüğü olmayan alanların görünürlük eklenecek yerleri.
fn inherited_fields(t: &Text<'_>, fields: &syn::Fields) -> Vec<usize> {
    fields.iter().filter(|f| matches!(f.vis, syn::Visibility::Inherited)).filter_map(|f| t.vis_at(f.to_token_stream())).collect()
}

/// Makro gövdesindeki `{ ... }` bloklarında öğe olarak okunabilenlerin (`cfg_if!` dalları) görünürlüğü
/// eklenecek yerleri. `impl`, `use` ve makrolar atlanır; iç içe `cfg_if!` de taranır.
fn item_positions(t: &Text<'_>, ts: TokenStream, out: &mut Vec<usize>) {
    for tt in ts {
        let TokenTree::Group(g) = tt else { continue };
        if g.delimiter() != proc_macro2::Delimiter::Brace {
            continue;
        }
        let Ok(f) = syn::parse2::<syn::File>(g.stream()) else {
            continue;
        };
        for it in &f.items {
            match it {
                syn::Item::Impl(_) | syn::Item::Use(_) | syn::Item::ExternCrate(_) => {}
                syn::Item::Macro(m) if m.mac.path.segments.last().is_some_and(|x| ITEM_MACROS.contains(&x.ident.to_string().as_str())) => {
                    item_positions(t, m.mac.tokens.clone(), out)
                }
                syn::Item::Macro(_) => {}
                _ => out.extend(t.vis_at(it.to_token_stream())),
            }
        }
    }
}

/// Kabuğa taşınırken eklenen görünürlüğün geçici yazımı: `shift` onu kaydırmasın diye.
const RAISED: &str = "pub(kabuk_ust) ";

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// `word::` ile başlayan her yol başını (öncesinde `:` ya da ad harfi olmayan) `with::` yapar.
pub(crate) fn replace_path_head(text: &str, word: &str, with: &str) -> String {
    let pat = format!("{word}::");
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (i, _) in text.match_indices(&pat) {
        if i > 0 && (ident_byte(b[i - 1]) || b[i - 1] == b':') {
            continue;
        }
        out.push_str(&text[last..i]);
        out.push_str(with);
        out.push_str("::");
        last = i + pat.len();
    }
    out.push_str(&text[last..]);
    out
}

/// Taşınan kod bir alt modüle (`kabuk`) girer: "bir üst" anlamındaki her yazım bir basamak kayar.
/// `super::x` → `super::super::x`, `self::x` → `super::x`, `pub(super)` → `pub(in super::super)`,
/// `pub(self)` → `pub(super)`. Yoksa `pub(super)` öğe yalnız eski modülü görür, eski modülün üstü onu
/// kaybeder (rustls, rustix).
fn shift(text: &str) -> String {
    let t = replace_path_head(text, "super", "super::super");
    let t = replace_path_head(&t, "self", "super");
    t.replace("pub(super)", "pub(in super::super)").replace("pub(self)", "pub(super)").replace("pub(in self)", "pub(super)")
}

/// Kabuk `#[path]` ile yüklenir; içindeki `mod ad;` artık eski dosyanın alt klasörünü bulamaz
/// (getrandom). Her birine eski yerini gösteren `#[path]` yazılır. `dir`: kabuğun klasörü,
/// `child`: eski dosyanın alt modüllerinin klasörü (`dir`'e göre).
pub(crate) fn pin_mod_paths(text: &str, dir: &Path, child: &str) -> String {
    let mut out = String::new();
    let mut prev = "";
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        let decl = [RAISED, "pub(super) ", "pub(crate) ", "pub "].iter().find_map(|p| t.strip_prefix(p)).unwrap_or(t);
        let name = decl.strip_prefix("mod ").and_then(|r| r.strip_suffix(';')).map(str::trim).filter(|n| !n.is_empty() && n.bytes().all(ident_byte));
        if let Some(n) = name.filter(|_| !prev.trim_start().starts_with("#[path")) {
            let rel = [format!("{child}{n}.rs"), format!("{child}{n}/mod.rs")].into_iter().find(|r| dir.join(r).exists());
            if let Some(rel) = rel {
                let indent = &line[..line.len() - line.trim_start().len()];
                out.push_str(&format!("{indent}#[path = \"{rel}\"]\n"));
            }
        }
        out.push_str(line);
        prev = line;
    }
    out
}

pub(crate) fn after_attrs(ts: TokenStream) -> Option<TokenTree> {
    let mut it = ts.into_iter();
    loop {
        match it.next()? {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                it.next();
            }
            t => return Some(t),
        }
    }
}

/// Öğenin başındaki `#[...]` gruplarının içleri.
pub(crate) fn leading_attrs(ts: TokenStream) -> Vec<proc_macro2::Group> {
    let mut out = Vec::new();
    let mut it = ts.into_iter();
    while let Some(TokenTree::Punct(p)) = it.next() {
        if p.as_char() != '#' {
            break;
        }
        if let Some(TokenTree::Group(g)) = it.next() {
            out.push(g);
        }
    }
    out
}

pub(crate) fn idents(ts: TokenStream, out: &mut HashSet<String>) {
    for t in ts {
        match t {
            TokenTree::Ident(i) => {
                out.insert(i.to_string());
            }
            TokenTree::Group(g) => idents(g.stream(), out),
            _ => {}
        }
    }
}

/// Makro Rattle'a çevrilmiş bir kütüphaneden mi (`pin_project!`, `bitflags!`) ve gövdesinde çevrilmemiş bir kütüphanenin
/// adı yok mu: öyleyse öğe Rattle'da kalır. `cfg_if!` türündekiler ayrı: dalları işletim sistemi kodu taşıyabilir.
fn from_registry(ctx: &CrateCtx, library: &HashSet<String>, imports: &HashMap<String, Vec<String>>, globs: &[String], m: &syn::Macro) -> bool {
    let segs: Vec<String> = m.path.segments.iter().map(|s| s.ident.to_string()).collect();
    let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return false };
    let full = if segs.len() == 1 { imports.get(first).cloned().unwrap_or_default() } else { segs.clone() };
    let (Some(root), Some(name)) = (full.first(), full.last()) else { return false };
    let foreign = |n: &String| ctx.c.external.contains(n);
    if ITEM_MACROS.contains(&last.as_str())
        || !library.contains(&format!("{name}!"))
        || foreign(root)
        || !crate::uyum::dependency_names(&ctx.c.dir).contains(root)
        || !globs.is_empty()
    {
        return false;
    }
    let mut named = HashSet::new();
    idents(m.tokens.clone(), &mut named);
    !named.iter().any(|n| foreign(n) || imports.get(n).and_then(|p| p.first()).is_some_and(foreign))
}

/// Bir dosyayı kabuklar. Değişiklik varsa yeni (dosya, kabuk) metnini ve taşınanların listesini döndürür.
pub(crate) fn file(ctx: &CrateCtx, path: &Path, text: &str, ast: &syn::File, imports: &HashMap<String, Vec<String>>, globs: &[String]) -> Option<(String, String, Vec<String>)> {
    if is_shell(&path.display().to_string()) || text.contains("mod kabuk") {
        return None;
    }
    let t = Text::new(text);
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let mut body = String::new();
    let mut moved = Vec::new();
    // Varsayılanda kapalı bir özelliğin (`#[cfg(feature = "arbitrary")]`) altındaki öğe normal derlemede yok;
    // kabuğa alınmaz (regex-syntax'ın `arbitrary` impl'leri). Port, Rattle'ı varsayılan özelliklerle derler.
    let enabled = ctx.enabled.clone();
    let off_feature = |a: &syn::Attribute| {
        if !a.path().is_ident("cfg") {
            return false;
        }
        let t = quote_tokens(a).replace(' ', "");
        if t.strip_prefix("feature=\"").and_then(|r| r.strip_suffix('"')).is_some_and(|f| !f.contains('"') && f != "rattle" && !enabled.iter().any(|e| e == f)) {
            return true;
        }
        // Rattle hedefinde yanlış olan koşul (açılmış `cfg_if!` kolları: `not(any(.., feature = "rattle"))`).
        a.parse_args::<syn::Meta>().ok().and_then(|m| crate::cfg_value(&m, &enabled)) == Some(false)
    };
    let is_test = |attrs: &[syn::Attribute]| attrs.iter().any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && quote_tokens(a).contains("test")) || off_feature(a));
    for item in &ast.items {
        let ts = item.to_token_stream();
        let mut whole = |name: String, vis: bool, extra: Vec<usize>| {
            let (s, e) = t.extent(item.to_token_stream());
            let mut ins = extra;
            if vis {
                ins.extend(t.vis_at(item.to_token_stream()));
            }
            body.push_str(&t.piece(s, e, ins));
            body.push('\n');
            cuts.push((s, e));
            moved.push(name);
        };
        match item {
            syn::Item::Fn(f) if !is_test(&f.attrs) => {
                if !fn_reasons(ctx, imports, globs, None, &f.attrs, &f.sig, &f.block).is_empty() {
                    whole(f.sig.ident.to_string(), true, Vec::new());
                }
            }
            syn::Item::Impl(i) if !is_test(&i.attrs) => {
                let ty = match &*i.self_ty {
                    syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
                    _ => None,
                };
                if i.trait_.is_some() {
                    // Rattle'da kapalı üyeler (`#[cfg(windows)] fn ..`) sayılmaz (serde'nin `OsStr` impl'i).
                    let mut b = BodyVisitor::new(ctx, imports, globs, ty.clone());
                    let mut live = i.clone();
                    live.items.retain(|m| match m {
                        syn::ImplItem::Fn(f) => !is_test(&f.attrs),
                        syn::ImplItem::Const(c) => !is_test(&c.attrs),
                        syn::ImplItem::Type(t) => !is_test(&t.attrs),
                        _ => true,
                    });
                    b.visit_item_impl(&live);
                    if !b.reasons.is_empty() || !attr_reasons(ctx, imports, globs, &i.attrs).is_empty() {
                        whole(format!("impl … for {}", ty.unwrap_or_default()), false, Vec::new());
                    }
                    continue;
                }
                // Kendi impl'i: yalnız dışa dokunan üyeler taşınır.
                let mut members = Vec::new();
                for m in &i.items {
                    let r = match m {
                        syn::ImplItem::Fn(f) if !is_test(&f.attrs) => fn_reasons(ctx, imports, globs, ty.clone(), &f.attrs, &f.sig, &f.block),
                        syn::ImplItem::Const(c) => {
                            let mut b = BodyVisitor::new(ctx, imports, globs, ty.clone());
                            b.visit_impl_item_const(c);
                            b.reasons
                        }
                        _ => BTreeSet::new(),
                    };
                    if !r.is_empty() {
                        members.push(m);
                    }
                }
                if members.is_empty() {
                    continue;
                }
                let (s, e) = t.extent(ts.clone());
                let head = t.at(after_attrs(ts.clone())?.span().start());
                let open = t.at(i.brace_token.span.open().start());
                body.push_str(&t.s[s..head]);
                body.push_str(t.s[head..open].trim_end());
                body.push_str(" {\n");
                for m in &members {
                    let (ms, me) = t.extent(m.to_token_stream());
                    body.push_str(&t.piece(ms, me, t.vis_at(m.to_token_stream()).into_iter().collect()));
                    if members.len() < i.items.len() {
                        cuts.push((ms, me));
                    }
                    if let syn::ImplItem::Fn(f) = m {
                        moved.push(format!("{}::{}", ty.clone().unwrap_or_default(), f.sig.ident));
                    }
                }
                body.push_str("}\n\n");
                if members.len() == i.items.len() {
                    cuts.push((s, e));
                }
            }
            syn::Item::Struct(_) | syn::Item::Enum(_) | syn::Item::Union(_) | syn::Item::Type(_) | syn::Item::Const(_) | syn::Item::Static(_) | syn::Item::Trait(_) => {
                let attrs: &[syn::Attribute] = match item {
                    syn::Item::Struct(x) => &x.attrs,
                    syn::Item::Enum(x) => &x.attrs,
                    syn::Item::Union(x) => &x.attrs,
                    syn::Item::Type(x) => &x.attrs,
                    syn::Item::Const(x) => &x.attrs,
                    syn::Item::Static(x) => &x.attrs,
                    syn::Item::Trait(x) => &x.attrs,
                    _ => unreachable!(),
                };
                if is_test(attrs) {
                    continue;
                }
                let mut b = BodyVisitor::new(ctx, imports, globs, None);
                b.visit_item(item);
                if b.reasons.is_empty() && attr_reasons(ctx, imports, globs, attrs).is_empty() {
                    continue;
                }
                // Tipin dosyada kalan metotları alanlarına erişebilsin.
                let fields: Vec<usize> = match item {
                    syn::Item::Struct(s) => inherited_fields(&t, &s.fields),
                    syn::Item::Union(u) => inherited_fields(&t, &syn::Fields::Named(u.fields.clone())),
                    _ => Vec::new(),
                };
                let name = ts.clone().into_iter().find_map(|x| match x {
                    TokenTree::Ident(i) if !["pub", "struct", "enum", "union", "type", "const", "static", "trait", "mut", "unsafe", "crate"].contains(&i.to_string().as_str()) => {
                        Some(i.to_string())
                    }
                    _ => None,
                });
                whole(name.unwrap_or_default(), true, fields);
            }
            syn::Item::ForeignMod(fm) => {
                // `extern { fn f(); }`: eski modül çağırabilsin diye öğeleri görünür olur (errno).
                let inner = fm
                    .items
                    .iter()
                    .filter(|fi| match fi {
                        syn::ForeignItem::Fn(f) => matches!(f.vis, syn::Visibility::Inherited),
                        syn::ForeignItem::Static(x) => matches!(x.vis, syn::Visibility::Inherited),
                        syn::ForeignItem::Type(x) => matches!(x.vis, syn::Visibility::Inherited),
                        _ => false,
                    })
                    .filter_map(|fi| t.vis_at(fi.to_token_stream()))
                    .collect();
                whole("extern { … }".into(), false, inner)
            }
            // `#[cfg(doctest)]` / `#[cfg(test)]` makro çağrıları normal derlemede yok; Rattle da bilmediği
            // `doctest`'i kapalı sayar. Kabuğa gerek yok (aho-corasick'in `doc_comment::doctest!`'i).
            syn::Item::Macro(m) if !m.mac.path.is_ident("macro_rules") && !is_test(&m.attrs) => {
                let name = m.mac.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
                if !OK_MACROS.contains(&name.as_str())
                    && !ctx.local_macros.contains(&name)
                    && !crate::KNOWN.get().is_some_and(|(library, _)| from_registry(ctx, library, imports, globs, &m.mac))
                {
                    // `cfg_if!` gibi öğe taşıyan makro: içindeki öğeler de eski modülce görülebilmeli.
                    let mut inner = Vec::new();
                    match name.as_str() {
                        n if ITEM_MACROS.contains(&n) => item_positions(&t, m.mac.tokens.clone(), &mut inner),
                        // `pin_project! { struct X { #[pin] a: T } }`: alanlar eski modülce okunur.
                        "pin_project" => {
                            if let Ok(f) = syn::parse2::<syn::File>(m.mac.tokens.clone()) {
                                for it in &f.items {
                                    if let syn::Item::Struct(st) = it {
                                        inner.extend(t.vis_at(it.to_token_stream()));
                                        inner.extend(inherited_fields(&t, &st.fields));
                                    }
                                }
                            }
                        }
                        _ => {
                            // Dilbilgisini bilmediğimiz makro: içinde dosyanın geri kalanının kullandığı
                            // gizli bir öğe ya da alan tanımlıyorsa `pub` eklenemez; makro yerinde kalır
                            // (zerocopy'nin birleşim alanları, ppv-lite86'nın `dispatch!` fonksiyonları).
                            let (ms, me) = t.extent(item.to_token_stream());
                            let outside = format!("{}{}", &t.s[..ms], &t.s[me..]);
                            if private_defs(m.mac.tokens.clone()).iter().any(|(n, field)| mentions(&outside, n, *field)) {
                                continue;
                            }
                        }
                    }
                    whole(format!("{name}!"), false, inner);
                }
            }
            _ => {}
        }
    }
    if moved.is_empty() {
        return None;
    }
    // `use` satırları: dosyada kalan kodun kullanmadığı adlar kabuğa geçer.
    let rest = cut(text, &cuts);
    let mut used = HashSet::new();
    // Dosyada kalan adlar: kabuktaki dış `*` içe aktarımlarıyla çakışırsa açıkça alınacaklar.
    // Ad → onu koşullayan `#[cfg(...)]` öznitelikleri (koşulsuzsa boş): kabukta aynı koşulla alınır,
    // yoksa yalnız bir özellik açıkken var olan ad öbür derlemede bulunamaz (time).
    let mut kept: BTreeMap<String, String> = BTreeMap::new();
    if let Ok(r) = syn::parse_file(&rest) {
        for it in &r.items {
            let cfg: String = leading_attrs(it.to_token_stream())
                .iter()
                .filter(|g| g.stream().into_iter().next().is_some_and(|x| x.to_string() == "cfg"))
                .map(|g| format!("#[{}] ", g.stream()))
                .collect();
            // Adsız öğe (`const _`: açılmış serde türetmesi) ve adsız aktarma (`Write as _`) adıyla alınamaz.
            let mut put = |n: String| {
                if n != "_" {
                    kept.insert(n, cfg.clone());
                }
            };
            match it {
                syn::Item::Use(u) => {
                    let f = syn::File { shebang: None, attrs: Vec::new(), items: vec![syn::Item::Use(u.clone())] };
                    for n in super::imports(&f).0.into_keys().filter(|n| n != "self") {
                        put(n);
                    }
                }
                syn::Item::Struct(x) => put(x.ident.to_string()),
                syn::Item::Enum(x) => put(x.ident.to_string()),
                syn::Item::Union(x) => put(x.ident.to_string()),
                syn::Item::Type(x) => put(x.ident.to_string()),
                syn::Item::Trait(x) => put(x.ident.to_string()),
                syn::Item::Const(x) => put(x.ident.to_string()),
                syn::Item::Static(x) => put(x.ident.to_string()),
                syn::Item::Fn(x) => put(x.sig.ident.to_string()),
                _ => {}
            }
            if !matches!(it, syn::Item::Use(_)) {
                idents(it.to_token_stream(), &mut used);
            }
        }
    }
    // Dosyanın hiçbir yerinde adıyla geçmeyen içe aktarma bir trait'tir (metotları için): kalan kod da
    // ona muhtaç olabilir (ör. `bstr::ByteSlice` → `.find_byte()`).
    let mut anywhere = HashSet::new();
    for it in ast.items.iter().filter(|i| !matches!(i, syn::Item::Use(_))) {
        idents(it.to_token_stream(), &mut anywhere);
    }
    let mut ext_glob = false;
    // Dosyanın kendi `use super::*`'ı kabukta da var: dosyanın kendi adı o `*`'ı örtüyordu, kabukta ikisi de `*`'la
    // gelir ve belirsiz kalır (kımıltı'nın iki `Doing`'i).
    let mut own_glob = false;
    let mut uses = String::new();
    // Yerinde de kalan trait içe aktarmaları: kesilip dosyanın sonuna uyarısız olarak geri yazılır.
    let mut traits = String::new();
    for item in &ast.items {
        let syn::Item::Use(u) = item else { continue };
        if !matches!(u.vis, syn::Visibility::Inherited) {
            continue;
        }
        let file = syn::File { shebang: None, attrs: Vec::new(), items: vec![item.clone()] };
        let (names, gl) = super::imports(&file);
        let root = use_root(&u.tree);
        let external = ctx.c.external.contains(&root);
        let to_shell = if gl.is_empty() { !names.keys().any(|n| used.contains(n)) } else { external };
        if !to_shell {
            // Dosyanın kendi `*` aktarmasıyla gelen adlar kabuğun `use super::*`'ından geçmez
            // (generic-array'in `B1`'i): aynı aktarma kabukta da yapılır.
            if !gl.is_empty() {
                own_glob = true;
                let (s, e) = t.extent(item.to_token_stream());
                let mut line = t.s[s..e].trim_end().to_string();
                if root == "self" {
                    line = line.replacen("self::", "super::", 1);
                } else if root == "super" {
                    line = line.replacen("super::", "super::super::", 1);
                }
                uses.push_str(&line);
                uses.push('\n');
            }
            continue;
        }
        ext_glob |= external && !gl.is_empty();
        let (s, e) = t.extent(item.to_token_stream());
        let mut line = t.s[s..e].to_string();
        // Kabuk bir alt modül: `self::`/`super::` bir basamak yukarıyı gösterir.
        if root == "self" {
            line = line.replacen("self::", "super::", 1);
        } else if root == "super" {
            line = line.replacen("super::", "super::super::", 1);
        }
        // Eski modülün alt modülleri bu adı `use super::*` ile alıyor olabilir (generic-array'in
        // `B1`'i): kabuktaki aktarma `pub(super)` olur, dosyanın `pub use kabuk::*`'ı onu geri getirir.
        if gl.is_empty() {
            let head = line.len() - line.trim_start().len();
            if line[head..].starts_with("use ") {
                line.insert_str(head, "pub(super) ");
            }
        }
        uses.push_str(&line);
        cuts.push((s, e));
        // Dış olmayan içe aktarma (std, projenin kendi crate'leri) her zaman yerinde de kalır: kalan kod
        // onun trait'lerinin metotlarını kullanıyor olabilir ve bu Rattle'ı engellemez. Dış olanı yalnız
        // adıyla hiç geçmeyen bir trait içeriyorsa kalır.
        // Bir `prelude::*` trait taşır; dosyada kalan kod onların metotlarını çağırıyor olabilir
        // (time: `num_conv::prelude::*` → `.widen()`; yoksa std'nin kararsız `widen`'ı seçilir).
        let prelude = !gl.is_empty() && t.s[s..e].contains("prelude::*");
        if prelude || gl.is_empty() && (!external || names.keys().any(|n| n != "self" && !anywhere.contains(n))) {
            traits.push_str(&format!("#[allow(unused_imports)]\n{}\n", t.s[s..e].trim_end()));
        }
    }
    // Kalan `use` satırları da kesildiyse onların adları artık dosyada değil.
    for n in uses_names(&uses) {
        kept.remove(&n);
    }
    // `use x::Bound as _` ad vermez (miniz_oxide).
    kept.remove("_");
    if (ext_glob || own_glob) && !kept.is_empty() {
        let mut by_cfg: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (n, c) in kept {
            by_cfg.entry(c).or_default().push(n);
        }
        for (c, names) in by_cfg {
            uses.push_str(&format!("{c}use super::{{{}}};\n", names.join(", ")));
        }
    }
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let shell_name = format!("{stem}_kabuk.rs");
    let mut parent = cut(text, &cuts);
    while parent.contains("\n\n\n") {
        parent = parent.replace("\n\n\n", "\n\n");
    }
    let parent = format!(
        "{}\n\n// Dış kütüphanelere dokunan kısım `{shell_name}` dosyasında (rust2rattle kabukla).\n{traits}#[allow(unused_imports, unreachable_pub)]\npub use kabuk::*;\n#[path = \"{shell_name}\"]\nmod kabuk;\n",
        parent.trim_end()
    );
    // Eski dosyanın alt modülleri: `lib.rs`, `main.rs`, `mod.rs` için kendi klasörü, ötekiler için `<ad>/`.
    let dir = path.parent()?;
    let child = if ["lib", "main", "mod"].contains(&stem.as_str()) { String::new() } else { format!("{stem}/") };
    let body = pin_mod_paths(&shift(&body), dir, &child).replace(RAISED, "pub(super) ");
    let shell = format!(
        "{}//! Kabuk: `{}` dosyasının dış kütüphanelere dokunan kısmı. Rattle'da dış kod (FFI) olur;\n//! sözleşmesi kanıtsız kabul edilir. `rust2rattle kabukla` üretti.\n#![allow(unused_imports)]\n\nuse super::*;\n{uses}\n{}",
        super::license_head(text),
        path.file_name()?.to_string_lossy(),
        body.trim_end()
    ) + "\n";
    Some((parent, shell, moved))
}

fn uses_names(text: &str) -> Vec<String> {
    syn::parse_file(text).map(|f| super::imports(&f).0.into_keys().collect()).unwrap_or_default()
}

fn use_root(t: &syn::UseTree) -> String {
    match t {
        syn::UseTree::Path(p) => p.ident.to_string(),
        syn::UseTree::Name(n) => n.ident.to_string(),
        syn::UseTree::Rename(r) => r.ident.to_string(),
        syn::UseTree::Glob(_) => String::new(),
        syn::UseTree::Group(g) => g.items.first().map(use_root).unwrap_or_default(),
    }
}

fn cut(text: &str, cuts: &[(usize, usize)]) -> String {
    let mut cs = cuts.to_vec();
    cs.sort();
    let (mut out, mut at) = (String::new(), 0);
    for (s, e) in cs {
        if s >= at {
            out.push_str(&text[at..s]);
            at = e;
        }
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn dosyanin_ortten_adi_kabukta_acikca_alinir() {
        let c = Crate { name: "p".into(), pkg: "p".into(), web: false, dir: PathBuf::new(), external: HashSet::from(["ureq".to_string()]) };
        let ctx = CrateCtx { c: &c, local_macros: HashSet::new(), local_types: HashSet::new(), ext_fields: HashMap::new(), enabled: vec![], from_deps: HashSet::new() };
        // Üst modülde de bir `Doing` olabilir; burada dosyanınki geçerli.
        let src = "use super::*;\nenum Doing { A }\nconst _: () = ();\nfn f(d: Doing) { ureq::get(d) }\n";
        let ast = syn::parse_file(src).unwrap();
        let (_, shell, _) = file(&ctx, Path::new("src/a.rs"), src, &ast, &HashMap::new(), &[]).unwrap();
        assert!(shell.contains("use super::*;\nuse super::super::*;\nuse super::{Doing};"), "{shell}");
    }

    #[test]
    fn kayıttaki_kütüphanenin_makrosu_rattleda_kalır() {
        let dir = std::env::temp_dir().join(format!("kayit-makro-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"p\"\n[dependencies]\npin-project-lite = \"0.2\"\nbitflags = \"2\"\nureq = \"3\"\n").unwrap();
        let c = Crate { name: "p".into(), pkg: "p".into(), web: false, dir: dir.clone(), external: HashSet::from(["ureq".to_string()]) };
        let ctx = CrateCtx { c: &c, local_macros: HashSet::new(), local_types: HashSet::new(), ext_fields: HashMap::new(), enabled: vec![], from_deps: HashSet::new() };
        let library = HashSet::from(["pin_project!", "bitflags!", "cfg_if!"].map(String::from));
        let stays = |src: &str| {
            let ast = syn::parse_file(src).unwrap();
            let (imports, globs) = crate::imports(&ast);
            let globs: Vec<String> = globs.into_iter().filter(|g| c.external.contains(g)).collect();
            let m = ast.items.iter().find_map(|i| if let syn::Item::Macro(m) = i { Some(&m.mac) } else { None }).unwrap();
            from_registry(&ctx, &library, &imports, &globs, m)
        };
        assert!(stays("use pin_project_lite::pin_project;\npin_project! { struct X<A> { #[pin] a: A } }"));
        assert!(stays("bitflags::bitflags! { struct B: u8 { const A = 1; } }"));
        // Alanı çevrilmemiş kütüphaneden: kabuğa gider.
        assert!(!stays("use pin_project_lite::pin_project;\nuse ureq::Body;\npin_project! { struct X { #[pin] a: Body } }"));
        assert!(!stays("use ureq::*;\nuse pin_project_lite::pin_project;\npin_project! { struct X { #[pin] a: Body } }"));
        assert!(!stays("bitflags::bitflags! { struct B: ureq::Kind { const A = 1; } }"));
        // Kayıtta olmayan ya da nereden geldiği belli olmayan makro.
        assert!(!stays("ureq::pin_project! { struct X { a: u8 } }"));
        assert!(!stays("pin_project! { struct X { a: u8 } }"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn makrodaki_gizli_tanımlar() {
        let ts: TokenStream = "pub union U { a: u8, pub b: u8 } pub struct X<W>(pub [W; 2], PhantomData<W>); fn f() {} pub fn g() {}".parse().unwrap();
        let d = private_defs(ts);
        assert!(d.contains(&("a".into(), true)) && !d.contains(&("b".into(), true)));
        assert!(d.contains(&("X(".into(), false)) && d.contains(&("f".into(), false)));
        assert!(!d.iter().any(|(n, _)| n == "g" || n == "U"));
        assert!(mentions("let v = s.a;", "a", true) && !mentions("let a = 1;", "a", true));
        assert!(mentions("X(xs, p)", "X(", false));
    }

    #[test]
    fn üst_yazımları_kayar() {
        let src = "pub(super) fn a() { super::b(); self::c(); x::super_y(); Self::d(); }\npub(self) struct S { pub(super) f: u8 }\npub(in super::m) fn e() {}\n";
        let t = shift(src);
        assert!(t.contains("pub(in super::super) fn a() { super::super::b(); super::c(); x::super_y(); Self::d(); }"));
        assert!(t.contains("pub(super) struct S { pub(in super::super) f: u8 }"));
        assert!(t.contains("pub(in super::super::m) fn e()"));
        // Kabuğa taşınırken eklenen görünürlük kaymaz.
        assert_eq!(shift(RAISED).replace(RAISED, "pub(super) "), "pub(super) ");
    }

    #[test]
    fn modül_yolu_sabitlenir() {
        let dir = std::env::temp_dir().join("r2r_modyolu");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("backends/derin")).unwrap();
        fs::write(dir.join("backends/use_file.rs"), "").unwrap();
        fs::write(dir.join("backends/derin/mod.rs"), "").unwrap();
        let src = "cfg_if! { if #[cfg(unix)] {\n        mod use_file;\n        pub(kabuk_ust) mod derin;\n        mod yok;\n    } }\n";
        let t = pin_mod_paths(src, &dir, "backends/");
        assert!(t.contains("        #[path = \"backends/use_file.rs\"]\n        mod use_file;"));
        assert!(t.contains("#[path = \"backends/derin/mod.rs\"]\n        pub(kabuk_ust) mod derin;"));
        assert!(!t.contains("yok.rs"));
    }

    use super::*;

    #[test]
    fn dışa_dokunanı_kabuğa_taşır() {
        let dir = std::env::temp_dir().join(format!("kabukla-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"deneme\"\n[dependencies]\ndis = \"1\"\n").unwrap();
        let lib = "use dis::Motor;\nuse std::collections::HashMap;\n\n/// Motoru tutar.\nstruct Araba {\n    motor: Motor,\n    hiz: f32,\n}\n\nimpl Araba {\n    fn hizlan(&mut self) {\n        self.hiz += 1.0;\n    }\n    // motora sorar\n    fn calistir(&self) -> bool {\n        self.motor.calis()\n    }\n}\n\nfn sur(a: &mut Araba) -> bool {\n    a.hizlan();\n    a.calistir()\n}\n\nfn say(h: &HashMap<u8, u8>) -> usize {\n    h.len()\n}\n";
        fs::write(dir.join("src/lib.rs"), lib).unwrap();
        analyze(&dir, &HashSet::new(), Mode::Shell);
        let (funcs, _) = analyze(&dir, &HashSet::new(), Mode::Report);
        assert!(funcs.iter().all(|f| f.reasons.is_empty() || f.sinir), "{funcs:#?}");
        let parent = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        let shell = fs::read_to_string(dir.join("src/lib_kabuk.rs")).unwrap();
        syn::parse_file(&parent).unwrap();
        syn::parse_file(&shell).unwrap();
        // Saf olan yerinde kalır; dışa dokunan, yorumu ve görünürlüğüyle kabuğa geçer.
        assert!(parent.contains("fn hizlan") && parent.contains("fn sur") && parent.contains("use std::collections::HashMap;"));
        assert!(!parent.contains("Motor") && parent.contains("mod kabuk;"));
        assert!(shell.contains("use dis::Motor;") && shell.contains("/// Motoru tutar.\npub(super) struct Araba"));
        assert!(shell.contains("pub(super) motor: Motor") && shell.contains("    // motora sorar\n    pub(super) fn calistir"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
