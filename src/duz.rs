//! Bağlanmış biçimin (`bicim`) hızlı yolu: `type Raw = NoRaw` yerine biçimin kendisi `Raw` olur, değerler `dyn`'siz geçer.
//!
//! İki kalıp tanınır:
//! - **Ödünç:** `impl Serializer for &'a mut X` / `impl Deserializer<'de> for &'a mut X`. `Raw`, `X`'in kendisidir. Parça
//!   tipleri (`Compound<'a>`, `SeqAccess<'a>`) `&'a mut X` tutar; o başvuru dışında kalan alanlar `Parça__Kalan`'a ayrılır,
//!   her adımda `X` ile yeniden birleşir. Böylece `Raw`'da çağrıya özel bir ömür kalmaz.
//! - **Sahipli:** `impl Serializer for S` / `impl Deserializer<'de> for D`: değer tüketilir. `Raw`, onu bir kez veren yuvadır.
//!   Okuma tarafında crate'in bütün böyle tipleri tek yuvada birleşir (değer, anahtar, tablo birbirini çağırır).
//!
//! Her metot önce düz yola alınır, crate derlenir; hata veren metot tek başına yedek yola döner (`ByRef`, `Host`, `Seed`).
//! Bir kalıp hiç kurulamazsa o biçim `NoRaw`'da kalır ve raporda yazar.

use super::*;
use crate::bicim::*;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::collections::BTreeMap;
use std::fmt::Write as _;

const KINDS: [(&str, &str, &str); 7] = [
    ("Seq", "SerializeSeq", "serialize_element"),
    ("Tuple", "SerializeTuple", "serialize_element"),
    ("TupleStruct", "SerializeTupleStruct", "serialize_field"),
    ("TupleVariant", "SerializeTupleVariant", "serialize_field"),
    ("Map", "SerializeMap", ""),
    ("Struct", "SerializeStruct", "serialize_field"),
    ("StructVariant", "SerializeStructVariant", "serialize_field"),
];
const ACCESS: [&str; 4] = ["SeqAccess", "MapAccess", "EnumAccess", "VariantAccess"];
const ALLOW: &str = "#[doc(hidden)]\n#[allow(warnings, clippy::all)]\n";
const ORDER: &str = "a value was used out of order";

/// `Deserializer` metodu, `Raw`'daki adları, ek argümanları.
const DE_RAW: [(&str, &str); 31] = [
    ("any", ""),
    ("bool", ""),
    ("i8", ""),
    ("i16", ""),
    ("i32", ""),
    ("i64", ""),
    ("i128", ""),
    ("u8", ""),
    ("u16", ""),
    ("u32", ""),
    ("u64", ""),
    ("u128", ""),
    ("f32", ""),
    ("f64", ""),
    ("char", ""),
    ("str", ""),
    ("string", ""),
    ("bytes", ""),
    ("byte_buf", ""),
    ("option", ""),
    ("unit", ""),
    ("unit_struct", "name: &'static str"),
    ("newtype_struct", "name: &'static str"),
    ("seq", ""),
    ("tuple", "len: usize"),
    ("tuple_struct", "name: &'static str, len: usize"),
    ("map", ""),
    ("struct", "name: &'static str, fields: &'static [&'static str]"),
    ("enum", "name: &'static str, variants: &'static [&'static str]"),
    ("identifier", ""),
    ("ignored_any", ""),
];
const SER_RAW: [(&str, &str); 20] = [
    ("bool", "v: bool"),
    ("i8", "v: i8"),
    ("i16", "v: i16"),
    ("i32", "v: i32"),
    ("i64", "v: i64"),
    ("i128", "v: i128"),
    ("u8", "v: u8"),
    ("u16", "v: u16"),
    ("u32", "v: u32"),
    ("u64", "v: u64"),
    ("u128", "v: u128"),
    ("f32", "v: f32"),
    ("f64", "v: f64"),
    ("char", "v: char"),
    ("str", "v: &str"),
    ("bytes", "v: &[u8]"),
    ("none", ""),
    ("unit", ""),
    ("unit_struct", "name: &'static str"),
    ("unit_variant", "name: &'static str, index: u32, variant: &'static str"),
];

fn arg_names(a: &str) -> String {
    a.split(", ").filter(|x| !x.is_empty()).map(|x| format!("{}, ", x.split(':').next().unwrap_or(""))).collect()
}

struct Src {
    path: PathBuf,
    text: String,
    serde: String,
}

/// Bir trait uygulaması (metin olarak).
struct Imp {
    file: usize,
    module: String,
    name: String,
    /// Trait'in ömür argümanı (`'de`).
    life: String,
    gens: syn::Generics,
    self_ty: String,
    assoc: HashMap<String, String>,
    methods: Vec<Method>,
    end: usize,
    raw_at: Option<(usize, usize)>,
    wraps: bool,
    /// Bir özelliğe bağlı (`#[cfg(feature = ..)] impl ..`).
    gated: bool,
    /// İçinde bulunduğu modüllerin koşulları.
    gate: String,
}

/// Yapı ya da enum tanımı; yapı tek kollu sayılır.
struct Def {
    file: usize,
    module: String,
    name: String,
    gens: syn::Generics,
    /// Kol adı (yapıda boş), `cfg` öznitelikleri, alanlar (ad ya da sıra, tip), süslü mü.
    arms: Vec<(String, String, Vec<(String, String)>, bool)>,
    end: usize,
    vis: (usize, usize),
    /// `Drop`'u var: parçalanamaz, alanları kopyalanır ve düşürme yalnız sonda (ya da hatada) çalışır.
    drops: bool,
    /// Tanımın önündeki öznitelikler (`#[derive(..)]`).
    attrs: String,
}

/// Tipin kendi `impl`'indeki `V: Visitor` isteyen yardımcı metotlar.
struct Helper {
    file: usize,
    base: String,
    m: Method,
}

struct World {
    files: Vec<Src>,
    imps: Vec<Imp>,
    defs: Vec<Def>,
    helpers: Vec<Helper>,
    drops: HashSet<String>,
    /// `mod ad`: tam yolu, dosyası, görünürlüğünün yeri.
    mods: Vec<(String, usize, (usize, usize))>,
    /// `type A = B;` (parametresiz), dosyasıyla.
    aliases: BTreeMap<(usize, String), String>,
    /// `#[cfg(..)] mod ad;`
    gated_mods: BTreeMap<String, String>,
}

fn toks(s: &str) -> Vec<TokenTree> {
    s.parse::<TokenStream>().map(|t| t.into_iter().collect()).unwrap_or_default()
}

/// Tokenlarda ad ve ömür değiştirme. Anahtar: `T` ya da `'a`.
fn subst(s: &str, map: &HashMap<String, String>) -> String {
    fn go(ts: &[TokenTree], map: &HashMap<String, String>, out: &mut String) {
        let mut i = 0;
        while i < ts.len() {
            match &ts[i] {
                t if is_p(t, '\'') && matches!(ts.get(i + 1), Some(TokenTree::Ident(_))) => {
                    let n = format!("'{}", ts[i + 1]);
                    let _ = write!(out, "{} ", map.get(&n).unwrap_or(&n));
                    i += 1;
                }
                TokenTree::Ident(id) => {
                    let n = id.to_string();
                    let field = i > 0 && is_p(&ts[i - 1], ':') && i > 1 && is_p(&ts[i - 2], ':');
                    let _ = write!(out, "{} ", if field { &n } else { map.get(&n).unwrap_or(&n) });
                }
                TokenTree::Group(g) => {
                    let (a, z) = match g.delimiter() {
                        Delimiter::Parenthesis => ("(", ")"),
                        Delimiter::Bracket => ("[", "]"),
                        Delimiter::Brace => ("{", "}"),
                        Delimiter::None => ("", ""),
                    };
                    out.push_str(a);
                    go(&g.stream().into_iter().collect::<Vec<_>>(), map, out);
                    out.push_str(z);
                }
                TokenTree::Punct(p) => {
                    out.push(p.as_char());
                    if p.spacing() == proc_macro2::Spacing::Alone {
                        out.push(' ');
                    }
                }
                t => {
                    let _ = write!(out, "{t} ");
                }
            }
            i += 1;
        }
    }
    let mut out = String::new();
    go(&toks(s), map, &mut out);
    out.trim().to_string()
}

/// `Self::Ok` → karşılığı.
fn unself(s: &str, assoc: &HashMap<String, String>, self_ty: &str) -> String {
    let mut out = s.to_string();
    for _ in 0..3 {
        let ts = toks(&out);
        let mut edits = vec![];
        fn go(ts: &[TokenTree], assoc: &HashMap<String, String>, self_ty: &str, edits: &mut Vec<Edit>) {
            for i in 0..ts.len() {
                if is_i(&ts[i], "Self") {
                    if let Some(TokenTree::Ident(n)) = ts.get(i + 3)
                        && let Some(v) = assoc.get(&n.to_string())
                    {
                        edits.push((start(&ts[i]), end(&ts[i + 3]), v.clone()));
                    } else if !ts.get(i + 1).is_some_and(|t| is_p(t, ':')) {
                        edits.push((start(&ts[i]), end(&ts[i]), self_ty.to_string()));
                    }
                }
                if let TokenTree::Group(g) = &ts[i] {
                    go(&g.stream().into_iter().collect::<Vec<_>>(), assoc, self_ty, edits);
                }
            }
        }
        go(&ts, assoc, self_ty, &mut edits);
        if edits.is_empty() {
            break;
        }
        out = apply(&out, edits);
    }
    out
}

/// `&'a mut X` → (`'a` ya da boş, `X`).
fn borrowed(ty: &str) -> Option<(String, String)> {
    match syn::parse_str::<syn::Type>(ty).ok()? {
        syn::Type::Reference(r) if r.mutability.is_some() => {
            let e = &r.elem;
            Some((r.lifetime.map(|l| l.to_string()).unwrap_or_default(), quote::quote!(#e).to_string()))
        }
        _ => None,
    }
}

/// Yolun son adı ve açılı argümanları.
fn path_of(ty: &str) -> Option<(String, Vec<String>)> {
    let syn::Type::Path(p) = syn::parse_str::<syn::Type>(ty).ok()? else { return None };
    let last = p.path.segments.last()?;
    let args = match &last.arguments {
        syn::PathArguments::AngleBracketed(a) => a.args.iter().map(|x| quote::quote!(#x).to_string()).collect(),
        _ => vec![],
    };
    Some((last.ident.to_string(), args))
}

fn lifetimes(s: &str) -> Vec<String> {
    let ts = toks(s);
    let mut out = vec![];
    fn go(ts: &[TokenTree], out: &mut Vec<String>) {
        for i in 0..ts.len() {
            if is_p(&ts[i], '\'')
                && let Some(TokenTree::Ident(n)) = ts.get(i + 1)
            {
                out.push(format!("'{n}"));
            }
            if let TokenTree::Group(g) = &ts[i] {
                go(&g.stream().into_iter().collect::<Vec<_>>(), out);
            }
        }
    }
    go(&ts, &mut out);
    out
}

fn has_ident(s: &str, name: &str) -> bool {
    s.parse::<TokenStream>().is_ok_and(|t| mentions(t, name))
}

fn param_names(g: &syn::Generics) -> Vec<String> {
    g.params
        .iter()
        .map(|p| match p {
            syn::GenericParam::Lifetime(l) => l.lifetime.to_string(),
            syn::GenericParam::Type(t) => t.ident.to_string(),
            syn::GenericParam::Const(c) => c.ident.to_string(),
        })
        .collect()
}

/// Bir ömrü ve ona dair sınırları çıkarır.
fn without(g: &syn::Generics, life: &str) -> syn::Generics {
    use syn::{GenericParam, TypeParamBound, WherePredicate};
    let mut g = g.clone();
    let keep_bound = |b: &TypeParamBound| !matches!(b, TypeParamBound::Lifetime(l) if l.to_string() == life);
    g.params = g
        .params
        .into_iter()
        .filter(|p| !matches!(p, GenericParam::Lifetime(l) if l.lifetime.to_string() == life))
        .map(|mut p| {
            match &mut p {
                GenericParam::Type(t) => t.bounds = t.bounds.clone().into_iter().filter(keep_bound).collect(),
                GenericParam::Lifetime(l) => {
                    l.bounds = l.bounds.clone().into_iter().filter(|b| b.to_string() != life).collect();
                    if l.bounds.is_empty() {
                        l.colon_token = None;
                    }
                }
                GenericParam::Const(_) => {}
            }
            p
        })
        .collect();
    if let Some(w) = &mut g.where_clause {
        w.predicates = w
            .predicates
            .clone()
            .into_iter()
            .filter(|p| !matches!(p, WherePredicate::Lifetime(l) if l.lifetime.to_string() == life))
            .map(|mut p| {
                if let WherePredicate::Type(t) = &mut p {
                    t.bounds = t.bounds.clone().into_iter().filter(keep_bound).collect();
                }
                p
            })
            .collect();
    }
    g
}

fn decl(g: &syn::Generics) -> String {
    let p = &g.params;
    if p.is_empty() { String::new() } else { format!("<{}>", quote::quote!(#p)) }
}
fn wheres(g: &syn::Generics) -> String {
    let w = &g.where_clause;
    quote::quote!(#w).to_string()
}
fn angle(names: &[String]) -> String {
    if names.is_empty() { String::new() } else { format!("<{}>", names.join(", ")) }
}
fn phantom(names: &[String]) -> String {
    let parts: String = names.iter().map(|n| if n.starts_with('\'') { format!("&{n} (), ") } else { format!("fn() -> {n}, ") }).collect();
    format!("::core::marker::PhantomData<({parts})>")
}
/// Sınırlar tek tek (`W: Write`), varsayılan değersiz.
fn preds(g: &syn::Generics) -> Vec<String> {
    let mut out = vec![];
    for p in &g.params {
        match p {
            syn::GenericParam::Type(t) if !t.bounds.is_empty() => {
                let (i, b) = (&t.ident, &t.bounds);
                out.push(quote::quote!(#i: #b).to_string());
            }
            syn::GenericParam::Lifetime(l) if !l.bounds.is_empty() => {
                let (i, b) = (&l.lifetime, &l.bounds);
                out.push(quote::quote!(#i: #b).to_string());
            }
            _ => {}
        }
    }
    if let Some(w) = &g.where_clause {
        out.extend(w.predicates.iter().map(|p| quote::quote!(#p).to_string()));
    }
    out
}

impl Def {
    /// Her kolda tek `&'q mut X` alanı varsa: (`'q`, `X`).
    fn reborrow(&self) -> Option<(String, String)> {
        let names = param_names(&self.gens);
        let mut found: Option<(String, String)> = None;
        for (_, _, fields, _) in &self.arms {
            let mut here = None;
            for (_, ty) in fields {
                if let Some((l, x)) = borrowed(ty)
                    && names.contains(&l)
                {
                    if here.is_some() {
                        return None;
                    }
                    here = Some((l, x));
                }
            }
            let here = here?;
            if found.as_ref().is_some_and(|f| *f != here) {
                return None;
            }
            found = Some(here);
        }
        let (l, x) = found?;
        // Ömür başka bir alanda da geçiyorsa ayrılamaz.
        let elsewhere = self.arms.iter().flat_map(|a| &a.2).filter(|(_, t)| borrowed(t).is_none_or(|b| b.0 != l)).any(|(_, t)| lifetimes(t).contains(&l));
        (!elsewhere && !lifetimes(&x).contains(&l)).then_some((l, x))
    }
    fn full(&self) -> String {
        format!("{}::{}", self.module, self.name)
    }
    fn rest(&self) -> String {
        format!("{}::{}__Kalan", self.module, self.name)
    }

    /// `Parça__Kalan` ve ayırma/birleştirme.
    fn split_code(&self) -> Option<String> {
        let (l, x) = self.reborrow()?;
        let less = without(&self.gens, &l);
        let names = param_names(&less);
        let (all, part) = (angle(&param_names(&self.gens)), angle(&names));
        let (n, k) = (&self.name, format!("{}__Kalan", self.name));
        let (mut arms, mut open, mut join, mut copy) = (String::new(), String::new(), String::new(), String::new());
        for (arm, cfg, fields, brace) in &self.arms {
            let v = if arm.is_empty() { "Hep".to_string() } else { arm.clone() };
            let head = if arm.is_empty() { n.clone() } else { format!("{n}::{arm}") };
            let (mut tys, mut vars, mut pat) = (String::new(), String::new(), String::new());
            for (i, (f, ty)) in fields.iter().enumerate() {
                let is_ref = borrowed(ty).is_some_and(|b| b.0 == l);
                let var = if is_ref { "__d".to_string() } else { format!("__f{i}") };
                if !is_ref {
                    let _ = write!(tys, "{ty}, ");
                    let _ = write!(vars, "{var}, ");
                }
                let _ = if *brace { write!(pat, "{f}: {var}, ") } else { write!(pat, "{var}, ") };
            }
            let whole = if *brace { format!("{head} {{ {pat} }}") } else { format!("{head}({pat})") };
            let _ = writeln!(arms, "    {cfg} {v}({tys}),");
            let _ = writeln!(open, "            {cfg} {whole} => (__d, {k}::{v}({vars})),");
            let _ = writeln!(join, "            {cfg} {k}::{v}({vars}) => {whole},");
            let clones: String = vars.split(", ").filter(|x| !x.is_empty()).map(|x| format!("::core::clone::Clone::clone({x}), ")).collect();
            let _ = writeln!(copy, "            {cfg} {whole} => {{ let _ = __d; {k}::{v}({clones}) }}");
        }
        // `Drop`'lu tip parçalanamaz: alanlar kopyalanır, kendisi unutulur.
        let take = if self.drops {
            format!(
                "    #[inline]\n    pub fn __kalan(self) -> {k}{part} {{\n        let __k = match &self {{\n{copy}        }};\n        ::core::mem::forget(self);\n        __k\n    }}\n"
            )
        } else {
            format!(
                "    #[inline]\n    pub fn __ayir(self) -> (&{l} mut {x}, {k}{part}) {{\n        match self {{\n{open}        }}\n    }}\n    #[inline]\n    pub fn __kalan(self) -> {k}{part} {{ self.__ayir().1 }}\n"
            )
        };
        Some(format!(
            "\n{ALLOW}pub enum {k}{} {} {{\n{arms}    __Bos({}),\n}}\n{ALLOW}impl{} {n}{all} {} {{\n{take}}}\n{ALLOW}impl{} {k}{part} {} {{\n    #[inline]\n    pub fn __al(&mut self) -> Self {{ ::core::mem::replace(self, {k}::__Bos(::core::marker::PhantomData)) }}\n    #[inline]\n    pub fn __bitti(&self) -> bool {{ ::core::matches!(self, {k}::__Bos(_)) }}\n    #[inline]\n    pub fn __birlestir<{l}>(self, __d: &{l} mut {x}) -> {n}{all} {{\n        match self {{\n{join}            {k}::__Bos(_) => ::core::unreachable!(),\n        }}\n    }}\n}}\n",
            decl(&less),
            wheres(&less),
            phantom(&names),
            decl(&self.gens),
            wheres(&self.gens),
            decl(&less),
            wheres(&less),
        ))
    }
}

/// Dosyanın modül yolu (`src/de/mod.rs` → `crate::de`).
fn module_of(dir: &Path, f: &Path) -> String {
    let rel = f.strip_prefix(dir.join("src")).unwrap_or(f).with_extension("");
    let mut out = "crate".to_string();
    let parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().to_string()).collect();
    for (i, p) in parts.iter().enumerate() {
        if i + 1 == parts.len() && (p == "mod" || i == 0 && (p == "lib" || p == "main")) {
            break;
        }
        out.push_str("::");
        out.push_str(p);
    }
    out
}

fn gather(w: &mut World, fi: usize, ts: TokenStream, module: &str) {
    let text = w.files[fi].text.clone();
    let t: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    while i < t.len() {
        if is_i(&t[i], "mod")
            && let Some(TokenTree::Ident(n)) = t.get(i + 1)
        {
            let mut vis = (start(&t[i]), start(&t[i]));
            if i > 0 && is_i(&t[i - 1], "pub") {
                vis = (start(&t[i - 1]), end(&t[i - 1]));
            } else if i > 1 && is_i(&t[i - 2], "pub") && group(&t[i - 1], Delimiter::Parenthesis).is_some() {
                vis = (start(&t[i - 2]), end(&t[i - 1]));
            }
            w.mods.push((format!("{module}::{n}"), fi, vis));
            let mut a = (0..i).rev().find(|&k| start(&t[k]) < vis.0).map_or(0, |k| k + 1);
            while a >= 2 && group(&t[a - 1], Delimiter::Bracket).is_some() && is_p(&t[a - 2], '#') {
                a -= 2;
                if let Some(g) = group(&t[a + 1], Delimiter::Bracket)
                    && g.stream().into_iter().next().is_some_and(|x| is_i(&x, "cfg"))
                {
                    w.gated_mods.entry(format!("{module}::{n}")).or_default().push_str(&g.to_string());
                }
            }
        }
        if is_i(&t[i], "mod")
            && let (Some(TokenTree::Ident(n)), Some(g)) = (t.get(i + 1), t.get(i + 2).and_then(|g| group(g, Delimiter::Brace)))
        {
            gather(w, fi, g.stream(), &format!("{module}::{n}"));
            i += 3;
            continue;
        }
        if is_i(&t[i], "macro_rules") {
            i += 4;
            continue;
        }
        if is_i(&t[i], "type")
            && let (Some(TokenTree::Ident(n)), Some(q)) = (t.get(i + 1), t.get(i + 2))
            && is_p(q, '=')
            && let Some(z) = (i..t.len()).find(|&z| is_p(&t[z], ';'))
        {
            w.aliases.insert((fi, n.to_string()), text[start(&t[i + 3])..end(&t[z - 1])].to_string());
        }
        if let Some((im, z)) = read_impl(&t, i) {
            if im.trait_name == "Drop"
                && let Some((n, _)) = path_of(&text[im.self_ty.0..im.self_ty.1])
            {
                w.drops.insert(n);
            }
            let path = &text[im.trait_path.0..im.trait_path.1];
            let gens = format!("<{}>", &text[im.generics.0..im.generics.1]);
            let mut g: syn::Generics = syn::parse_str(&gens).unwrap_or_default();
            g.where_clause = syn::parse_str::<syn::WhereClause>(text[im.wheres.0..im.wheres.1].trim_end_matches(',')).ok();
            let body: Vec<TokenTree> = im.body.stream().into_iter().collect();
            let mut assoc = HashMap::new();
            let mut raw_at = None;
            for k in 0..body.len() {
                if is_i(&body[k], "type")
                    && let Some(TokenTree::Ident(n)) = body.get(k + 1)
                    && let Some(e) = (k..body.len()).find(|&e| is_p(&body[e], ';'))
                    && let Some(q) = (k..e).find(|&q| is_p(&body[q], '='))
                {
                    let v = (start(&body[q + 1]), end(&body[e - 1]));
                    if n == "Raw" {
                        raw_at = Some(v);
                    }
                    assoc.insert(n.to_string(), text[v.0..v.1].to_string());
                }
            }
            let mut self_ty = text[im.self_ty.0..im.self_ty.1].to_string();
            let mut k = 0;
            while let Some(p) = self_ty.find("'_").filter(|p| !self_ty[p + 2..].starts_with(|c: char| c.is_alphanumeric() || c == '_')) {
                let n = format!("'__e{k}");
                self_ty.replace_range(p..p + 2, &n);
                if let Ok(l) = syn::parse_str::<syn::LifetimeParam>(&n) {
                    g.params.insert(k, syn::GenericParam::Lifetime(l));
                }
                k += 1;
            }
            w.imps.push(Imp {
                file: fi,
                module: module.to_string(),
                name: im.trait_name.clone(),
                life: lifetimes(path).first().cloned().unwrap_or_default(),
                gens: g,
                self_ty,
                assoc,
                methods: methods(im.body.stream()),
                end: im.span.1,
                raw_at,
                wraps: im.wraps,
                gate: String::new(),
                gated: {
                    let mut a = i;
                    let mut hit = false;
                    while a >= 2 && group(&t[a - 1], Delimiter::Bracket).is_some() && is_p(&t[a - 2], '#') {
                        hit |= group(&t[a - 1], Delimiter::Bracket).is_some_and(|g| g.stream().into_iter().next().is_some_and(|x| is_i(&x, "cfg")));
                        a -= 2;
                    }
                    hit
                },
            });
            i = z + 1;
            continue;
        }
        // Tipin kendi `impl`'i: yardımcılar.
        if is_i(&t[i], "impl")
            && let Some(z) = (i..t.len()).find(|&z| group(&t[z], Delimiter::Brace).is_some())
        {
            let from = if t.get(i + 1).is_some_and(|x| is_p(x, '<')) { close_angle(&t, i + 1).map_or(i + 1, |e| e + 1) } else { i + 1 };
            let stop = (from..z).find(|&k| is_i(&t[k], "where")).unwrap_or(z);
            if stop > from
                && let Some((base, _)) = path_of(&text[start(&t[from])..end(&t[stop - 1])])
                && let Some(g) = group(&t[z], Delimiter::Brace)
            {
                for m in methods(g.stream()) {
                    if m.body.is_some() && m.generics.iter().chain(&m.tail).any(|x| is_i(x, "Visitor")) {
                        w.helpers.push(Helper { file: fi, base: base.clone(), m });
                    }
                }
            }
            i = z + 1;
            continue;
        }
        if (is_i(&t[i], "struct") || is_i(&t[i], "enum"))
            && let Some(TokenTree::Ident(n)) = t.get(i + 1)
        {
            let is_enum = is_i(&t[i], "enum");
            let z = (i..t.len()).find(|&z| is_p(&t[z], ';') || group(&t[z], Delimiter::Brace).is_some()).unwrap_or(t.len() - 1);
            let src = &text[start(&t[i])..end(&t[z])];
            let fields = |f: &syn::Fields| -> (Vec<(String, String)>, bool) {
                let v = f
                    .iter()
                    .enumerate()
                    .map(|(i, x)| {
                        let ty = &x.ty;
                        (x.ident.as_ref().map_or(i.to_string(), |n| n.to_string()), quote::quote!(#ty).to_string())
                    })
                    .collect();
                (v, matches!(f, syn::Fields::Named(_)))
            };
            let parsed = if is_enum {
                syn::parse_str::<syn::ItemEnum>(src).ok().map(|e| {
                    let arms = e
                        .variants
                        .iter()
                        .map(|v| {
                            let cfg: String = v.attrs.iter().filter(|a| a.path().is_ident("cfg")).map(|a| quote::quote!(#a).to_string()).collect();
                            let (f, b) = fields(&v.fields);
                            (v.ident.to_string(), cfg, f, b)
                        })
                        .collect();
                    (e.generics, arms)
                })
            } else {
                syn::parse_str::<syn::ItemStruct>(src).ok().map(|s| {
                    let (f, b) = fields(&s.fields);
                    (s.generics, vec![(String::new(), String::new(), f, b)])
                })
            };
            if let Some((gens, arms)) = parsed {
                let mut vis = (start(&t[i]), start(&t[i]));
                if i > 0 && is_i(&t[i - 1], "pub") {
                    vis = (start(&t[i - 1]), end(&t[i - 1]));
                } else if i > 1 && is_i(&t[i - 2], "pub") && group(&t[i - 1], Delimiter::Parenthesis).is_some() {
                    vis = (start(&t[i - 2]), end(&t[i - 1]));
                }
                let mut a = (0..i).rev().find(|&k| start(&t[k]) < vis.0).map_or(0, |k| k + 1);
                while a >= 2 && group(&t[a - 1], Delimiter::Bracket).is_some() && is_p(&t[a - 2], '#') {
                    a -= 2;
                }
                let attrs = t.get(a).map_or(String::new(), |x| text[start(x).min(vis.0)..vis.0].to_string());
                w.defs.push(Def { file: fi, module: module.to_string(), name: n.to_string(), gens, arms, end: end(&t[z]), vis, drops: false, attrs });
            }
            i = z + 1;
            continue;
        }
        i += 1;
    }
}

/// Yazma tarafında bir parça tipi nasıl tutulur.
enum Kind {
    Own,
    Never(String),
    Held(String),
    /// Tanımın sırası, `Kalan`'ın tipi.
    Split(usize, String),
}

enum Group {
    SerBorrowed { imp: usize, x: String, kinds: Vec<Kind>, gens: syn::Generics },
    SerOwned { imp: usize, kinds: Vec<Kind> },
    DeBorrowed { imp: usize, x: String, gens: syn::Generics, parts: Vec<Part>, key: Option<(usize, usize)> },
    DeOwned { imps: Vec<usize>, parts: Vec<Part>, life: String },
}

/// Okuma tarafında bir parça tipi: uygulamaları ve nasıl tutulduğu.
struct Part {
    tag: String,
    ty: String,
    /// Ödünç: tanım ve `Kalan`'ın `Raw` parametreleriyle yazılmış tipi. `None`: `&mut X`'in kendisi ya da sahipli tip.
    split: Option<(usize, String)>,
    own: bool,
    imps: BTreeMap<&'static str, usize>,
    /// Kendi genel parametresi olan kol tipi (`UnitOnly<E>`): `Raw`'a bağlanmaz, `Host`/`Seed` ile çağrılır.
    loose: bool,
}

/// Kullanılan bir metodun düz yoldaki hâli için anahtar: dosya, gövdenin yeri, 1: `__grab_` kopyasında, 2: ikinci deneme
/// (serde'nin hazır okuyucusu, `Ready::feed`).
type Unit = (usize, usize, u8);

struct Out {
    edits: Vec<Vec<Edit>>,
    /// Aynı yere gelen üretilmiş kod sırayla.
    after: BTreeMap<(usize, usize), String>,
    done: HashSet<(usize, usize)>,
}

impl Imp {
    /// Hata tipinin son adı.
    fn error(&self) -> String {
        self.assoc.get("Error").map(|e| unself(e, &self.assoc, &self.self_ty)).and_then(|e| path_of(&e)).map(|p| p.0).unwrap_or_default()
    }
}

impl World {
    fn def(&self, name: &str, near: usize) -> Option<usize> {
        let all: Vec<usize> = (0..self.defs.len()).filter(|&i| self.defs[i].name == name).collect();
        all.iter().copied().find(|&i| self.defs[i].file == near).or(if all.len() == 1 { all.first().copied() } else { None })
    }

    /// Bu dosyada bu adla anılan tip: aynı dosyadaki, ya da crate'te tek olan ve takma adı bulunmayan.
    fn named(&self, name: &str, near: usize) -> Option<usize> {
        let d = self.def(name, near)?;
        (self.defs[d].file == near || !self.aliases.keys().any(|(_, a)| a == name)).then_some(d)
    }

    /// `f` dosyasında geçen `name`, `near` dosyasındaki aynı adlı tip olabilir mi: ad crate'te tekse evet, değilse
    /// ancak aynı dosyada.
    fn same(&self, name: &str, f: usize, near: usize) -> bool {
        f == near || self.defs.iter().filter(|d| d.name == name).count() < 2
    }

    fn plan(&self) -> (Vec<Group>, Vec<String>) {
        let mut groups = vec![];
        let mut notes = vec![];
        let mut owned: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (n, im) in self.imps.iter().enumerate() {
            if im.raw_at.is_none() || !(im.name == "Serializer" || im.name == "Deserializer") {
                continue;
            }
            if im.gated {
                notes.push(format!("`{}`: bir özelliğe bağlı", im.self_ty));
                continue;
            }
            if im.wraps {
                notes.push(format!("`{}`: başka bir biçimi sarıyor", im.self_ty));
                continue;
            }
            let b = borrowed(&im.self_ty);
            if im.name == "Serializer" {
                match self.plan_ser(n, b) {
                    Ok(g) => groups.push(g),
                    Err(e) => notes.push(format!("`{}` (yazma): {e}", im.self_ty)),
                }
            } else if let Some((l, x)) = b {
                groups.push(self.plan_de(n, &l, x));
            } else {
                let lifes = lifetimes(&im.self_ty);
                let args = param_names(&im.gens);
                if im.self_ty.trim_start().starts_with('&') || lifes.iter().any(|l| *l != im.life) || args.iter().any(|a| *a != im.life) {
                    if groups.iter().any(|g| matches!(g, Group::DeBorrowed { key: Some((k, _)), .. } if *k == n)) {
                        continue;
                    }
                    notes.push(format!("`{}` (okuma): kendi genel parametresi ya da ek ömrü var", im.self_ty));
                } else if path_of(&im.self_ty).and_then(|p| self.named(&p.0, im.file)).is_none() {
                    notes.push(format!("`{}` (okuma): tipi başka yerde tanımlı", im.self_ty));
                } else if path_of(&im.self_ty).is_some_and(|p| p.1.iter().any(|a| !a.starts_with('\''))) {
                    notes.push(format!("`{}` (okuma): genel bir tipin tek biçimi", im.self_ty));
                } else {
                    owned.entry(im.gate.clone() + "|" + &im.error()).or_default().push(n);
                }
            }
        }
        for (_, imps) in owned {
            let life = self.imps[imps[0]].life.clone();
            let (gate, error) = (&self.imps[imps[0]].gate, self.imps[imps[0]].error());
            let mut parts: Vec<Part> = vec![];
            for (n, im) in self.imps.iter().enumerate() {
                let Some(tr) = ACCESS.iter().find(|a| **a == im.name) else { continue };
                if im.wraps
                    || im.gated
                    || im.gate != *gate
                    || im.error() != error
                    || borrowed(&im.self_ty).is_some()
                    || im.self_ty.trim_start().starts_with('&')
                    || param_names(&im.gens).iter().any(|p| *p != im.life)
                {
                    continue;
                }
                let Some((base, args)) = path_of(&im.self_ty) else { continue };
                let Some(d) = self.named(&base, im.file) else { continue };
                let ty = format!("{}{}", self.defs[d].full(), angle(&args.iter().map(|a| if a.starts_with('\'') { life.clone() } else { a.clone() }).collect::<Vec<_>>()));
                match parts.iter_mut().find(|p| p.ty == ty) {
                    Some(p) => drop(p.imps.insert(tr, n)),
                    None => parts.push(Part { tag: format!("P{}", parts.len()), ty, split: None, own: false, imps: BTreeMap::from([(*tr, n)]), loose: false }),
                }
            }
            // Kol tipi listede yoksa (`UnitOnly<Self::Error>`) anahtarın kendisinden anılır.
            for k in 0..parts.len() {
                let Some(&n) = parts[k].imps.get("EnumAccess") else { continue };
                let im = &self.imps[n];
                let Some((v, _)) = im.assoc.get("Variant").and_then(|v| path_of(&unself(v, &im.assoc, &im.self_ty))) else { continue };
                let known = parts.iter().any(|p| p.imps.get("VariantAccess").is_some_and(|&a| path_of(&self.imps[a].self_ty).is_some_and(|q| q.0 == v)));
                let imp = (0..self.imps.len()).find(|&a| self.imps[a].name == "VariantAccess" && path_of(&self.imps[a].self_ty).is_some_and(|q| q.0 == v));
                if let (false, Some(a)) = (known, imp) {
                    let serde = &self.files[im.file].serde;
                    let ty = format!("<{} as {serde}::de::EnumAccess<{}>>::Variant", parts[k].ty, if life.is_empty() { "'de" } else { &life });
                    parts.push(Part { tag: format!("P{}", parts.len()), ty, split: None, own: false, imps: BTreeMap::from([("VariantAccess", a)]), loose: true });
                }
            }
            groups.push(Group::DeOwned { imps, parts, life });
        }
        (groups, notes)
    }

    fn plan_ser(&self, n: usize, b: Option<(String, String)>) -> Result<Group, String> {
        let im = &self.imps[n];
        let life = b.as_ref().map(|b| b.0.clone()).unwrap_or_default();
        if b.is_none() && (!im.gens.params.is_empty() || !lifetimes(&im.self_ty).is_empty() || im.self_ty.contains('&')) {
            return Err("değeri ödünç alıp tüketiyor (kendi ömrü ya da genel parametresi var)".into());
        }
        if !life.is_empty() && im.assoc.get("Ok").is_some_and(|o| lifetimes(o).contains(&life)) {
            return Err("sonucu ödünç".into());
        }
        let mut kinds = vec![];
        for (_, tr, _) in KINDS {
            let ty = im.assoc.get(tr).ok_or("parça tipi yok")?;
            let ty = unself(ty, &im.assoc, &im.self_ty);
            if borrowed(&ty).is_some() {
                kinds.push(Kind::Own);
                continue;
            }
            let ty = self.aliases.get(&(im.file, ty.trim().to_string())).cloned().unwrap_or(ty);
            let (base, args) = path_of(&ty).ok_or_else(|| format!("`{ty}` okunamadı"))?;
            if base == "Impossible" {
                kinds.push(Kind::Never(ty));
                continue;
            }
            if b.is_some()
                && let Some(d) = self.def(&base, im.file)
                && let Some((q, _)) = self.defs[d].reborrow()
            {
                let names = param_names(&self.defs[d].gens);
                // Yazılmamış ömür argümanları (`Compound<W, F>`) da olabilir.
                let lt = names.iter().filter(|n| n.starts_with('\'')).count();
                let given = args.iter().filter(|a| a.starts_with('\'')).count();
                let less: Vec<String> = if given == lt {
                    names.iter().zip(&args).filter(|(n, _)| **n != q).map(|(_, a)| a.clone()).collect()
                } else {
                    args.iter().filter(|a| !a.starts_with('\'')).cloned().collect()
                };
                kinds.push(Kind::Split(d, format!("{}{}", self.defs[d].rest(), angle(&less))));
                continue;
            }
            if lifetimes(&ty).iter().any(|l| *l == life || l == "'_") {
                return Err(format!("`{ty}` ayrılamıyor"));
            }
            kinds.push(Kind::Held(ty));
        }
        Ok(match b {
            Some((l, x)) => Group::SerBorrowed { imp: n, x, kinds, gens: without(&im.gens, &l) },
            None => Group::SerOwned { imp: n, kinds },
        })
    }

    fn plan_de(&self, n: usize, life: &str, x: String) -> Group {
        let im = &self.imps[n];
        let gens = without(&im.gens, life);
        let (base, xargs) = path_of(&x).unwrap_or_default();
        let mut parts: Vec<Part> = vec![];
        for (k, a) in self.imps.iter().enumerate() {
            let Some(tr) = ACCESS.iter().find(|t| **t == a.name) else { continue };
            if a.wraps || a.gated || !self.same(&base, a.file, im.file) {
                continue;
            }
            // `X`'in kendisi kol olabilir (yaml: `VariantAccess for DeserializerFromEvents`).
            let whole = a.name == "VariantAccess" && borrowed(&a.self_ty).is_none() && path_of(&a.self_ty).is_some_and(|p| p.0 == base);
            let (ty, split, own) = if whole {
                (x.clone(), None, false)
            } else if let Some((_, y)) = borrowed(&a.self_ty) {
                if path_of(&y).is_none_or(|p| p.0 != base) {
                    continue;
                }
                (String::new(), None, true)
            } else {
                let Some((b, _)) = path_of(&a.self_ty) else { continue };
                let Some(d) = self.def(&b, a.file) else { continue };
                match self.defs[d].reborrow() {
                    Some((q, y)) => {
                        let Some((yb, yargs)) = path_of(&y) else { continue };
                        if yb != base || yargs.len() != xargs.len() {
                            continue;
                        }
                        let map: HashMap<String, String> = yargs.iter().cloned().zip(xargs.iter().cloned()).collect();
                        let names: Vec<String> = param_names(&self.defs[d].gens).into_iter().filter(|n| *n != q).collect();
                        let Some(args) = names.iter().map(|n| map.get(n).cloned()).collect::<Option<Vec<_>>>() else { continue };
                        (b, Some((d, format!("{}{}", self.defs[d].rest(), angle(&args)))), false)
                    }
                    None if self.defs[d].gens.params.is_empty() && a.name == "VariantAccess" => (self.defs[d].full(), None, false),
                    None => continue,
                }
            };
            match parts.iter_mut().find(|p| p.ty == ty && p.own == own) {
                Some(p) => drop(p.imps.insert(tr, k)),
                None => parts.push(Part {
                    tag: format!("P{}", parts.len()),
                    loose: split.is_none() && split_none_loose(&ty, own, &base, &xargs),
                    ty,
                    split,
                    own,
                    imps: BTreeMap::from([(*tr, k)]),
                }),
            }
        }
        let key = (0..self.imps.len()).find_map(|k| {
            Some((k, self.key_of(k)?)).filter(|(_, d)| self.defs[*d].file == im.file && self.defs[*d].reborrow().and_then(|(_, y)| path_of(&y)).is_some_and(|p| p.0 == base))
        });
        Group::DeBorrowed { imp: n, x, gens, parts, key }
    }

    /// `struct MapKey<'a, R> { de: &'a mut X<R> }` gibi, `X`'ten başka bir şey tutmayan okuyucunun tanımı.
    fn key_of(&self, n: usize) -> Option<usize> {
        let im = &self.imps[n];
        if im.name != "Deserializer" || im.gated || im.wraps || im.raw_at.is_none() || borrowed(&im.self_ty).is_some() {
            return None;
        }
        let d = self.named(&path_of(&im.self_ty)?.0, im.file)?;
        let def = &self.defs[d];
        (def.arms.len() == 1 && def.arms[0].0.is_empty() && def.arms[0].2.len() == 1 && !def.drops && def.reborrow().is_some()).then_some(d)
    }
}

/// `&mut X` tutmayan ayrı kol tipi: `X`'in parametreleri onda yoksa `Raw`'a bağlanamaz.
fn split_none_loose(ty: &str, own: bool, base: &str, xargs: &[String]) -> bool {
    !own && !xargs.is_empty() && path_of(ty).is_none_or(|p| p.0 != base)
}

/// Düz yola alınan gövde: işaretler arasında, hata yerini bulmak için.
fn mark(u: Unit) -> (String, String) {
    let id = format!("{}.{}.{}", u.0, u.1, u.2);
    (format!("/*r2r<{id}*/"), format!("/*r2r>{id}*/"))
}

struct Render<'w> {
    w: &'w World,
    back: &'w HashSet<Unit>,
    out: Out,
    /// Bu turda düz yola alınan okuma metotları.
    seen: HashSet<Unit>,
}

/// Okuma gövdelerinde parçalar `Raw`'a nasıl verilir.
struct DeMode<'a> {
    /// `visitor.visit_seq(&mut ad)`: parça sonra da kullanılır; (`seq`/`map`, ziyaretçi, ad).
    lent: &'a dyn Fn(&str, &str, &str) -> String,

    /// `visit_seq(E)` → (`Raw`, durum) çifti veren ifade.
    pair: &'a dyn Fn(&str) -> String,
    /// `visit_some(E)`'nin argümanı.
    one: &'a dyn Fn(&str) -> String,
    helpers: &'a HashSet<String>,
    /// Durumda yeri olan parça tipleri. Başkası (`RangeMapAccess`, başka crate'in `SpannedDeserializer`'ı) gelirse yalnız o
    /// çağrı `Host` ile gider.
    known: &'a HashSet<String>,
}

impl Render<'_> {
    /// Düz yolda olmayan okuma metotları `bicim`'in yazdığı gibi kalır. Ziyaretçiyi olduğu gibi devreden (`visitor.0`)
    /// metot, devrettiği biçimin `Raw`'ı değişince derlenmez; o zaman geri dönenler gibi sarmalanmışını verir.
    fn rest(&mut self) {
        for im in self.w.imps.iter().filter(|i| DE.contains(&i.name.as_str())) {
            let f = &self.w.files[im.file];
            for m in &im.methods {
                let Some(body) = &m.body else { continue };
                let (a, z) = inner(body);
                let u = (im.file, a, 0);
                let text = &f.text[a..z];
                if self.seen.contains(&u) || !text.contains(".0") {
                    continue;
                }
                let mut edits = vec![];
                for name in shadows(text, "= ", "::de::Host(") {
                    if self.back.contains(&u) {
                        let from = format!("{name}.0");
                        edits.extend(text.match_indices(&from).map(|(p, _)| (a + p + name.len(), a + p + from.len(), String::new())));
                    }
                }
                let (h, t) = mark(u);
                edits.push((a, a, h));
                edits.push((z, z, t));
                self.out.edits[im.file].extend(edits);
            }
        }
    }
    fn edit(&mut self, file: usize, e: Edit) {
        self.out.edits[file].push(e);
    }
    fn after(&mut self, file: usize, at: usize, code: &str) {
        self.out.after.entry((file, at)).or_default().push_str(code);
    }
    fn set_raw(&mut self, imp: usize, raw: &str) -> bool {
        let im = &self.w.imps[imp];
        let Some((a, z)) = im.raw_at else { return true };
        if !self.out.done.insert((im.file, a)) {
            return false;
        }
        self.edit(im.file, (a, z, raw.to_string()));
        true
    }
    fn split(&mut self, d: usize) {
        let def = &self.w.defs[d];
        self.open_module(&def.module);
        if self.out.done.insert((def.file, def.end)) {
            if def.drops {
                // Kopyalanacak yerel alan tipleri (`enum State`, `Option<RangeCompound>`) `Clone` ister; onların alanları da.
                let mut todo: Vec<usize> = vec![d];
                while let Some(d) = todo.pop() {
                    let def = &self.w.defs[d];
                    for (_, ty) in def.arms.iter().flat_map(|a| &a.2).filter(|(_, t)| borrowed(t).is_none()) {
                        for k in (0..self.w.defs.len()).filter(|&k| self.w.defs[k].file == def.file && has_ident(ty, &self.w.defs[k].name)) {
                            let t = &self.w.defs[k];
                            if !t.attrs.contains("Clone") && self.out.done.insert((t.file, t.vis.0)) {
                                self.edit(t.file, (t.vis.0, t.vis.0, "#[derive(Clone)] ".into()));
                                todo.push(k);
                            }
                        }
                    }
                }
            }
            if let Some(code) = def.split_code() {
                self.after(def.file, def.end, &code);
            }
        }
    }
    /// Modülün yolundaki her basamak crate'in içinden görünür olur.
    fn open_module(&mut self, module: &str) {
        for (path, file, v) in &self.w.mods {
            if module != path && !module.starts_with(&format!("{path}::")) {
                continue;
            }
            let vis = self.w.files[*file].text[v.0..v.1].replace(' ', "");
            if vis != "pub" && vis != "pub(crate)" && self.out.done.insert((*file, v.0)) {
                self.edit(*file, (v.0, v.1, if v.0 == v.1 { "pub(crate) ".into() } else { "pub(crate)".into() }));
            }
        }
    }

    /// Tip başka modülden adıyla anılacak: en az `pub(crate)`.
    fn open(&mut self, name: &str, near: usize) {
        if let Some(d) = self.w.def(name, near) {
            let def = &self.w.defs[d];
            self.open_module(&def.module);
            let text = &self.w.files[def.file].text[def.vis.0..def.vis.1];
            if !matches!(text.replace(' ', "").as_str(), "pub" | "pub(crate)") && self.out.done.insert((def.file, def.vis.0)) {
                let v = def.vis;
                self.edit(def.file, (v.0, v.1, if v.0 == v.1 { "pub(crate) ".into() } else { "pub(crate)".into() }));
            }
        }
    }

    /// Yazma gövdeleri: `ByRef` gölgesi kalkar, `value.serialize(E)` → `value.emit_raw(E)`.
    fn ser_body(&mut self, imp: usize, wrap: Option<&str>) {
        let w = self.w;
        let im = &w.imps[imp];
        let f = &w.files[im.file];
        for m in &im.methods {
            let Some(body) = &m.body else { continue };
            let u = (im.file, body.span_open().byte_range().end, 0);
            let text = &f.text[u.1..body.span_close().byte_range().start];
            if self.back.contains(&u) || m.name.starts_with("collect_") || !text.contains("::ser::ByRef(") {
                continue;
            }
            let mut edits = vec![];
            for name in shadows(text, "= &", "::ser::ByRef(") {
                let s = format!(" let {name} = &{}::ser::ByRef({name});", f.serde);
                let mut from = u.1;
                if let Some(p) = text.find(&s) {
                    from = u.1 + p + s.len();
                    edits.push((u.1 + p, from, format!(" use {}::ser::Emit as _;", f.serde)));
                }
                emit_calls(body.stream(), &name, wrap, &f.serde, &Site { file: im.file, from, copy: false, back: self.back }, &mut edits);
            }
            let (a, z) = mark(u);
            edits.push((u.1, u.1, a));
            edits.push((u.1 + text.len(), u.1 + text.len(), z));
            self.out.edits[im.file].extend(edits);
        }
    }

    /// Okuma gövdeleri: `Host` gölgesi kalkar, her kullanım kendi karşılığını alır.
    fn de_body(&mut self, file: usize, m: &Method, mode: &DeMode) {
        let f = &self.w.files[file];
        let Some(body) = &m.body else { return };
        let u = (file, body.span_open().byte_range().end, 0);
        let text = &f.text[u.1..body.span_close().byte_range().start];
        if self.back.contains(&u) {
            return;
        }
        self.seen.insert(u);
        let mut edits = vec![];
        for name in shadows(text, "= ", "::de::Host(") {
            let s = format!(" let {name} = {}::de::Host({name});", f.serde);
            if let Some(p) = text.find(&s) {
                edits.push((u.1 + p, u.1 + p + s.len(), String::new()));
                visitor_uses(body.stream(), &name, u.1 + p + s.len(), mode, f, &Site { file, from: 0, copy: false, back: self.back }, &mut edits);
            }
        }
        if edits.is_empty() {
            return;
        }
        let (a, z) = mark(u);
        edits.push((u.1, u.1, a));
        edits.push((u.1 + text.len(), u.1 + text.len(), z));
        self.out.edits[file].extend(edits);
    }

    /// Yardımcı metot: `V: Visitor<'de>` → `V: Accept<'de, Raw>`; geri dönmüşse eski hâli kalır.
    fn helper(&mut self, h: &Helper, raw: &str, mode: &DeMode) {
        let f = &self.w.files[h.file];
        let Some(body) = &h.m.body else { return };
        let u = (h.file, body.span_open().byte_range().end, 0);
        let mut edits = vec![];
        for (who, b) in bounds(&h.m) {
            let Some((a, z)) = find_bound(b, "Visitor") else { continue };
            edits.push((start(&b[a]), end(&b[z]), format!("{}::de::Accept", f.serde)));
            if let Some(last) = b.get(z + 2..).and_then(|r| split_commas(r).first().and_then(|p| p.get(1)).cloned()) {
                edits.push((end(&last), end(&last), format!(", {raw}")));
            }
            for (name, _) in arg_of(&h.m.args, &who) {
                visitor_uses(body.stream(), &name, u.1, mode, f, &Site { file: h.file, from: 0, copy: false, back: self.back }, &mut edits);
            }
        }
        self.seen.insert(u);
        let (a, z) = mark(u);
        let last = body.span_close().byte_range().start;
        edits.push((u.1, u.1, a));
        edits.push((last, last, z));
        self.out.edits[h.file].extend(edits);
    }

    /// `next_element_seed` gibi bir metodun `T: Grab` isteyen kopyası (`__grab_..`); tip kendi `impl`'inde.
    fn grab_copy(&mut self, imp: usize, name: &str, raw: &str, one: &dyn Fn(&str) -> String, key: Option<&str>) -> bool {
        let im = &self.w.imps[imp];
        let f = &self.w.files[im.file];
        let Some(m) = im.methods.iter().find(|m| m.name == name) else { return false };
        let Some(body) = &m.body else { return false };
        let u = (im.file, body.span_open().byte_range().end, 1);
        if self.back.contains(&u) {
            return false;
        }
        let own = borrowed(&im.self_ty);
        let from = m.generics.first().map(start).unwrap_or(m.args.span_open().byte_range().start);
        let to = body.span_close().byte_range().end;
        let mut edits: Vec<Edit> = vec![];
        for (who, b) in bounds(m) {
            let Some((a, z)) = find_bound(b, "DeserializeSeed") else { continue };
            let e = if b.get(z + 1).is_some_and(|t| is_p(t, '<')) { close_angle(b, z + 1).unwrap_or(z) } else { z };
            edits.push((start(&b[a]), end(&b[e]), format!("{}::de::Grab<{}, {raw}>", f.serde, im.life)));
            for (seed, _) in arg_of(&m.args, &who) {
                seed_calls(body.stream(), &seed, one, key, f, &Site { file: im.file, from: u.1, copy: true, back: self.back }, &mut edits);
            }
        }
        let args: Vec<TokenTree> = m.args.stream().into_iter().collect();
        let mut gens_open = String::new();
        let (decl_, ty) = match &own {
            // `(self, ..)` → `(&'a mut self, ..)`; `&mut self` alan metot `&mut &mut X` ister, kopyalanamaz.
            Some((l, x)) => {
                let k = if args.first().is_some_and(|t| is_i(t, "mut")) { 1 } else { 0 };
                if !args.get(k).is_some_and(|t| is_i(t, "self")) {
                    // `&mut self`, `Self = &mut X`: gövdede `**self` → `*self`.
                    derefs(body.stream(), &mut edits);
                    return self.grab_out(imp, m, name, u, (from, to), edits, (without(&im.gens, l), x.clone()), "");
                }
                let l2 = if l.is_empty() { "'__a".to_string() } else { l.clone() };
                edits.push((start(&args[0]), end(&args[k]), format!("&{l2} mut self")));
                gens_open = format!("{l2}, ");
                (without(&im.gens, l), x.clone())
            }
            None => (im.gens.clone(), im.self_ty.clone()),
        };
        self.grab_out(imp, m, name, u, (from, to), edits, (decl_, ty), &gens_open)
    }

    #[allow(clippy::too_many_arguments)]
    fn grab_out(
        &mut self,
        imp: usize,
        m: &Method,
        name: &str,
        u: Unit,
        (from, to): (usize, usize),
        mut edits: Vec<Edit>,
        (decl_, ty): (syn::Generics, String),
        gens_open: &str,
    ) -> bool {
        let im = &self.w.imps[imp];
        let f = &self.w.files[im.file];
        let mut assoc = im.assoc.clone();
        assoc.remove("Raw");
        for v in assoc.values_mut() {
            *v = unself(v, &im.assoc, &im.self_ty);
        }
        self_names(&toks_of(m), &assoc, &mut edits);
        let (a, z) = mark(u);
        edits.push((u.1, u.1, format!("{a} #[allow(unused_imports)] use {0}::de::{{DeserializeSeed as _, Grab as _}}; ", f.serde)));
        edits.push((to - 1, to - 1, z));
        let code = apply(&f.text[from..to], edits.into_iter().map(|(a, z, s)| (a - from, z - from, s)).collect());
        // `where` içindeki `Self::..` yok; genel parametreler olduğu gibi.
        let code = format!("\n{ALLOW}impl{} {ty} {} {{\n    #[inline]\n    pub fn __grab_{name}<{gens_open}{code}\n}}\n", decl(&decl_), wheres(&decl_));
        self.after(im.file, im.end, &code);
        true
    }
}

fn toks_of(m: &Method) -> Vec<TokenTree> {
    let mut v = m.generics.clone();
    v.push(TokenTree::Group(m.args.clone()));
    v.extend(m.tail.iter().cloned());
    if let Some(b) = &m.body {
        v.push(TokenTree::Group(b.clone()));
    }
    v
}

fn self_names(ts: &[TokenTree], assoc: &HashMap<String, String>, edits: &mut Vec<Edit>) {
    for i in 0..ts.len() {
        if is_i(&ts[i], "Self")
            && ts.get(i + 1).is_some_and(|t| is_p(t, ':'))
            && let Some(TokenTree::Ident(n)) = ts.get(i + 3)
            && let Some(v) = assoc.get(&n.to_string())
        {
            edits.push((start(&ts[i]), end(&ts[i + 3]), v.clone()));
        }
        if let TokenTree::Group(g) = &ts[i] {
            self_names(&g.stream().into_iter().collect::<Vec<_>>(), assoc, edits);
        }
    }
}

/// Gövdenin başındaki gölgelerin adları.
fn shadows(text: &str, eq: &str, call: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(p) = rest.find(" let ") {
        rest = &rest[p + 5..];
        let Some((name, tail)) = rest.split_once(' ') else { break };
        if tail.starts_with(eq) && tail.split(';').next().is_some_and(|s| s.ends_with(&format!("{call}{name})"))) {
            out.push(name.to_string());
        } else {
            break;
        }
    }
    out
}

fn inner(g: &proc_macro2::Group) -> (usize, usize) {
    (g.span_open().byte_range().end, g.span_close().byte_range().start)
}

/// `yol::f(ad, E)`'de yolun başı.
fn path_start(ts: &[TokenTree], mut i: usize) -> usize {
    while i >= 2 && is_p(&ts[i - 1], ':') && is_p(&ts[i - 2], ':') {
        i -= 2;
        if i >= 1 && matches!(&ts[i - 1], TokenTree::Ident(_)) {
            i -= 1;
        }
    }
    i
}

/// Tek bir kullanım: hata verirse yalnız o yedek yola döner.
struct Site<'a> {
    file: usize,
    /// Gölgenin bittiği yer; öncesi atlanır.
    from: usize,
    copy: bool,
    back: &'a HashSet<Unit>,
}
impl Site<'_> {
    /// `a..z` arasını işaretler; dönmüş mü.
    fn mark(&self, a: usize, z: usize, edits: &mut Vec<Edit>) -> bool {
        self.stage(a, z, false, edits) == 2
    }
    /// 0: ilk hâli, 1: hazır okuyucu olarak, 2: yedek yol.
    fn stage(&self, a: usize, z: usize, ready: bool, edits: &mut Vec<Edit>) -> u8 {
        let mut u = (self.file, a, self.copy as u8);
        let mut k = if self.back.contains(&u) { 2 } else { 0 };
        if k == 2 && ready {
            u.2 |= 2;
            k = if self.back.contains(&u) { 2 } else { 1 };
        }
        let (h, t) = mark(u);
        edits.push((a, a, h));
        edits.push((z, z, t));
        k
    }
}

/// `value`'nun gövdedeki her kullanımı.
fn emit_calls(ts: TokenStream, name: &str, wrap: Option<&str>, serde: &str, site: &Site, edits: &mut Vec<Edit>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    while i < t.len() {
        if let TokenTree::Group(g) = &t[i] {
            // `Serialize::serialize(value, E)`
            if i > 1 && is_i(&t[i - 1], "serialize") && is_p(&t[i - 2], ':') && g.delimiter() == Delimiter::Parenthesis {
                let args: Vec<TokenTree> = g.stream().into_iter().collect();
                let parts = split_commas(&args);
                if parts.len() == 2 && parts[0].len() == 1 && is_i(&parts[0][0], name) {
                    let from = start(&t[path_start(&t, i - 1)]);
                    if site.mark(from, end(&t[i]), edits) {
                        edits.push((start(&parts[0][0]), end(&parts[0][0]), format!("&{serde}::ser::ByRef({name})")));
                    } else {
                        edits.push((from, end(&t[i - 1]), format!("{serde}::ser::Emit::emit_raw")));
                        wrap_arg(start(&parts[1][0]), end(&parts[1][parts[1].len() - 1]), wrap, edits);
                    }
                    i += 1;
                    continue;
                }
            }
            emit_calls(g.stream(), name, wrap, serde, site, edits);
            i += 1;
            continue;
        }
        if !is_i(&t[i], name)
            || start(&t[i]) < site.from
            || i > 0 && is_p(&t[i - 1], '.')
            || t.get(i + 1).is_some_and(|x| is_p(x, ':')) && !t.get(i + 2).is_some_and(|x| is_p(x, ':'))
        {
            i += 1;
            continue;
        }
        // `let value = value.serialize(..)?;`: sonrası başka bir değer.
        if i > 0 && (is_i(&t[i - 1], "let") || is_i(&t[i - 1], "mut")) {
            let z = (i..t.len()).find(|&z| is_p(&t[z], ';')).unwrap_or(t.len());
            emit_calls(t[i + 1..z].iter().cloned().collect(), name, wrap, serde, site, edits);
            return;
        }
        if t.get(i + 1).is_some_and(|x| is_p(x, '.'))
            && t.get(i + 2).is_some_and(|x| is_i(x, "serialize"))
            && let Some(g) = t.get(i + 3).and_then(|x| group(x, Delimiter::Parenthesis))
        {
            if site.mark(start(&t[i]), end(&t[i + 3]), edits) {
                edits.push((start(&t[i]), end(&t[i]), format!("{serde}::ser::ByRef({name})")));
            } else {
                edits.push((start(&t[i + 2]), end(&t[i + 2]), "emit_raw".into()));
                let (a, z) = inner(g);
                wrap_arg(a, z, wrap, edits);
            }
            i += 4;
            continue;
        }
        if site.mark(start(&t[i]), end(&t[i]), edits) {
            edits.push((start(&t[i]), end(&t[i]), format!("(&{serde}::ser::ByRef({name}))")));
        }
        i += 1;
    }
}

/// `**self` → `*self`.
fn derefs(ts: TokenStream, edits: &mut Vec<Edit>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    for i in 0..t.len() {
        if let TokenTree::Group(g) = &t[i] {
            derefs(g.stream(), edits);
        } else if i > 1 && is_i(&t[i], "self") && is_p(&t[i - 1], '*') && is_p(&t[i - 2], '*') {
            edits.push((start(&t[i - 2]), end(&t[i - 2]), String::new()));
        }
    }
}

fn wrap_arg(a: usize, z: usize, wrap: Option<&str>, edits: &mut Vec<Edit>) {
    if let Some(w) = wrap {
        edits.push((a, a, format!("&mut {w}::of(")));
        edits.push((z, z, ")".into()));
    }
}

/// serde'nin tek bir metin, bayt ya da sayı veren okuyucusu olabilir mi.
fn is_ready(arg: &str) -> bool {
    arg.ends_with(".into_deserializer()")
        || arg.ends_with(')')
            && head_of(arg)
                .and_then(|h| h.strip_suffix("Deserializer").map(str::to_string))
                .is_some_and(|h| ["Str", "BorrowedStr", "String", "Bytes", "BorrowedBytes", "U8", "U16", "U32", "U64", "Usize"].contains(&h.as_str()))
}

/// `seed`'in gövdedeki `deserialize` çağrıları.
fn seed_calls(ts: TokenStream, name: &str, one: &dyn Fn(&str) -> String, key: Option<&str>, f: &Src, site: &Site, edits: &mut Vec<Edit>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    let grab = |arg: &str| match key {
        Some(k) if head_of(arg).as_deref() == Some(k) => format!("{}::de::Grab::grab_key({name}, (\u{1}).__anahtar())", f.serde),
        _ => format!("{}::de::Grab::grab({name}, {})", f.serde, one("\u{1}")),
    };
    // Argümanın içindeki düzeltmeler (`Self`, `**self`) kalsın diye yalnız çevresi yazılır.
    let around = |(from, to): (usize, usize), (a, z): (usize, usize), code: String, edits: &mut Vec<Edit>| {
        let (pre, post) = code.split_once('\u{1}').unwrap_or((&code, ""));
        edits.push((from, a, pre.to_string()));
        edits.push((z, to, post.to_string()));
    };
    let feed = || format!("{}::de::Ready::feed(\u{1}, {name})", f.serde);
    for i in 0..t.len() {
        let TokenTree::Group(g) = &t[i] else {
            // Başka bir yere verilen tohum.
            if is_i(&t[i], name) && !(i > 0 && is_p(&t[i - 1], '.')) && !t.get(i + 1).is_some_and(|x| is_p(x, '.')) && site.mark(start(&t[i]), end(&t[i]), edits) {
                edits.push((start(&t[i]), end(&t[i]), format!("{}::de::Seed({name})", f.serde)));
            }
            continue;
        };
        if i > 0 && is_i(&t[i - 1], "deserialize") && g.delimiter() == Delimiter::Parenthesis {
            if i > 2 && is_p(&t[i - 2], '.') && is_i(&t[i - 3], name) {
                let (a, z) = inner(g);
                let arg = f.text[a..z].trim_end().trim_end_matches(',');
                let at = (a, a + arg.len());
                let (from, to) = (start(&t[i - 3]), end(&t[i]));
                match site.stage(from, to, is_ready(arg), edits) {
                    0 => around((from, to), at, grab(arg), edits),
                    1 => around((from, to), at, feed(), edits),
                    _ => edits.push((from, end(&t[i - 3]), format!("{}::de::Seed({name})", f.serde))),
                }
                continue;
            }
            let args: Vec<TokenTree> = g.stream().into_iter().collect();
            let parts = split_commas(&args);
            if parts.len() == 2 && parts[0].len() == 1 && is_i(&parts[0][0], name) {
                let from = start(&t[path_start(&t, i - 1)]);
                let at = (start(&parts[1][0]), end(&parts[1][parts[1].len() - 1]));
                let arg = &f.text[at.0..at.1];
                match site.stage(from, end(&t[i]), is_ready(arg), edits) {
                    0 => around((from, end(&t[i])), at, grab(arg), edits),
                    1 => around((from, end(&t[i])), at, feed(), edits),
                    _ => edits.push((start(&parts[0][0]), end(&parts[0][0]), format!("{}::de::Seed({name})", f.serde))),
                }
                continue;
            }
        }
        seed_calls(g.stream(), name, one, key, f, site, edits);
    }
}

/// `borrowed_str` → `BorrowedStr`: `visit_*`'ın `Take`'teki adı.
fn camel(kind: &str) -> String {
    kind.split('_').map(|w| w[..1].to_uppercase() + &w[1..]).collect()
}

/// `visitor`'ın gövdedeki her kullanımı. `from`: gölgenin bittiği yer, öncesi atlanır.
fn visitor_uses(ts: TokenStream, name: &str, from: usize, mode: &DeMode, f: &Src, site: &Site, edits: &mut Vec<Edit>) {
    let t: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    while i < t.len() {
        if let TokenTree::Group(g) = &t[i] {
            // Yalnız ziyaretçiyi devreden çağrılar.
            if i > 0
                && g.delimiter() == Delimiter::Parenthesis
                && let TokenTree::Ident(call) = &t[i - 1]
            {
                let args: Vec<TokenTree> = g.stream().into_iter().collect();
                let c = call.to_string();
                // serde'nin hazır okuyucuları (`key.into_deserializer()`) `Raw`'sızdır.
                let ready = i > 3 && is_p(&t[i - 2], '.') && is_i(&t[i - 4], "into_deserializer") || args.iter().any(|x| is_i(x, "into_deserializer"));
                let bare = !ready && DE_METHODS.contains(&c.as_str()) || mode.helpers.contains(&c);
                if ready && DE_METHODS.contains(&c.as_str()) {
                    // `visitor.0` → `Host(visitor)`
                    for p in split_commas(&args) {
                        if is_i(&p[0], name) && (p.len() == 1 || p.len() == 3 && p[2].to_string() == "0") {
                            edits.push((start(&p[0]), end(&p[p.len() - 1]), format!("{}::de::Host({name})", f.serde)));
                        }
                    }
                    i += 1;
                    continue;
                }
                if bare {
                    // İlk gelişte `visitor.0` yazılmıştı.
                    for p in split_commas(&args) {
                        if is_i(&p[0], name) && (p.len() == 1 || p.len() == 3 && is_p(&p[1], '.') && p[2].to_string() == "0") {
                            // Yardımcıya ya da başka biçime giderse sarmalanmışı da olur.
                            let last = end(&p[p.len() - 1]);
                            let back = site.mark(start(&p[0]), last, edits);
                            edits.push((start(&p[0]), last, if back { format!("{}::de::Host({name})", f.serde) } else { name.to_string() }));
                        } else if !(p.len() == 1 && is_i(&p[0], name)) {
                            visitor_uses(p.iter().cloned().collect(), name, from, mode, f, site, edits);
                        }
                    }
                    i += 1;
                    continue;
                }
            }
            visitor_uses(g.stream(), name, from, mode, f, site, edits);
            i += 1;
            continue;
        }
        if !is_i(&t[i], name) || start(&t[i]) < from || i > 0 && is_p(&t[i - 1], '.') {
            i += 1;
            continue;
        }
        let host = |edits: &mut Vec<Edit>| edits.push((start(&t[i]), end(&t[i]), format!("{}::de::Host({name})", f.serde)));
        // `visitor.visit_x(..)`
        if t.get(i + 1).is_some_and(|x| is_p(x, '.'))
            && let Some(TokenTree::Ident(call)) = t.get(i + 2)
            && let Some(kind) = call.to_string().strip_prefix("visit_")
        {
            let mut g_at = i + 3;
            let mut fish = None;
            if t.get(g_at).is_some_and(|x| is_p(x, ':')) {
                g_at = close_angle(&t, g_at + 2).map_or(g_at, |e| e + 1);
                fish = Some((end(&t[i + 2]), end(&t[g_at - 1])));
            }
            let Some(g) = t.get(g_at).and_then(|x| group(x, Delimiter::Parenthesis)) else {
                host(edits);
                i += 1;
                continue;
            };
            let (a, z) = inner(g);
            let arg = f.text[a..z].trim().trim_end_matches(',').to_string();
            // Geri dönmüş kullanım: `Host(visitor).visit_x(..)`.
            let back = site.mark(start(&t[i]), end(&t[g_at]), edits);
            match kind {
                _ if back => {
                    host(edits);
                    visitor_uses(g.stream(), name, from, mode, f, site, edits);
                }
                "seq" | "map" if lent_name(&arg).is_some() => {
                    edits.push((start(&t[i]), end(&t[g_at]), (mode.lent)(kind, name, lent_name(&arg).unwrap_or_default())));
                }
                "seq" | "map" | "enum"
                    if arg.starts_with('&') || arg.ends_with(".into_deserializer()") || head_of(&arg).is_some_and(|h| h != "Self" && !mode.known.contains(&h)) =>
                {
                    host(edits);
                    visitor_uses(g.stream(), name, from, mode, f, site, edits);
                }
                "seq" | "map" | "enum" => {
                    edits.push((
                        start(&t[i]),
                        end(&t[g_at]),
                        format!("{{ let (__d, __s) = {}; {name}.take_whole(__d, __s, {}::de::Whole::{}) }}", (mode.pair)(&arg), f.serde, camel(kind)),
                    ));
                }
                "some" | "newtype_struct" => {
                    let k = if kind == "some" { "some" } else { "newtype" };
                    edits.push((start(&t[i + 2]), end(&t[g_at]), format!("take_over({}, {}::de::Over::{})", (mode.one)(&arg), f.serde, camel(k))));
                }
                k => {
                    if let Some((a, z)) = fish {
                        edits.push((a, z, String::new()));
                    }
                    // `visit_unit()` → `take(Take::Unit)`, `visit_i128(v)` → `take(Take::I128(&(v)))`
                    let by_ref = matches!(k, "i128" | "u128");
                    let open = if arg.is_empty() {
                        ""
                    } else if by_ref {
                        "(&("
                    } else {
                        "("
                    };
                    let close = if arg.is_empty() {
                        ")"
                    } else if by_ref {
                        ")))"
                    } else {
                        "))"
                    };
                    edits.push((start(&t[i + 2]), end(&t[i + 2]), "take".into()));
                    edits.push((start(&t[g_at]), a, format!("({}::de::Take::{}{open}", f.serde, camel(k))));
                    edits.push((z, end(&t[g_at]), close.into()));
                    visitor_uses(g.stream(), name, from, mode, f, site, edits);
                }
            }
            i = g_at + 1;
            continue;
        }
        if i > 0 && is_p(&t[i - 1], '&') && !(i > 1 && is_p(&t[i - 2], '&')) && !site.mark(start(&t[i - 1]), end(&t[i]), edits) {
            edits.push((start(&t[i - 1]), end(&t[i]), format!("&{}::de::Wanted::new(&{name})", f.serde)));
        } else {
            host(edits);
        }
        i += 1;
    }
}

/// `&mut ad`: `ad`.
fn lent_name(arg: &str) -> Option<&str> {
    let n = arg.strip_prefix("&mut ")?.trim();
    (!n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_')).then_some(n)
}

/// `yol::Ad::new(..)` ya da `Ad { .. }`: `Ad`.
fn head_of(e: &str) -> Option<String> {
    let mut last = None;
    for t in toks(e) {
        match t {
            TokenTree::Ident(i) => {
                let n = i.to_string();
                if n.starts_with(|c: char| c.is_uppercase()) {
                    last = Some(n);
                }
            }
            TokenTree::Punct(p) if p.as_char() == ':' => {}
            _ => break,
        }
    }
    last
}

impl World {
    /// Durumda yeri olan tiplerin adları.
    fn known(&self, parts: &[Part]) -> HashSet<String> {
        parts.iter().flat_map(|p| p.imps.values()).filter_map(|&n| path_of(&self.imps[n].self_ty)).map(|p| p.0).collect()
    }
}

impl Render<'_> {
    fn group(&mut self, id: usize, g: &Group) {
        match g {
            Group::SerBorrowed { imp, x, kinds, gens } => self.ser(id, *imp, Some((x, gens)), kinds),
            Group::SerOwned { imp, kinds } => self.ser(id, *imp, None, kinds),
            Group::DeBorrowed { imp, x, gens, parts, key } => self.de_borrowed(id, *imp, x, gens, parts, *key),
            Group::DeOwned { imps, parts, life } => self.de_owned(id, imps, parts, life),
        }
    }

    fn ser(&mut self, id: usize, imp: usize, b: Option<(&String, &syn::Generics)>, kinds: &[Kind]) {
        let w = self.w;
        let im = &w.imps[imp];
        let serde = w.files[im.file].serde.clone();
        let st = &serde;
        let place = format!("{}::__Yer{id}", im.module);
        let raw = b.map_or(place.clone(), |(x, _)| x.clone());
        self.open_module(&im.module);
        self.set_raw(imp, &raw);
        self.ser_body(imp, b.is_none().then_some(place.as_str()));
        // Parça tiplerinin uygulamaları.
        for ((_, tr, _), k) in KINDS.iter().zip(kinds) {
            for (n, c) in w.imps.iter().enumerate().filter(|(_, c)| c.name == *tr) {
                let r = match k {
                    Kind::Own => borrowed(&c.self_ty).filter(|(_, y)| path_of(y).map(|p| p.0) == b.and_then(|(x, _)| path_of(x)).map(|p| p.0)).map(|(_, y)| y),
                    Kind::Split(d, _) => path_of(&c.self_ty).filter(|p| p.0 == w.defs[*d].name).and_then(|(_, args)| {
                        let names = param_names(&w.defs[*d].gens);
                        let types = |v: &[String]| v.iter().filter(|a| !a.starts_with('\'')).cloned().collect::<Vec<_>>();
                        let map: HashMap<String, String> =
                            if names.len() == args.len() { names.into_iter().zip(args).collect() } else { types(&names).into_iter().zip(types(&args)).collect() };
                        w.defs[*d].reborrow().map(|(_, y)| subst(&y, &map))
                    }),
                    Kind::Held(t) => (path_of(&c.self_ty) == path_of(t)).then(|| raw.clone()),
                    Kind::Never(_) => None,
                };
                if let Some(r) = r
                    && self.set_raw(n, &r)
                {
                    self.ser_body(n, b.is_none().then_some(place.as_str()));
                }
            }
        }
        // Bir parçanın içindeki parça (`enum SerializeMap { Table(SerializeInlineTable) }`) de aynı `Raw`'ı alır.
        if b.is_none() {
            let mut todo: Vec<String> = kinds.iter().filter_map(|k| if let Kind::Held(t) = k { path_of(t).map(|p| p.0) } else { None }).collect();
            let mut seen: HashSet<String> = HashSet::new();
            while let Some(n) = todo.pop() {
                let Some(d) = w.def(&n, im.file).filter(|_| seen.insert(n.clone())) else { continue };
                for (_, ty) in w.defs[d].arms.iter().flat_map(|a| &a.2) {
                    let Some((inner, _)) = path_of(ty).filter(|_| lifetimes(ty).is_empty()) else { continue };
                    for (k, c) in w.imps.iter().enumerate().filter(|(_, c)| c.name.starts_with("Serialize") && SER.contains(&c.name.as_str()) && c.name != "Serializer") {
                        if c.gens.params.is_empty() && path_of(&c.self_ty).is_some_and(|p| p.0 == inner) && self.set_raw(k, &raw) {
                            self.ser_body(k, Some(place.as_str()));
                            todo.push(inner.clone());
                        }
                    }
                }
            }
        }
        // Durum: hangi parça, nerede kalındı.
        let (names, gens) = match b {
            Some((_, g)) => (param_names(g), g.clone()),
            None => (vec![], syn::Generics::default()),
        };
        let args = angle(&names);
        let state = format!("__Durum{id}");
        let mut arms = String::new();
        let mut need: Vec<String> = vec![];
        for ((k, _, _), kind) in KINDS.iter().zip(kinds) {
            let ty = match kind {
                Kind::Own => "()".to_string(),
                Kind::Never(t) | Kind::Held(t) => t.clone(),
                Kind::Split(d, t) => {
                    self.split(*d);
                    // `Kalan`'ın sınırları, bu tipin parametreleriyle.
                    let def = &w.defs[*d];
                    let q = def.reborrow().map(|r| r.0).unwrap_or_default();
                    let less = without(&def.gens, &q);
                    let map: HashMap<String, String> = param_names(&less).into_iter().zip(path_of(t).map(|p| p.1).unwrap_or_default()).collect();
                    need.extend(preds(&less).iter().map(|p| subst(p, &map)));
                    t.clone()
                }
            };
            let _ = writeln!(arms, "    {k}({ty}),");
        }
        need.sort();
        need.dedup();
        let bound = if need.is_empty() { String::new() } else { format!("where {}", need.join(", ")) };
        let names_only = angle(&names);
        let (ok, err) = (unself(&im.assoc["Ok"], &im.assoc, &im.self_ty), unself(&im.assoc["Error"], &im.assoc, &im.self_ty));
        let vis = if b.is_some() {
            "pub".to_string()
        } else {
            path_of(&im.self_ty).and_then(|p| w.def(&p.0, im.file)).map_or("pub".into(), |d| w.files[w.defs[d].file].text[w.defs[d].vis.0..w.defs[d].vis.1].to_string())
        };
        let vis = if vis.is_empty() { "pub(crate)".to_string() } else { vis };
        let mut c = format!("\n{ALLOW}{vis} enum {state}{names_only} {bound} {{\n{arms}    __Bos({}),\n}}\n", phantom(&names));
        let me = if b.is_some() { "&mut *self" } else { "self.al()" };
        if b.is_none() {
            let _ = write!(
                c,
                "{ALLOW}{vis} struct __Yer{id}(::core::option::Option<{0}>);\n{ALLOW}impl __Yer{id} {{\n    #[inline]\n    pub fn of(it: {0}) -> Self {{ __Yer{id}(::core::option::Option::Some(it)) }}\n    #[inline]\n    fn al(&mut self) -> {0} {{ self.0.take().expect({ORDER:?}) }}\n}}\n",
                im.self_ty
            );
        }
        let target = if b.is_some() { raw.clone() } else { format!("__Yer{id}") };
        let _ = write!(
            c,
            "{ALLOW}impl{} {st}::ser::Raw for {target} {} {{\n    type Ok = {ok};\n    type Error = {err};\n    type State = {state}{args};\n",
            decl(&gens),
            wheres(&gens)
        );
        let res = |t: &str| format!("::core::result::Result<{t}, {err}>");
        let full = format!("{state}{args}");
        for (n, a) in SER_RAW {
            let _ = writeln!(c, "    #[inline]\n    fn raw_{n}(&mut self, {a}) -> {} {{ {st}::ser::Serializer::serialize_{n}({me}, {}) }}", res(&ok), arg_names(a));
        }
        let _ = writeln!(c, "    fn raw_text<__T: ?Sized + ::core::fmt::Display>(&mut self, v: &__T) -> {} {{ {st}::ser::Serializer::collect_str({me}, v) }}", res(&ok));
        for (n, a) in [("some", ""), ("newtype_struct", "name: &'static str"), ("newtype_variant", "name: &'static str, index: u32, variant: &'static str")] {
            let sep = if a.is_empty() { "" } else { ", " };
            let _ = writeln!(
                c,
                "    #[inline]\n    fn raw_{n}<__T: ?Sized + {st}::ser::Emit<Self>>(&mut self, {a}{sep}value: &__T) -> {} {{ {st}::ser::Serializer::serialize_{n}({me}, {}value) }}",
                res(&ok),
                arg_names(a)
            );
        }
        let opens = [
            ("seq", "len: ::core::option::Option<usize>"),
            ("tuple", "len: usize"),
            ("tuple_struct", "name: &'static str, len: usize"),
            ("tuple_variant", "name: &'static str, index: u32, variant: &'static str, len: usize"),
            ("map", "len: ::core::option::Option<usize>"),
            ("struct", "name: &'static str, len: usize"),
            ("struct_variant", "name: &'static str, index: u32, variant: &'static str, len: usize"),
        ];
        for (((n, a), (k, _, _)), kind) in opens.iter().zip(KINDS).zip(kinds) {
            let keep = match kind {
                Kind::Own => format!("{{ let _ = __it; {state}::{k}(()) }}"),
                Kind::Split(..) => format!("{state}::{k}(__it.__kalan())"),
                _ => format!("{state}::{k}(__it)"),
            };
            let _ = writeln!(
                c,
                "    #[inline]\n    fn raw_{n}(&mut self, {a}) -> {} {{ let __it = {st}::ser::Serializer::serialize_{n}({me}, {})?; ::core::result::Result::Ok({keep}) }}",
                res(&full),
                arg_names(a)
            );
        }
        // Parça adımları.
        let step = |k: usize, call: &str, vals: &[&str], extra: &str| -> String {
            let (n, tr, _) = KINDS[k];
            let val = |v: &&str| if matches!(kinds[k], Kind::Never(_)) { format!("&{st}::ser::ByRef({v})") } else { v.to_string() };
            let vals: Vec<String> = vals.iter().map(val).collect();
            let go = |it: &str| format!("{st}::ser::{tr}::{call}({it}, {extra}{})", vals.join(", "));
            match &kinds[k] {
                Kind::Own => format!("            {state}::{n}(_) => {{ let mut __it = &mut *self; {} }}\n", go("&mut __it")),
                Kind::Split(d, _) => {
                    let (h, t) = guard(w.defs[*d].drops, &format!("{st}::ser::Error"));
                    format!("            {state}::{n}(__r) => {{ {h}let mut __it = __r.__al().__birlestir(self); let __o = {}; {t} __o }}\n", go("&mut __it"))
                }
                _ => format!("            {state}::{n}(__r) => {},\n", go("__r")),
            }
        };
        let bad = format!("            _ => ::core::result::Result::Err({st}::ser::Error::custom({ORDER:?})),\n");
        let e = format!("__T: ?Sized + {st}::ser::Emit<Self>");
        let shape = format!("_: {st}::ser::Shape");
        let elem: String = (0..4).map(|k| step(k, KINDS[k].2, &["value"], "")).collect();
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_element<{e}>(&mut self, state: &mut {full}, {shape}, value: &__T) -> {} {{\n        match state {{\n{elem}{bad}        }}\n    }}",
            res("()")
        );
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_key<{e}>(&mut self, state: &mut {full}, key: &__T) -> {} {{\n        match state {{\n{}{bad}        }}\n    }}",
            res("()"),
            step(4, "serialize_key", &["key"], "")
        );
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_value<{e}>(&mut self, state: &mut {full}, value: &__T) -> {} {{\n        match state {{\n{}{bad}        }}\n    }}",
            res("()"),
            step(4, "serialize_value", &["value"], "")
        );
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_entry<__K: ?Sized + {st}::ser::Emit<Self>, __V: ?Sized + {st}::ser::Emit<Self>>(&mut self, state: &mut {full}, key: &__K, value: &__V) -> {} {{\n        match state {{\n{}{bad}        }}\n    }}",
            res("()"),
            step(4, "serialize_entry", &["key", "value"], "")
        );
        let field: String = (5..7).map(|k| step(k, "serialize_field", &["value"], "key, ")).collect();
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_field<{e}>(&mut self, state: &mut {full}, {shape}, key: &'static str, value: &__T) -> {} {{\n        match state {{\n{field}{bad}        }}\n    }}",
            res("()")
        );
        let skip: String = (5..7).map(|k| step(k, "skip_field", &[], "key")).collect();
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_skip(&mut self, state: &mut {full}, {shape}, key: &'static str) -> {} {{\n        match state {{\n{skip}{bad}        }}\n    }}",
            res("()")
        );
        let mut ends = String::new();
        for ((k, tr, _), kind) in KINDS.iter().zip(kinds) {
            let _ = match kind {
                Kind::Own => writeln!(ends, "            {state}::{k}(_) => {st}::ser::{tr}::end(&mut *self),"),
                Kind::Split(d, _) => {
                    writeln!(ends, "            {state}::{k}(__r) => {{ {}{st}::ser::{tr}::end(__r.__birlestir(self)) }}", guard(w.defs[*d].drops, &format!("{st}::ser::Error")).0)
                }
                _ => writeln!(ends, "            {state}::{k}(__r) => {st}::ser::{tr}::end(__r),"),
            };
        }
        let _ = writeln!(c, "    #[inline]\n    fn raw_end(&mut self, state: {full}, {shape}) -> {} {{\n        match state {{\n{ends}{bad}        }}\n    }}", res(&ok));
        let human = self.human(imp, b.is_none());
        let _ = writeln!(c, "    fn raw_is_human_readable(&self) -> bool {human}\n}}");
        self.after(im.file, im.end, &c);
    }

    /// `is_human_readable`'ın gövdesi (`&&mut X` kurulamadığı için kopyalanır); yazılmamışsa `true`.
    fn human(&self, imp: usize, owned: bool) -> String {
        let im = &self.w.imps[imp];
        let f = &self.w.files[im.file];
        match im.methods.iter().find(|m| m.name == "is_human_readable").and_then(|m| m.body.as_ref()) {
            Some(_) if owned => {
                let tr = if im.name == "Serializer" { "ser::Serializer" } else { "de::Deserializer" };
                format!("{{ match &self.0 {{ ::core::option::Option::Some(it) => {}::{tr}::is_human_readable(it), _ => true }} }}", f.serde)
            }
            Some(b) => f.text[b.span_open().byte_range().start..b.span_close().byte_range().end].to_string(),
            None => "{ true }".into(),
        }
    }

    fn de_borrowed(&mut self, id: usize, imp: usize, x: &str, gens: &syn::Generics, parts: &[Part], key: Option<(usize, usize)>) {
        let w = self.w;
        let im = &w.imps[imp];
        let st = w.files[im.file].serde.clone();
        let base = path_of(x).unwrap_or_default().0;
        self.open_module(&im.module);
        let l = &im.life;
        self.set_raw(imp, x);
        // Durumun parametreleri: `X`'inkiler (`'de` `X`'te geçmiyorsa durumda da geçmez).
        let names: Vec<String> = param_names(gens).into_iter().filter(|n| if n.starts_with('\'') { lifetimes(x).contains(n) } else { has_ident(x, n) }).collect();
        let args = angle(&names);
        let (state, bol) = (format!("__Durum{id}"), format!("{}::__Bol{id}", im.module));
        let xargs = path_of(x).map(|p| p.1).unwrap_or_default();
        let helpers: Vec<&Helper> = w.helpers.iter().filter(|h| h.base == base && w.same(&base, h.file, im.file)).collect();
        let live: HashSet<String> =
            helpers.iter().filter(|h| h.m.body.as_ref().is_some_and(|b| !self.back.contains(&(h.file, b.span_open().byte_range().end, 0)))).map(|h| h.m.name.clone()).collect();
        let pair = |e: &str| format!("{bol}::__bol({e})");
        let one = |e: &str| e.to_string();
        let known = w.known(parts);
        let lent = |k: &str, v: &str, n: &str| {
            format!("{{ let (__d, mut __s) = {bol}::__bol({n}); let __o = {v}.take_lent(&mut *__d, &mut __s, {st}::de::Walk::{}); {n} = {bol}::__geri(__d, __s); __o }}", camel(k))
        };
        let key = key.filter(|(n, _)| !self.back.contains(&(w.imps[*n].file, w.imps[*n].end, 0)));
        let key_name = key.map(|(_, d)| w.defs[d].name.as_str());
        let mode = DeMode { pair: &pair, one: &one, lent: &lent, helpers: &live, known: &known };
        // `key_*` anahtar okuyucusundan geçer; kurulamazsa o tip yedek yolda kalır.
        let mut by_key = None;
        if let Some((n, d)) = key {
            let (a, def) = (&w.imps[n], &w.defs[d]);
            let (q, y) = def.reborrow().unwrap_or_default();
            let to = arg_map(def, &a.self_ty);
            self.set_raw(n, &subst(&y, &to));
            for m in &a.methods {
                self.de_body(a.file, m, &mode);
            }
            let (field, brace) = (&def.arms[0].2[0].0, def.arms[0].3);
            let (h, t) = mark((a.file, a.end, 0));
            let pat = |v: &str| if brace { format!("{}{{ {field}: {v} }}", def.name) } else { format!("{}({v})", def.name) };
            self.after(def.file, def.end, &format!(
                "\n{ALLOW}impl{} {}{} {} {{ {h}\n    #[inline]\n    pub fn __anahtar(self) -> &{q} mut {y} {{ let {} = self; __d }}\n    #[inline]\n    pub fn __anahtardan(__d: &{q} mut {y}) -> Self {{ {} }}\n{t}}}\n",
                decl(&def.gens), def.name, angle(&param_names(&def.gens)), wheres(&def.gens), pat("__d"), pat("__d")
            ));
            self.open(&def.name, def.file);
            by_key = Some((format!("{}::__anahtardan(&mut *self)", def.full()), h, t));
        }
        for m in &im.methods {
            self.de_body(im.file, m, &mode);
        }
        for h in helpers.iter().filter(|h| live.contains(&h.m.name)) {
            self.helper(h, "Self", &mode);
        }
        let mut arms = String::new();
        let mut need = vec![];
        let mut c = format!("{ALLOW}pub trait __Bol{id} {{ type D; type S; fn __bol(self) -> (Self::D, Self::S); fn __geri(d: Self::D, s: Self::S) -> Self; }}\n");
        for p in parts {
            let hint = "::core::option::Option<usize>".to_string();
            if p.own {
                let _ = writeln!(arms, "    {}({hint}),", p.tag);
                let _ = writeln!(
                    c,
                    "{ALLOW}impl<'__a, {}> __Bol{id} for &'__a mut {x} {} {{ type D = &'__a mut {x}; type S = {state}{args}; #[inline] fn __bol(self) -> (Self::D, Self::S) {{ let __h = {}; (self, {state}::{}(__h)) }} #[inline] fn __geri(d: Self::D, _: Self::S) -> Self {{ d }} }}",
                    inner_decl(gens),
                    wheres(gens),
                    self.hint(p, "&self", &st),
                    p.tag
                );
            } else if let Some((d, t)) = &p.split {
                self.split(*d);
                let def = &w.defs[*d];
                let (q, y) = def.reborrow().unwrap_or_default();
                let less = without(&def.gens, &q);
                let map: HashMap<String, String> = param_names(&less).into_iter().zip(path_of(t).map(|p| p.1).unwrap_or_default()).collect();
                need.extend(preds(&less).iter().map(|p| subst(p, &map)));
                // Durumun argümanları bu tipin kendi parametreleriyle.
                let yargs = path_of(&y).map(|p| p.1).unwrap_or_default();
                let to: HashMap<String, String> = xargs.iter().cloned().zip(yargs).collect();
                let sargs = angle(&names.iter().map(|n| to.get(n).cloned().unwrap_or_else(|| n.clone())).collect::<Vec<_>>());
                // Uygulamanın kendi parametreleri: `size_hint` onun sınırlarını ister.
                let first = p.imps.get("SeqAccess").or(p.imps.get("MapAccess")).or(p.imps.values().next()).copied();
                let Some(a) = first.map(|a| &w.imps[a]) else { continue };
                let amap = arg_map(def, &a.self_ty);
                let (ya, sa) = (subst(&y, &amap), subst(&sargs, &amap));
                let la = amap.get(&q).cloned().unwrap_or_else(|| "'_".into());
                let _ = writeln!(arms, "    {}({t}, {hint}),", p.tag);
                let code = format!(
                    "\n{ALLOW}impl{} {bol} for {} {} {{ type D = &{la} mut {ya}; type S = {}::{state}{sa}; #[inline] fn __bol(self) -> (Self::D, Self::S) {{ let __h = {}; let (__d, __r) = self.__ayir(); (__d, {}::{state}::{}(__r, __h)) }} #[inline] fn __geri(d: Self::D, s: Self::S) -> Self {{ match s {{ {}::{state}::{}(__r, _) => __r.__birlestir(d), _ => ::core::unreachable!() }} }} }}\n",
                    decl(&a.gens),
                    a.self_ty,
                    wheres(&a.gens),
                    im.module,
                    self.hint(p, "&self", &st),
                    im.module,
                    p.tag,
                    im.module,
                    p.tag
                );
                self.after(a.file, a.end, &code);
            } else {
                let _ = writeln!(arms, "    {}({}, {hint}),", p.tag, p.ty);
                if path_of(&p.ty).is_none_or(|q| q.0 != base) {
                    self.open(p.ty.rsplit("::").next().unwrap_or(""), im.file);
                }
                // Durumun parametreleri bu tipte yoksa `raw_variant` kolu doğrudan yazar.
                if names.is_empty() {
                    let _ = writeln!(
                        c,
                        "{ALLOW}impl __Bol{id} for {} {{ type D = (); type S = {state}{args}; #[inline] fn __bol(self) -> (Self::D, Self::S) {{ ((), {state}::{}(self, ::core::option::Option::None)) }} fn __geri(_: (), s: Self::S) -> Self {{ match s {{ {state}::{}(it, _) => it, _ => ::core::unreachable!() }} }} }}",
                        p.ty, p.tag, p.tag
                    );
                }
            }
            for (tr, n) in &p.imps {
                let a = &w.imps[*n];
                if *tr == "VariantAccess" && !p.loose {
                    let r = match (&p.split, borrowed(&a.self_ty)) {
                        (Some((d, _)), _) => w.defs[*d].reborrow().map(|(_, y)| subst(&y, &arg_map(&w.defs[*d], &a.self_ty))),
                        (None, Some((_, y))) => Some(y),
                        _ if path_of(&a.self_ty).is_some_and(|q| q.0 == base) => Some(a.self_ty.clone()),
                        _ => Some(x.to_string()),
                    };
                    if let Some(r) = r
                        && self.set_raw(*n, &r)
                    {
                        for m in &a.methods {
                            self.de_body(a.file, m, &mode);
                        }
                    }
                }
            }
        }
        need.sort();
        need.dedup();
        let bound = if need.is_empty() { String::new() } else { format!("where {}", need.join(", ")) };
        let mut head = format!("\n{ALLOW}pub enum {state}{args} {bound} {{\n{arms}    __Bos({}),\n}}\n", phantom(&names));
        let err = unself(&im.assoc["Error"], &im.assoc, &im.self_ty);
        let _ = write!(c, "{ALLOW}impl{} {st}::de::Raw<{l}> for {x} {} {{\n    type Error = {err};\n    type State = {state}{args};\n", decl(gens), wheres(gens));
        for (n, a) in DE_RAW {
            let sep = if a.is_empty() { "" } else { ", " };
            for k in ["raw", "key"] {
                let (me, h, t) = by_key.as_ref().filter(|_| k == "key").map_or(("&mut *self", "", ""), |b| (&b.0, &b.1, &b.2));
                let _ = writeln!(
                    c,
                    "    #[inline]\n    fn {k}_{n}<__V: {st}::de::Accept<{l}, Self>>(&mut self, {a}{sep}visitor: __V) -> ::core::result::Result<__V::Value, {err}> {{ {h}{st}::de::Deserializer::deserialize_{n}({me}, {}visitor){t} }}",
                    arg_names(a)
                );
            }
        }
        let arm = |r: &mut Self, p: &Part, tr: &str, call: &str, args: &str| -> Option<String> {
            let n = *p.imps.get(tr)?;
            let raw = r.raw_of(p, n, x);
            let copied = r.grab_copy(n, call, &raw, &one, key_name);
            let go = |it: &str| {
                if copied { format!("{it}.__grab_{call}({args})") } else { format!("{st}::de::{tr}::{call}({it}, {})", args.replace("seed", &format!("{st}::de::Seed(seed)"))) }
            };
            let h = r.hint(p, "&__it", &st);
            Some(if p.own {
                format!(
                    "            {state}::{}(__h) => {{ let mut __it = &mut *self; let __o = {}; *__h = {h}; __o }}\n",
                    p.tag,
                    if copied { format!("__it.__grab_{call}({args})") } else { format!("{st}::de::{tr}::{call}(&mut __it, {st}::de::Seed(seed))") }
                )
            } else if let Some((d, _)) = &p.split {
                let (g, t) = guard(w.defs[*d].drops, &format!("{st}::de::Error"));
                let it = if copied { "__it" } else { "&mut __it" };
                format!("            {state}::{}(__r, __h) => {{ {g}let mut __it = __r.__al().__birlestir(self); let __o = {}; *__h = {h}; {t} __o }}\n", p.tag, go(it))
            } else {
                return None;
            })
        };
        let bad = format!("            _ => ::core::result::Result::Err({st}::de::Error::custom({ORDER:?})),\n");
        let mut sets = vec![];
        for (fun, tr, call, ret) in [
            ("raw_next_element", "SeqAccess", "next_element_seed", "::core::option::Option<__T::Value>"),
            ("raw_next_key", "MapAccess", "next_key_seed", "::core::option::Option<__T::Value>"),
            ("raw_next_value", "MapAccess", "next_value_seed", "__T::Value"),
        ] {
            let body: String = parts.iter().filter_map(|p| arm(self, p, tr, call, "seed")).collect();
            sets.push(format!("    #[inline]\n    fn {fun}<__T: {st}::de::Grab<{l}, Self>>(&mut self, state: &mut {state}{args}, seed: __T) -> ::core::result::Result<{ret}, {err}> {{\n        match state {{\n{body}{bad}        }}\n    }}\n"));
        }
        let mut var = String::new();
        for p in parts {
            let Some(&n) = p.imps.get("EnumAccess") else { continue };
            let raw = self.raw_of(p, n, x);
            let copied = self.grab_copy(n, "variant_seed", &raw, &one, key_name);
            let it = if p.own {
                "self".to_string()
            } else if p.split.is_some() {
                "__r.__al().__birlestir(self)".into()
            } else {
                continue;
            };
            let call = if copied {
                format!("({it}).__grab_variant_seed(seed)")
            } else {
                format!("{st}::de::EnumAccess::variant_seed({}, {st}::de::Seed(seed))", if p.own { "&mut *self" } else { &it })
            };
            let pat = if p.own { format!("{}(_)", p.tag) } else { format!("{}(__r, _)", p.tag) };
            let v = w.imps[n].assoc.get("Variant").and_then(|v| path_of(v)).map(|v| v.0).unwrap_or_default();
            let next = match parts.iter().find(|q| !q.own && q.split.is_none() && path_of(&q.ty).is_some_and(|t| t.0 == v)) {
                Some(q) => format!("{state}::{}(__w, ::core::option::Option::None)", q.tag),
                None => format!("__Bol{id}::__bol(__w).1"),
            };
            let _ = writeln!(var, "            {state}::{pat} => {{ let (__v, __w) = {call}?; *state = {next}; ::core::result::Result::Ok(__v) }}");
        }
        sets.push(format!("    #[inline]\n    fn raw_variant<__T: {st}::de::Grab<{l}, Self>>(&mut self, state: &mut {state}{args}, seed: __T) -> ::core::result::Result<__T::Value, {err}> {{\n        match state {{\n{var}{bad}        }}\n    }}\n"));
        let hints: String = parts
            .iter()
            .map(|p| if p.own { format!("            {state}::{}(__h) => *__h,\n", p.tag) } else { format!("            {state}::{}(_, __h) => *__h,\n", p.tag) })
            .collect();
        sets.push(format!("    #[inline]\n    fn raw_size_hint(&self, state: &{state}{args}) -> ::core::option::Option<usize> {{\n        match state {{\n{hints}            _ => ::core::option::Option::None,\n        }}\n    }}\n"));
        let join = |p: &Part| {
            if p.own {
                (format!("{}(_)", p.tag), "&mut *self".to_string())
            } else if p.split.is_some() {
                (format!("{}(__r, _)", p.tag), "__r.__birlestir(self)".into())
            } else {
                (format!("{}(__r, _)", p.tag), "__r".into())
            }
        };
        sets.push(self.variants(&st, l, &err, &format!("{state}{args}"), &state, parts, &join, &one, x, &bad));
        for s in sets {
            c.push_str(&s);
        }
        let human = self.human(imp, false);
        let _ = writeln!(c, "    fn raw_is_human_readable(&self) -> bool {human}\n}}");
        head.push_str(&c);
        self.after(im.file, im.end, &head);
    }

    /// `VariantAccess`'in dört metodu.
    #[allow(clippy::too_many_arguments)]
    fn variants(
        &mut self,
        st: &str,
        l: &str,
        err: &str,
        full: &str,
        state: &str,
        parts: &[Part],
        join: &dyn Fn(&Part) -> (String, String),
        one: &dyn Fn(&str) -> String,
        x: &str,
        bad: &str,
    ) -> String {
        let mut b = [String::new(), String::new(), String::new(), String::new()];
        for p in parts {
            let Some(&n) = p.imps.get("VariantAccess") else { continue };
            let (pat, it) = join(p);
            let raw = self.raw_of(p, n, x);
            let copied = !p.loose && self.grab_copy(n, "newtype_variant_seed", &raw, one, None);
            let _ = writeln!(b[0], "            {state}::{pat} => {st}::de::VariantAccess::unit_variant({it}),");
            let _ = if copied {
                writeln!(b[1], "            {state}::{pat} => ({it}).__grab_newtype_variant_seed(seed),")
            } else {
                writeln!(b[1], "            {state}::{pat} => {st}::de::VariantAccess::newtype_variant_seed({it}, {st}::de::Seed(seed)),")
            };
            // Ayrı duran birim kol (`UnitOnly`) yedek yolda kalır: `Raw`'ın genel parametreleri onda yok.
            let v = if p.loose { format!("{st}::de::Host(visitor)") } else { "visitor".into() };
            let _ = writeln!(b[2], "            {state}::{pat} => {st}::de::VariantAccess::tuple_variant({it}, len, {v}),");
            let _ = writeln!(b[3], "            {state}::{pat} => {st}::de::VariantAccess::struct_variant({it}, fields, {v}),");
        }
        let r = |t: &str| format!("::core::result::Result<{t}, {err}>");
        format!(
            "    #[inline]\n    fn raw_unit_variant(&mut self, state: {full}) -> {} {{\n        match state {{\n{}{bad}        }}\n    }}\n    #[inline]\n    fn raw_newtype_variant<__T: {st}::de::Grab<{l}, Self>>(&mut self, state: {full}, seed: __T) -> {} {{\n        match state {{\n{}{bad}        }}\n    }}\n    #[inline]\n    fn raw_tuple_variant<__V: {st}::de::Accept<{l}, Self>>(&mut self, state: {full}, len: usize, visitor: __V) -> {} {{\n        match state {{\n{}{bad}        }}\n    }}\n    #[inline]\n    fn raw_struct_variant<__V: {st}::de::Accept<{l}, Self>>(&mut self, state: {full}, fields: &'static [&'static str], visitor: __V) -> {} {{\n        match state {{\n{}{bad}        }}\n    }}\n",
            r("()"),
            b[0],
            r("__T::Value"),
            b[1],
            r("__V::Value"),
            b[2],
            r("__V::Value"),
            b[3]
        )
    }

    /// `Raw`, bu uygulamanın kendi parametreleriyle.
    fn raw_of(&self, p: &Part, n: usize, x: &str) -> String {
        let a = &self.w.imps[n];
        if let Some((d, _)) = &p.split {
            return self.w.defs[*d].reborrow().map(|(_, y)| subst(&y, &arg_map(&self.w.defs[*d], &a.self_ty))).unwrap_or_default();
        }
        if path_of(&a.self_ty).map(|p| p.0) == path_of(x).map(|p| p.0) {
            return a.self_ty.clone();
        }
        borrowed(&a.self_ty).map_or_else(|| x.to_string(), |b| b.1)
    }

    fn hint(&self, p: &Part, it: &str, st: &str) -> String {
        for tr in ["SeqAccess", "MapAccess"] {
            if let Some(&n) = p.imps.get(tr)
                && self.w.imps[n].methods.iter().any(|m| m.name == "size_hint")
            {
                return format!("{st}::de::{tr}::size_hint({it})");
            }
        }
        "::core::option::Option::None".into()
    }

    fn de_owned(&mut self, id: usize, imps: &[usize], parts: &[Part], life: &str) {
        let w = self.w;
        let im = &w.imps[imps[0]];
        let st = w.files[im.file].serde.clone();
        self.open_module(&im.module);
        let l = if life.is_empty() { "'de" } else { life };
        let (place, state) = (format!("{}::__Yer{id}", im.module), format!("{}::__Durum{id}", im.module));
        // Tipler başka dosyalardan `crate::..` yoluyla anılır.
        let mut members = vec![];
        for &n in imps {
            let a = &w.imps[n];
            let Some((base, args)) = path_of(&a.self_ty) else { continue };
            let Some(d) = w.named(&base, a.file) else { continue };
            self.open(&base, a.file);
            let args = angle(&args.iter().map(|x| if x.starts_with('\'') { l.to_string() } else { x.clone() }).collect::<Vec<_>>());
            members.push((format!("D{}", members.len()), format!("{}{args}", w.defs[d].full()), n));
        }
        let live: HashSet<String> = w
            .helpers
            .iter()
            .filter(|h| {
                members.iter().any(|m| path_of(&m.1).is_some_and(|p| p.0 == h.base && w.same(&h.base, h.file, w.imps[m.2].file)))
                    && h.m.body.as_ref().is_some_and(|b| !self.back.contains(&(h.file, b.span_open().byte_range().end, 0)))
            })
            .map(|h| h.m.name.clone())
            .collect();
        let pair = |e: &str| format!("(&mut {place}::__bos(), <{state}<'_> as ::core::convert::From<_>>::from({e}))");
        let one = |e: &str| format!("&mut <{place}<'_> as ::core::convert::From<_>>::from({e})");
        let known = w.known(parts);
        let geri = format!("{}::__Geri{id}", im.module);
        let lent = |k: &str, v: &str, n: &str| {
            format!(
                "{{ let mut __s = <{state}<'_> as ::core::convert::From<_>>::from({n}); let __o = {v}.take_lent(&mut {place}::__bos(), &mut __s, {st}::de::Walk::{}); {n} = {geri}::__geri(__s); __o }}",
                camel(k)
            )
        };
        let mode = DeMode { pair: &pair, one: &one, lent: &lent, helpers: &live, known: &known };
        let raw = |life: &str| format!("{place}<{}>", if life.is_empty() { "'_" } else { life });
        for (_, _, n) in &members {
            let a = &w.imps[*n];
            self.set_raw(*n, &raw(&a.life));
            for m in &a.methods {
                self.de_body(a.file, m, &mode);
            }
        }
        for h in w.helpers.iter().filter(|h| live.contains(&h.m.name)) {
            let lf = h.m.generics.iter().chain(&h.m.tail).cloned().collect::<TokenStream>();
            let lf = lifetimes(&lf.to_string()).into_iter().next().unwrap_or_else(|| l.to_string());
            self.helper(h, &raw(&lf), &mode);
        }
        for p in parts {
            if let Some((b, _)) = path_of(&p.ty) {
                self.open(&b, im.file);
            }
            if let Some(&n) = p.imps.get("VariantAccess").filter(|_| !p.loose) {
                let a = &w.imps[n];
                if self.set_raw(n, &raw(&a.life)) {
                    for m in &a.methods {
                        self.de_body(a.file, m, &mode);
                    }
                }
            }
        }
        let (pl, stn) = (format!("__Yer{id}"), format!("__Durum{id}"));
        let ph = format!("::core::marker::PhantomData<&{l} ()>");
        let mut c = format!("\n{ALLOW}pub enum {pl}<{l}> {{\n");
        for (t, ty, _) in &members {
            let _ = writeln!(c, "    {t}(::core::option::Option<{ty}>),");
        }
        let _ = write!(c, "    __Bos({ph}),\n}}\n{ALLOW}impl<{l}> {pl}<{l}> {{ #[inline] pub fn __bos() -> Self {{ {pl}::__Bos(::core::marker::PhantomData) }} }}\n");
        for (t, ty, _) in &members {
            let _ = writeln!(
                c,
                "{ALLOW}impl<{l}> ::core::convert::From<{ty}> for {pl}<{l}> {{ #[inline] fn from(it: {ty}) -> Self {{ {pl}::{t}(::core::option::Option::Some(it)) }} }}"
            );
        }
        let _ = writeln!(c, "{ALLOW}pub enum {stn}<{l}> {{");
        for p in parts {
            let _ = writeln!(c, "    {}({}),", p.tag, p.ty);
        }
        let _ = write!(c, "    __Bos({ph}),\n}}\n");
        for p in parts {
            let _ = writeln!(c, "{ALLOW}impl<{l}> ::core::convert::From<{0}> for {stn}<{l}> {{ #[inline] fn from(it: {0}) -> Self {{ {stn}::{1}(it) }} }}", p.ty, p.tag);
            if !p.loose {
                let _ = writeln!(
                    c,
                    "{ALLOW}impl<{l}> __Geri{id}<{l}> for {} {{ #[inline] fn __geri(s: {stn}<{l}>) -> Self {{ match s {{ {stn}::{}(it) => it, _ => ::core::unreachable!() }} }} }}",
                    p.ty, p.tag
                );
            }
        }
        let _ = writeln!(c, "{ALLOW}pub trait __Geri{id}<{l}>: Sized {{ fn __geri(s: {stn}<{l}>) -> Self; }}");
        let err = unself(&im.assoc["Error"], &im.assoc, &im.self_ty);
        let bad = format!("            _ => ::core::result::Result::Err({st}::de::Error::custom({ORDER:?})),\n");
        let _ = write!(c, "{ALLOW}impl<{l}> {st}::de::Raw<{l}> for {pl}<{l}> {{\n    type Error = {err};\n    type State = {stn}<{l}>;\n");
        for (n, a) in DE_RAW {
            let sep = if a.is_empty() { "" } else { ", " };
            let arms: String = members.iter().map(|(t, _, _)| format!("            {pl}::{t}(it) => match it.take() {{ ::core::option::Option::Some(it) => {st}::de::Deserializer::deserialize_{n}(it, {}visitor), _ => ::core::result::Result::Err({st}::de::Error::custom({ORDER:?})) }},\n", arg_names(a))).collect();
            let _ = writeln!(
                c,
                "    #[inline]\n    fn raw_{n}<__V: {st}::de::Accept<{l}, Self>>(&mut self, {a}{sep}visitor: __V) -> ::core::result::Result<__V::Value, {err}> {{\n        match self {{\n{arms}{bad}        }}\n    }}\n    #[inline]\n    fn key_{n}<__V: {st}::de::Accept<{l}, Self>>(&mut self, {a}{sep}visitor: __V) -> ::core::result::Result<__V::Value, {err}> {{ self.raw_{n}({}visitor) }}",
                arg_names(a)
            );
        }
        for (fun, tr, call, ret) in [
            ("raw_next_element", "SeqAccess", "next_element_seed", "::core::option::Option<__T::Value>"),
            ("raw_next_key", "MapAccess", "next_key_seed", "::core::option::Option<__T::Value>"),
            ("raw_next_value", "MapAccess", "next_value_seed", "__T::Value"),
        ] {
            let mut body = String::new();
            for p in parts {
                let Some(&n) = p.imps.get(tr) else { continue };
                let r = raw(&w.imps[n].life);
                let _ = if self.grab_copy(n, call, &r, &one, None) {
                    writeln!(body, "            {stn}::{}(it) => it.__grab_{call}(seed),", p.tag)
                } else {
                    writeln!(body, "            {stn}::{}(it) => {st}::de::{tr}::{call}(it, {st}::de::Seed(seed)),", p.tag)
                };
            }
            let _ = writeln!(
                c,
                "    #[inline]\n    fn {fun}<__T: {st}::de::Grab<{l}, Self>>(&mut self, state: &mut {stn}<{l}>, seed: __T) -> ::core::result::Result<{ret}, {err}> {{\n        match state {{\n{body}{bad}        }}\n    }}"
            );
        }
        let hints: String = parts
            .iter()
            .map(|p| (p, self.hint(p, "it", &st)))
            .filter(|(_, h)| h.contains("size_hint"))
            .map(|(p, h)| format!("            {stn}::{}(it) => {h},\n", p.tag))
            .collect();
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_size_hint(&self, state: &{stn}<{l}>) -> ::core::option::Option<usize> {{\n        match state {{\n{hints}            _ => ::core::option::Option::None,\n        }}\n    }}"
        );
        let mut var = String::new();
        for p in parts {
            let Some(&n) = p.imps.get("EnumAccess") else { continue };
            let r = raw(&w.imps[n].life);
            let call = if self.grab_copy(n, "variant_seed", &r, &one, None) {
                "it.__grab_variant_seed(seed)".to_string()
            } else {
                format!("{st}::de::EnumAccess::variant_seed(it, {st}::de::Seed(seed))")
            };
            let _ = writeln!(var, "            {stn}::{}(it) => {{ let (__v, __w) = {call}?; *state = ::core::convert::From::from(__w); ::core::result::Result::Ok(__v) }}", p.tag);
        }
        let _ = writeln!(
            c,
            "    #[inline]\n    fn raw_variant<__T: {st}::de::Grab<{l}, Self>>(&mut self, state: &mut {stn}<{l}>, seed: __T) -> ::core::result::Result<__T::Value, {err}> {{\n        match ::core::mem::replace(state, {stn}::__Bos(::core::marker::PhantomData)) {{\n{var}{bad}        }}\n    }}"
        );
        // `raw_of` sahipli parçada `x`'i verir: her uygulamanın kendi ömrüyle.
        let join = |p: &Part| (format!("{}(it)", p.tag), "it".to_string());
        let x = raw(l);
        c.push_str(&self.variants(&st, l, &err, &format!("{stn}<{l}>"), &stn, parts, &join, &one, &x, &bad));
        let human: String = members
            .iter()
            .filter(|(_, _, n)| w.imps[*n].methods.iter().any(|m| m.name == "is_human_readable"))
            .map(|(t, _, _)| format!(" {pl}::{t}(::core::option::Option::Some(it)) => {st}::de::Deserializer::is_human_readable(it),"))
            .collect();
        let _ = writeln!(c, "    fn raw_is_human_readable(&self) -> bool {{ match self {{{human} _ => true }} }}\n}}");
        self.after(im.file, im.end, &c);
    }
}

/// Bir adımın öncesi ve sonrası. Hatadan sonra da çağrılabildiği için kalan alanlar hep geri konur; `Drop`'lu tipte
/// düşürme hatada hemen çalışır, sonraki çağrı hata alır.
fn guard(drops: bool, error: &str) -> (String, &'static str) {
    if drops {
        return (format!("if __r.__bitti() {{ return ::core::result::Result::Err({error}::custom({ORDER:?})); }} "), "if __o.is_ok() { *__r = __it.__kalan(); }");
    }
    (String::new(), "*__r = __it.__kalan();")
}

fn inner_decl(g: &syn::Generics) -> String {
    let p = &g.params;
    quote::quote!(#p).to_string()
}

/// Tanımın parametreleri → bu uygulamadaki argümanlar.
fn arg_map(d: &Def, self_ty: &str) -> HashMap<String, String> {
    let (names, args) = (param_names(&d.gens), path_of(self_ty).map(|p| p.1).unwrap_or_default());
    if names.len() == args.len() {
        return names.into_iter().zip(args).collect();
    }
    let types = |v: Vec<String>| v.into_iter().filter(|a| !a.starts_with('\'')).collect::<Vec<_>>();
    types(names).into_iter().zip(types(args)).collect()
}

/// Fonksiyon gövdesindeki yerel biçim ve parça tiplerini (bincode'un `Access`'i) modüle taşır; dışarıdan adıyla
/// anılabilsin.
fn hoist(text: &str) -> Option<String> {
    let t: Vec<TokenTree> = text.parse::<TokenStream>().ok()?.into_iter().collect();
    let mut edits: Vec<Edit> = vec![];
    let mut n = 0;
    let mut i = 0;
    while i < t.len() {
        // Kök düzeyindeki `fn` ya da bir uygulamanın metotları.
        let (list, z) = if let Some((im, z)) = read_impl(&t, i) {
            (if DE.contains(&im.trait_name.as_str()) { methods(im.body.stream()) } else { vec![] }, z)
        } else if is_i(&t[i], "fn") {
            let z = (i..t.len()).find(|&z| group(&t[z], Delimiter::Brace).is_some() || is_p(&t[z], ';')).unwrap_or(t.len() - 1);
            (methods(t[i..=z].iter().cloned().collect()), z)
        } else {
            i += 1;
            continue;
        };
        let at = end(&t[z]);
        for m in list {
            let Some(body) = &m.body else { continue };
            let b: Vec<TokenTree> = body.stream().into_iter().collect();
            let mut items: Vec<(usize, usize)> = vec![];
            let mut names = vec![];
            let mut access = false;
            let mut k = 0;
            while k < b.len() {
                if let Some((im2, e)) = read_impl(&b, k) {
                    access |= ACCESS.contains(&im2.trait_name.as_str());
                    items.push((start(&b[k]), end(&b[e])));
                    k = e;
                } else if is_i(&b[k], "struct")
                    && let Some(TokenTree::Ident(name)) = b.get(k + 1)
                    && let Some(e) = (k..b.len()).find(|&e| is_p(&b[e], ';') || group(&b[e], Delimiter::Brace).is_some())
                {
                    names.push(name.to_string());
                    let mut a = k;
                    while a >= 2 && group(&b[a - 1], Delimiter::Bracket).is_some() && is_p(&b[a - 2], '#') {
                        a -= 2;
                    }
                    items.push((start(&b[a]), end(&b[e])));
                    k = e;
                }
                k += 1;
            }
            if !access {
                continue;
            }
            n += 1;
            let map: HashMap<String, String> = names.iter().map(|x| (x.clone(), format!("__{x}{n}"))).collect();
            let mut moved = String::new();
            for (a, z) in &items {
                let mut item = rename(&text[*a..*z], &map);
                // Hata tipi `Raw`'ın arayüzünde anılır: özel kalamaz (modülün kendisi görünürlüğünü korur).
                if let Some(p) = toks(&item).iter().position(|x| is_i(x, "struct")).map(|p| start(&toks(&item)[p])).filter(|_| !item.starts_with("impl")) {
                    item.insert_str(p, "pub ");
                }
                let _ = write!(moved, "\n#[doc(hidden)]\n#[allow(warnings)]\n{item}\n");
                edits.push((*a, *z, String::new()));
            }
            let mut left = vec![];
            rename_edits(&b, &map, &mut left);
            edits.extend(left.into_iter().filter(|e| !items.iter().any(|(a, z)| e.0 >= *a && e.1 <= *z)));
            edits.push((at, at, moved));
        }
        i = z + 1;
    }
    (n > 0).then(|| apply(text, edits))
}

fn rename_edits(ts: &[TokenTree], map: &HashMap<String, String>, edits: &mut Vec<Edit>) {
    for t in ts {
        match t {
            TokenTree::Ident(i) => {
                if let Some(v) = map.get(&i.to_string()) {
                    edits.push((start(t), end(t), v.clone()));
                }
            }
            TokenTree::Group(g) => rename_edits(&g.stream().into_iter().collect::<Vec<_>>(), map, edits),
            _ => {}
        }
    }
}
fn rename(s: &str, map: &HashMap<String, String>) -> String {
    let mut e = vec![];
    rename_edits(&toks(s), map, &mut e);
    apply(s, e)
}

/// Derler; hataların (dosya, bayt) yerleri. `None`: hata yok.
fn check(root: &Path, pkg: &str, extra: &[&str]) -> Option<Vec<(String, Vec<(PathBuf, usize)>)>> {
    let out = std::process::Command::new("cargo")
        .args(["check", "-q", "--lib", "--message-format=json", "-p", &crate::pkg_spec(root, pkg)])
        .args(extra)
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        return None;
    }
    let mut errs = vec![];
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let m = &v["message"];
        if m["level"] != "error" {
            continue;
        }
        let mut at = vec![];
        fn spans(v: &serde_json::Value, root: &Path, at: &mut Vec<(PathBuf, usize)>) {
            for s in v["spans"].as_array().into_iter().flatten() {
                let mut s = Some(s);
                while let Some(x) = s {
                    if let (Some(f), Some(b)) = (x["file_name"].as_str(), x["byte_start"].as_u64()) {
                        at.push((root.join(f), b as usize));
                    }
                    s = x["expansion"].get("span");
                }
            }
            for c in v["children"].as_array().into_iter().flatten() {
                spans(c, root, at);
            }
        }
        spans(m, root, &mut at);
        if !at.is_empty() {
            errs.push((m["message"].as_str().unwrap_or("").to_string(), at));
        }
    }
    Some(errs)
}

/// Bir yerin içinde bulunduğu en yakın işaretli parça.
fn unit_at(text: &str, at: usize) -> Option<Unit> {
    let mut head = text.get(..at)?;
    let mut closed: Vec<&str> = vec![];
    while let Some(p) = head.rfind("/*r2r") {
        let id = head[p + 6..].split("*/").next()?;
        if head[p + 5..].starts_with('>') {
            closed.push(id);
        } else if closed.last() == Some(&id) {
            closed.pop();
        } else {
            let mut n = id.split('.');
            return Some((n.next()?.parse().ok()?, n.next()?.parse().ok()?, n.next()?.parse().ok()?));
        }
        head = &head[..p];
    }
    None
}

fn unmark(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(p) = rest.find("/*r2r") {
        out.push_str(&rest[..p]);
        rest = rest[p..].split_once("*/").map_or("", |x| x.1);
    }
    out + rest
}

/// Bağlanmış crate'i düz yola alır. Dönüş: rapor satırları.
pub(crate) fn run(root: &Path, dir: &Path, pkg: &str, others: &HashSet<PathBuf>, serde: &dyn Fn(&str) -> String) -> Vec<String> {
    let mut paths = Vec::new();
    rust_files_all(&dir.join("src"), others, &mut paths);
    paths.retain(|p| !p.starts_with(dir.join("src/bin")));
    let read = |p: &PathBuf| fs::read_to_string(p).unwrap_or_default();
    let mut notes = vec![];
    if let Some(e) = check(root, pkg, &[]) {
        let first = e.first().map(|e| e.0.clone()).unwrap_or_default();
        return vec![format!("düz yol denenmedi: yedek yolla derlenmiyor ({first})")];
    }
    // Varsayılanda kapalı özellikler de derlenebiliyorsa her adım onlarla da sınanır.
    let all = check(root, pkg, &["--all-features"]).is_none();
    let failed = |r: &Path| check(r, pkg, &[]).or_else(|| if all { check(r, pkg, &["--all-features"]) } else { None });
    let before: Vec<String> = paths.iter().map(read).collect();
    for (p, t) in paths.iter().zip(&before) {
        if let Some(new) = hoist(t) {
            fs::write(p, new).ok();
            if let Some(e) = check(root, pkg, &[]) {
                if std::env::var("R2R_BICIM_AYRINTI").is_ok() {
                    eprintln!("{}: yerel tipler taşınmadı: {:?}", p.display(), e.iter().map(|x| &x.0).take(4).collect::<Vec<_>>());
                }
                fs::write(p, t).ok();
            }
        }
    }
    let mut w = World { files: vec![], imps: vec![], defs: vec![], helpers: vec![], drops: HashSet::new(), mods: vec![], aliases: BTreeMap::new(), gated_mods: BTreeMap::new() };
    for p in &paths {
        let text = read(p);
        w.files.push(Src { path: p.clone(), serde: serde(&text), text });
    }
    for i in 0..w.files.len() {
        if let Ok(ts) = w.files[i].text.parse() {
            let m = module_of(dir, &w.files[i].path);
            gather(&mut w, i, ts, &m);
        }
    }
    for d in &mut w.defs {
        d.drops = w.drops.contains(&d.name);
    }
    // Aynı yuvada ancak aynı koşullara bağlı modüllerin tipleri anılabilir.
    for im in &mut w.imps {
        let mut g: Vec<String> = w.gated_mods.iter().filter(|(m, _)| im.module == **m || im.module.starts_with(&format!("{m}::"))).map(|(_, c)| c.clone()).collect();
        g.sort();
        g.dedup();
        im.gate = g.join(" ");
    }
    let (groups, why) = w.plan();
    let mut good: Vec<usize> = vec![];
    let mut back: HashSet<Unit> = HashSet::new();
    let write_all = |texts: &[String]| {
        for (f, t) in w.files.iter().zip(texts) {
            if read(&f.path) != *t {
                fs::write(&f.path, t).ok();
            }
        }
    };
    let render = |ids: &[usize], back: &HashSet<Unit>| -> Vec<String> {
        let mut r = Render { w: &w, back, out: Out { edits: vec![vec![]; w.files.len()], after: BTreeMap::new(), done: HashSet::new() }, seen: HashSet::new() };
        for &g in ids {
            r.group(g, &groups[g]);
        }
        r.rest();
        let Out { mut edits, after, .. } = r.out;
        for ((f, at), code) in after {
            edits[f].push((at, at, code));
        }
        w.files.iter().zip(edits).map(|(f, e)| apply(&f.text, e)).collect()
    };
    for (id, g) in groups.iter().enumerate() {
        let what = match g {
            Group::SerBorrowed { imp, .. } | Group::SerOwned { imp, .. } => format!("`{}` (yazma)", w.imps[*imp].self_ty),
            Group::DeBorrowed { imp, .. } => format!("`{}` (okuma)", w.imps[*imp].self_ty),
            Group::DeOwned { imps, .. } => format!("{} (okuma)", imps.iter().map(|i| format!("`{}`", w.imps[*i].self_ty)).collect::<Vec<_>>().join(", ")),
        };
        let mut ids = good.clone();
        ids.push(id);
        let saved = back.clone();
        let mut last = String::new();
        let mut ok = false;
        for _ in 0..25 {
            let texts = render(&ids, &back);
            write_all(&texts);
            let Some(errs) = failed(root) else {
                ok = true;
                break;
            };
            // Yardımcı metodun imzası tutmuyorsa onu çağıranlar da hata verir: önce yalnız yardımcılar geri döner.
            let is_helper = |u: &Unit| w.helpers.iter().any(|h| h.file == u.0 && h.m.body.as_ref().is_some_and(|b| inner(b).0 == u.1));
            let mut hits: Vec<Unit> = vec![];
            for (msg, at) in &errs {
                let place = |p: &PathBuf| w.files.iter().position(|f| f.path == *p || fs::canonicalize(p).is_ok_and(|c| c == f.path));
                let line_helper = || {
                    at.iter().find_map(|(p, b)| {
                        let i = place(p)?;
                        let a = texts[i].get(..*b)?.rfind('\n').map_or(0, |x| x + 1);
                        let line = texts[i].get(a..)?.lines().next()?;
                        w.helpers.iter().filter(|h| line.contains("fn ") && h.file == i && has_ident(line, &h.m.name)).find_map(|h| {
                            let u = (h.file, inner(h.m.body.as_ref()?).0, 0);
                            (!back.contains(&u)).then_some(u)
                        })
                    })
                };
                // Makro gövdesindeki bir çağrı gibi işaretsiz yer: satırda adı geçen yardımcı eski hâline döner.
                let called = || {
                    at.iter().find_map(|(p, b)| {
                        let i = place(p)?;
                        let a = texts[i].get(..*b)?.rfind('\n').map_or(0, |x| x + 1);
                        let line = texts[i].get(a..)?.lines().next()?;
                        w.helpers.iter().filter(|h| has_ident(line, &h.m.name)).find_map(|h| {
                            let u = (h.file, inner(h.m.body.as_ref()?).0, 0);
                            (!back.contains(&u)).then_some(u)
                        })
                    })
                };
                let marked = || at.iter().find_map(|(p, b)| unit_at(&texts[place(p)?], *b)).filter(|u| !back.contains(u));
                match line_helper().or_else(marked).or_else(called) {
                    Some(u) => hits.push(u),
                    None => last = format!("{msg} ({})", at.first().map(|a| format!("{}:{}", a.0.display(), a.1)).unwrap_or_default()),
                }
            }
            if hits.iter().any(is_helper) {
                hits.retain(is_helper);
            }
            let new = hits.into_iter().filter(|u| back.insert(*u)).count();
            if std::env::var("R2R_BICIM_AYRINTI").is_ok() {
                eprintln!("{what}: {} hata, {new} metot geri; {last}", errs.len());
                for (m, at) in errs.iter().take(6) {
                    let line = at.first().and_then(|(p, b)| {
                        let t = &texts[w.files.iter().position(|f| f.path == *p)?];
                        let a = t.get(..*b)?.rfind('\n').map_or(0, |x| x + 1);
                        t.get(a..)?.lines().next().map(|l| l.trim().chars().take(140).collect::<String>())
                    });
                    eprintln!("    {m} | {}", line.unwrap_or_default());
                }
            }
            let stop = std::env::var("R2R_BICIM_BIRAK").is_ok_and(|v| what.contains(&v));
            if new == 0 || stop {
                if stop {
                    return vec![format!("{what}: bırakıldı: {last}")];
                }
                break;
            }
        }
        if ok {
            // İkinci denemede tutan yer düz yoldadır.
            let texts = render(&ids, &back);
            let n = back.difference(&saved).filter(|u| u.2 & 2 == 0 && (back.contains(&(u.0, u.1, u.2 | 2)) || !texts[u.0].contains(&mark((u.0, u.1, u.2 | 2)).0))).count();
            notes.push(format!("{what}: düz yolda{}", if n > 0 { format!("; {n} yer yedek yolda") } else { String::new() }));
            good = ids;
        } else {
            back = saved;
            notes.push(format!("{what}: yedek yolda ({last})"));
        }
    }
    let texts: Vec<String> = render(&good, &back).iter().map(|t| unmark(t)).collect();
    write_all(&texts);
    if failed(root).is_some() {
        for (p, t) in paths.iter().zip(&before) {
            fs::write(p, t).ok();
        }
        return vec!["düz yol geri alındı: son hâli derlenmedi".into()];
    }
    notes.extend(why.into_iter().map(|n| format!("{n}: yedek yolda")));
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeds(body: &str, back: &[u8]) -> String {
        let f = Src { path: PathBuf::new(), serde: "::serde".into(), text: body.into() };
        let back: HashSet<Unit> = back.iter().map(|k| (0, 0, *k)).collect();
        let mut edits = vec![];
        seed_calls(body.parse().unwrap(), "seed", &|e| e.to_string(), Some("MapKey"), &f, &Site { file: 0, from: 0, copy: true, back: &back }, &mut edits);
        unmark(&apply(body, edits))
    }

    #[test]
    fn seed_goes_direct_then_ready_then_back() {
        let b = "seed.deserialize(BorrowedStrDeserializer::new(s))";
        assert_eq!(seeds(b, &[]), "::serde::de::Grab::grab(seed, BorrowedStrDeserializer::new(s))");
        assert_eq!(seeds(b, &[1]), "::serde::de::Ready::feed(BorrowedStrDeserializer::new(s), seed)");
        assert_eq!(seeds(b, &[1, 3]), "::serde::de::Seed(seed).deserialize(BorrowedStrDeserializer::new(s))");
        assert_eq!(seeds("seed.deserialize(&mut *self.de)", &[1]), "::serde::de::Seed(seed).deserialize(&mut *self.de)");
        assert_eq!(seeds("seed.deserialize(MapKey { de: d })", &[]), "::serde::de::Grab::grab_key(seed, (MapKey { de: d }).__anahtar())");
    }

    #[test]
    fn error_place_is_the_innermost_open_mark() {
        let t = "/*r2r<0.5.0*/ a /*r2r<0.9.2*/ b /*r2r>0.9.2*/ c /*r2r>0.5.0*/ d";
        assert_eq!(unit_at(t, t.find('b').unwrap()), Some((0, 9, 2)));
        assert_eq!(unit_at(t, t.find('c').unwrap()), Some((0, 5, 0)));
        assert_eq!(unit_at(t, t.find('d').unwrap()), None);
    }
}
