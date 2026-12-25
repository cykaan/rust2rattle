//! Kapıların bağlanması: Rust'ta kalan iş (ağ isteği, `git` çalıştırmak) Rattle programına gerçekten bağlanır.
//!
//! Programın Rust hâli (`r2r-bag` özelliğiyle) Rattle'ın dış kod imgesine girer. Aradaki tek dış fonksiyon bayt alır, bayt
//! verir (`r2r_kopru.rt`, yalnız programın `main`'inde); kütüphaneler dış kod görmez, kanıtları ve testleri değişmez.
//! - kapı (`x_kapi.rs`): göstericisi boşsa isteği bayta çevirip `crate::r2r_bag::iste`'ye verir; cevap yoksa eskisi gibi,
//! - kabuk (`x_kabuk.rs`): `r2r_bag_<kimlik>` isteği açar, gerçek fonksiyonu çağırır, sonucu bayta çevirir,
//! - `r2r_bag.rs`: iki tarafın ortak çevirisi, crate'in dağıtıcısı ve komut çalıştırma.
//!
//! Sınırlar: `set_var` ile sonradan değişen ortam Rust tarafında görünmez; `anyhow` hatası iletileriyle taşınır.
//! Taşınamayan imza (genel tip, kapanış, özel alanlı dış yapı) bağlanmaz: kapı eskisi gibi durur ya da hata döndürür.

use super::*;
use quote::{ToTokens, format_ident, quote};

pub(crate) const FEATURE: &str = "r2r-bag";

const LEAVES: &[&str] = &["u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64", "bool", "char", "String", "PathBuf", "OsString", "Duration"];

/// Bir crate'in bağlanan kapılarının ortak durumu.
struct Scope<'a> {
    krate: &'a str,
    types: &'a dizi::Types,
    /// `serde_json`, `anyhow` bağımlılıkta mı.
    json: bool,
    anyhow: bool,
    /// Crate komut çalıştırıyor (`r2r_komut.rs`).
    command: bool,
    /// Kabuğu bildiren dosya: kendi yapıları burada aranır (özel alanları çocuk modül görür).
    parent: syn::File,
    parent_path: PathBuf,
    /// Çevirisi yazılmış tipler (crate'te bir kez).
    done: &'a mut HashSet<String>,
    /// Bu kapının dosyalarına eklenecek çeviriler.
    impls: String,
}

fn arg(p: &syn::PathSegment) -> Option<Vec<syn::Type>> {
    match &p.arguments {
        syn::PathArguments::None => Some(vec![]),
        syn::PathArguments::AngleBracketed(a) => {
            a.args.iter().filter(|g| !matches!(g, syn::GenericArgument::Lifetime(_))).map(|g| if let syn::GenericArgument::Type(t) = g { Some(t.clone()) } else { None }).collect()
        }
        syn::PathArguments::Parenthesized(_) => None,
    }
}

impl Scope<'_> {
    /// Sahipli değer olarak taşınabilir mi; gerekiyorsa çevirisini yazar.
    fn owned(&mut self, t: &syn::Type, depth: usize) -> bool {
        if depth > 12 {
            return false;
        }
        match t {
            syn::Type::Paren(p) => self.owned(&p.elem, depth + 1),
            syn::Type::Array(a) => self.owned(&a.elem, depth + 1),
            syn::Type::Tuple(t) => t.elems.len() <= 6 && t.elems.iter().all(|e| self.owned(e, depth + 1)),
            syn::Type::Path(p) if p.qself.is_none() => {
                let Some(last) = p.path.segments.last() else { return false };
                let (name, single) = (last.ident.to_string(), p.path.segments.len() == 1);
                let Some(args) = arg(last) else { return false };
                match (name.as_str(), args.len()) {
                    ("Vec" | "Option" | "Box" | "Result", 1) | ("Result", 2) => return args.iter().all(|a| self.owned(a, depth + 1)),
                    (_, 1..) => return false,
                    _ => {}
                }
                if LEAVES.contains(&name.as_str()) {
                    return true;
                }
                let whole = p.path.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::");
                match whole.as_str() {
                    "Value" | "serde_json::Value" if self.json => return true,
                    "Error" | "anyhow::Error" if self.anyhow => return true,
                    "io::Error" | "std::io::Error" => return true,
                    _ => {}
                }
                if single && let Some(found) = self.local(&name, depth) {
                    return found;
                }
                if self.types.full(t).is_none() {
                    return false;
                }
                for (path, fields) in self.types.built() {
                    if self.done.insert(path.clone()) {
                        let names: Vec<String> = fields.iter().map(|(f, _)| f.clone()).collect();
                        self.impls += &record(&path, &names);
                    }
                }
                for (path, e) in self.types.built_enums() {
                    if self.done.insert(path.clone()) {
                        self.impls += &variants(&path, &e);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Kabuğun üst dosyasında yazılı yapı ya da enum; `None`: orada yok.
    fn local(&mut self, name: &str, depth: usize) -> Option<bool> {
        let item = self.parent.items.iter().find(|i| match i {
            syn::Item::Struct(s) => s.ident == name,
            syn::Item::Enum(e) => e.ident == name,
            _ => false,
        })?;
        let item = item.clone();
        let key = format!("{}#{name}", self.parent_path.display());
        if self.done.contains(&key) {
            return Some(true);
        }
        self.done.insert(key.clone());
        let (types, text) = match &item {
            syn::Item::Struct(s) if s.generics.params.is_empty() => {
                let types: Vec<syn::Type> = s.fields.iter().map(|f| f.ty.clone()).collect();
                let names: Vec<String> = s.fields.iter().enumerate().map(|(n, f)| f.ident.as_ref().map_or(n.to_string(), |i| i.to_string())).collect();
                (types, record(name, &names))
            }
            syn::Item::Enum(e) if e.generics.params.is_empty() => (e.variants.iter().flat_map(|v| v.fields.iter().map(|f| f.ty.clone())).collect(), variants(name, e)),
            _ => return Some(false),
        };
        if !types.iter().all(|t| self.owned(t, depth + 1)) {
            self.done.remove(&key);
            return Some(false);
        }
        self.impls += &text;
        Some(true)
    }
}

fn record(path: &str, fields: &[String]) -> String {
    let write: String = fields.iter().map(|f| format!("crate::r2r_bag::Yaz::yaz(&self.{f}, o);")).collect();
    let read: String = fields.iter().map(|f| format!("{f}: crate::r2r_bag::Oku::oku(b, i),")).collect();
    implement(path, &write, &format!("{path} {{ {read} }}"))
}

fn implement(path: &str, write: &str, read: &str) -> String {
    format!(
        "impl crate::r2r_bag::Yaz for {path} {{ fn yaz(&self, o: &mut Vec<u8>) {{ {write} }} }}\n\
         impl crate::r2r_bag::Oku for {path} {{ fn oku(b: &[u8], i: &mut usize) -> Self {{ {read} }} }}\n\n"
    )
}

fn variants(name: &str, e: &syn::ItemEnum) -> String {
    let (mut write, mut read) = (String::new(), String::new());
    for (n, v) in e.variants.iter().enumerate() {
        let fields: Vec<String> = v.fields.iter().enumerate().map(|(n, f)| f.ident.as_ref().map_or(n.to_string(), |i| i.to_string())).collect();
        let bind: String = fields.iter().enumerate().map(|(n, f)| format!("{f}: x{n},")).collect();
        let each: String = (0..fields.len()).map(|n| format!("crate::r2r_bag::Yaz::yaz(x{n}, o);")).collect();
        let take: String = fields.iter().map(|f| format!("{f}: crate::r2r_bag::Oku::oku(b, i),")).collect();
        let id = &v.ident;
        write += &format!("{name}::{id} {{ {bind} }} => {{ crate::r2r_bag::Yaz::yaz(&{n}u32, o); {each} }}");
        read += &format!("{n}u32 => {name}::{id} {{ {take} }},");
    }
    implement(name, &format!("match self {{ {write} }}"), &format!("match <u32 as crate::r2r_bag::Oku>::oku(b, i) {{ {read} _ => panic!(\"{name}\") }}"))
}

/// Parametrenin Rust tarafındaki sahipli hâli ve çağrıya veriliş biçimi.
enum Pass {
    /// (sahipli tip, geçiş ifadesinin öneki ve soneki, geri yazılır mı)
    Plain(syn::Type, &'static str, &'static str, bool),
    /// Dış tip (`ureq::Agent`): numarayla. `true`: referans.
    Opaque(syn::Type, bool),
    /// `&Command` / `&mut Command`.
    Command(syn::Type, bool),
}

fn owned_of(t: &syn::Type) -> syn::Type {
    match t {
        syn::Type::Path(p) if p.path.is_ident("str") => syn::parse_quote!(String),
        syn::Type::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "Path") => syn::parse_quote!(std::path::PathBuf),
        syn::Type::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "OsStr") => syn::parse_quote!(std::ffi::OsString),
        syn::Type::Slice(s) => {
            let e = &s.elem;
            syn::parse_quote!(Vec<#e>)
        }
        t => t.clone(),
    }
}

/// Kapıdaki karşılığı `r2r_dis::X` mi (`ureq::Agent`).
fn opaque_name(gate: &syn::Type) -> Option<String> {
    let syn::Type::Path(p) = gate else { return None };
    (p.path.segments.iter().any(|s| s.ident == "r2r_dis")).then(|| p.path.segments.last().map(|s| s.ident.to_string()))?
}

fn pass(s: &mut Scope, real: &syn::Type, gate: &syn::Type) -> Option<Pass> {
    match (real, gate) {
        (syn::Type::Reference(r), syn::Type::Reference(g)) => {
            if opaque_name(&g.elem).is_some() {
                return r.mutability.is_none().then(|| Pass::Opaque((*r.elem).clone(), true));
            }
            let t = owned_of(&r.elem);
            let changed = r.mutability.is_some();
            // Komut geri yazılmaz: çağrıdan sonra değişen bir yanı yok.
            if s.command && matches!(&t, syn::Type::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "Command")) {
                return Some(Pass::Command(t, changed));
            }
            // `&mut [T]`, `&mut str` geri yazılamaz (boyu değişmeyen dilim): elle kalır.
            if changed && t.to_token_stream().to_string() != r.elem.to_token_stream().to_string() {
                return None;
            }
            s.owned(&t, 0).then(|| Pass::Plain(t, if changed { "&mut " } else { "&" }, "", changed))
        }
        (_, g) if opaque_name(g).is_some() => Some(Pass::Opaque(real.clone(), false)),
        (syn::Type::Path(p), _) => {
            let last = p.path.segments.last()?;
            if last.ident == "Option"
                && let Some([syn::Type::Reference(r)]) = arg(last).as_deref()
            {
                let t = owned_of(&r.elem);
                let same = t.to_token_stream().to_string() == r.elem.to_token_stream().to_string();
                return (r.mutability.is_none() && s.owned(&t, 0)).then(|| Pass::Plain(syn::parse_quote!(Option<#t>), "", if same { ".as_ref()" } else { ".as_deref()" }, false));
            }
            s.owned(real, 0).then(|| Pass::Plain(real.clone(), "", "", false))
        }
        _ => s.owned(real, 0).then(|| Pass::Plain(real.clone(), "", "", false)),
    }
}

/// Dönüş tipi: kendisi ya da `Result`/`Option` içinde dış tip olabilir. Dış tipler `(Rust tipi, kapıdaki ad)` olarak eklenir.
fn returned(s: &mut Scope, real: &syn::Type, gate: &syn::Type, opaque: &mut Vec<(syn::Type, String)>) -> bool {
    if let Some(n) = opaque_name(gate) {
        opaque.push((real.clone(), n));
        return true;
    }
    if let (syn::Type::Path(r), syn::Type::Path(g)) = (real, gate)
        && let (Some(r), Some(g)) = (r.path.segments.last(), g.path.segments.last())
        && ["Result", "Option"].contains(&r.ident.to_string().as_str())
        && let (Some(ra), Some(ga)) = (arg(r), arg(g))
        && let (Some(r0), Some(g0)) = (ra.first(), ga.first())
    {
        return returned(s, r0, g0, opaque) && ra[1..].iter().all(|t| s.owned(t, 0));
    }
    s.owned(real, 0)
}

fn no_lifetimes(t: &syn::Type) -> syn::Type {
    use syn::visit_mut::VisitMut;
    struct V;
    impl VisitMut for V {
        fn visit_type_reference_mut(&mut self, r: &mut syn::TypeReference) {
            r.lifetime = None;
            syn::visit_mut::visit_type_reference_mut(self, r);
        }
    }
    let mut t = t.clone();
    V.visit_type_mut(&mut t);
    t
}

/// Kapının gövdesindeki `None => ..` kolu: bağlıysa dışarı sorar.
fn wire(body: &mut syn::Block, ask: &proc_macro2::TokenStream) -> bool {
    let Some(syn::Stmt::Expr(syn::Expr::Match(m), None)) = body.stmts.last_mut() else { return false };
    let Some(a) = m.arms.iter_mut().find(|a| matches!(&a.pat, syn::Pat::Ident(i) if i.ident == "None")) else { return false };
    let old = &a.body;
    *a.body = syn::parse_quote!({ #ask #old });
    true
}

struct Wired {
    gate: String,
    shell: String,
    done: Vec<String>,
    left: Vec<String>,
}

/// Bir kapı–kabuk çiftinin iki tarafını yazar.
fn pair(s: &mut Scope, gate_text: &str, shell_text: &str, id: &str, seen: &mut HashSet<String>) -> Option<Wired> {
    let mut gate = syn::parse_file(gate_text).ok()?;
    let shell = syn::parse_file(shell_text).ok()?;
    let mut real: HashMap<String, (syn::Signature, Option<syn::Type>)> = HashMap::new();
    for i in &shell.items {
        match i {
            syn::Item::Fn(f) => drop(real.insert(f.sig.ident.to_string(), (f.sig.clone(), None))),
            syn::Item::Impl(im) if im.trait_.is_none() => {
                let ty = im.self_ty.to_token_stream().to_string();
                for m in &im.items {
                    if let syn::ImplItem::Fn(f) = m {
                        real.insert(format!("{ty}::{}", f.sig.ident), (f.sig.clone(), Some((*im.self_ty).clone())));
                    }
                }
            }
            _ => {}
        }
    }
    let (mut arms, mut done, mut left) = (vec![], vec![], vec![]);
    let mut opaque: Vec<(syn::Type, String)> = vec![];
    let mut one = |s: &mut Scope, name: String, sig: &syn::Signature, block: &mut syn::Block| {
        if !block.to_token_stream().to_string().contains("KAPI_") {
            return;
        }
        let mut found = vec![];
        match real.get(&name).and_then(|(r, ty)| join(s, &name, id, r, ty.as_ref(), sig, &mut found)) {
            Some((ask, arm)) if wire(block, &ask) => {
                arms.push(arm);
                opaque.append(&mut found);
                done.push(name);
            }
            _ => left.push(name),
        }
    };
    for i in &mut gate.items {
        match i {
            syn::Item::Fn(f) => {
                let sig = f.sig.clone();
                one(s, sig.ident.to_string(), &sig, &mut f.block);
            }
            syn::Item::Impl(im) if im.trait_.is_none() => {
                let ty = im.self_ty.to_token_stream().to_string();
                for m in &mut im.items {
                    if let syn::ImplItem::Fn(f) = m {
                        let sig = f.sig.clone();
                        one(s, format!("{ty}::{}", sig.ident), &sig, &mut f.block);
                    }
                }
            }
            _ => {}
        }
    }
    let mut there = String::new();
    let mut here = String::new();
    for (t, n) in opaque {
        if seen.insert(n.clone()) {
            there += &format!(
                "#[cfg(feature = \"{FEATURE}\")]\nimpl crate::r2r_bag::Yaz for {} {{ fn yaz(&self, o: &mut Vec<u8>) {{ crate::r2r_bag::Yaz::yaz(&crate::r2r_bag::sakla(self.clone()), o); }} }}\n",
                t.to_token_stream()
            );
            here += &format!(
                "impl crate::r2r_bag::Yaz for crate::r2r_dis::{n} {{ fn yaz(&self, o: &mut Vec<u8>) {{ crate::r2r_bag::Yaz::yaz(&self.no, o); }} }}\n\
                 impl crate::r2r_bag::Oku for crate::r2r_dis::{n} {{ fn oku(b: &[u8], i: &mut usize) -> Self {{ crate::r2r_dis::{n} {{ no: crate::r2r_bag::Oku::oku(b, i) }} }} }}\n"
            );
        }
    }
    let head: String = gate_text.lines().take_while(|l| l.starts_with("//") || l.is_empty()).map(|l| format!("{l}\n")).collect();
    let docs: Vec<syn::Attribute> = std::mem::take(&mut gate.attrs).into_iter().filter(|a| !a.path().is_ident("doc")).collect();
    let items = &gate.items;
    let function = format_ident!("r2r_bag_{id}");
    let dispatch = quote! {
        pub(crate) fn #function(ad: &str, b: &[u8]) -> Option<Vec<u8>> {
            let (mut i, mut o) = (0usize, Vec::new());
            let _ = (&mut i, &b);
            match ad {
                #(#arms)*
                _ => return None,
            }
            Some(o)
        }
    };
    let gated: String = s.impls.split("\n\n").filter(|t| !t.is_empty()).map(|t| t.replace("impl crate", &format!("#[cfg(feature = \"{FEATURE}\")]\nimpl crate")) + "\n").collect();
    Some(Wired {
        gate: format!("{head}{}\n\n{}\n{here}{}", quote!(#(#docs)*), items.iter().map(|i| i.to_token_stream().to_string() + "\n\n").collect::<String>(), s.impls),
        shell: format!(
            "{}\n\n// Rattle programının çağırdığı yer (rust2rattle `bagla`): istek bayttan açılır, sonuç bayt olur.\n#[cfg(feature = \"{FEATURE}\")]\n{dispatch}\n\n{there}{gated}",
            shell_text.trim_end()
        ),
        done,
        left,
    })
}

type Two = (proc_macro2::TokenStream, proc_macro2::TokenStream);

/// Tek fonksiyon: (kapının sorusu, Rust tarafının kolu).
fn join(s: &mut Scope, name: &str, id: &str, real: &syn::Signature, ty: Option<&syn::Type>, gate: &syn::Signature, opaque: &mut Vec<(syn::Type, String)>) -> Option<Two> {
    // Programın ve kütüphanesinin aynı adlı dosyaları karışmasın.
    let key = format!("{}/{id}::{name}", s.krate);
    let (mut write, mut read, mut give, mut back, mut after) = (vec![], vec![], vec![], vec![], vec![]);
    for (n, (r, g)) in real.inputs.iter().zip(&gate.inputs).enumerate() {
        let v = format_ident!("a{n}");
        let (rt, gt, outer) = match (r, g) {
            (syn::FnArg::Receiver(r), syn::FnArg::Receiver(_)) => {
                let ty = ty?;
                let t: syn::Type = match (&r.reference, &r.mutability) {
                    (Some(_), Some(_)) => syn::parse_quote!(&mut #ty),
                    (Some(_), None) => syn::parse_quote!(&#ty),
                    _ => ty.clone(),
                };
                (t.clone(), t, quote!(self))
            }
            (syn::FnArg::Typed(r), syn::FnArg::Typed(g)) => {
                let p = &g.pat;
                (no_lifetimes(&r.ty), no_lifetimes(&g.ty), quote!(#p))
            }
            _ => return None,
        };
        write.push(quote!(crate::r2r_bag::Yaz::yaz(&#outer, &mut o);));
        match pass(s, &rt, &gt)? {
            Pass::Plain(t, pre, post, changed) => {
                let (pre, post): (proc_macro2::TokenStream, proc_macro2::TokenStream) = (pre.parse().ok()?, post.parse().ok()?);
                let m = changed.then(|| quote!(mut));
                read.push(quote!(let #m #v: #t = crate::r2r_bag::Oku::oku(b, &mut i);));
                give.push(quote!(#pre #v #post));
                if changed {
                    back.push(quote!(crate::r2r_bag::Yaz::yaz(&#v, &mut o);));
                    after.push(quote!(*#outer = crate::r2r_bag::Oku::oku(&b, &mut i);));
                }
            }
            Pass::Command(t, changed) => {
                let m = changed.then(|| quote!(mut));
                read.push(quote!(let #m #v: #t = crate::r2r_bag::Oku::oku(b, &mut i);));
                give.push(quote!(&#m #v));
            }
            Pass::Opaque(t, by_ref) => {
                read.push(quote!(let #v: std::sync::Arc<#t> = crate::r2r_bag::bul(crate::r2r_bag::Oku::oku(b, &mut i));));
                give.push(if by_ref { quote!(&#v) } else { quote!((*#v).clone()) });
            }
        }
    }
    if let (syn::ReturnType::Type(_, r), syn::ReturnType::Type(_, g)) = (&real.output, &gate.output)
        && !returned(s, &no_lifetimes(r), &no_lifetimes(g), opaque)
    {
        return None;
    }
    let f = &real.ident;
    let call = match ty {
        Some(t) => quote!(<#t>::#f),
        None => quote!(#f),
    };
    let out = if after.is_empty() { quote!(return crate::r2r_bag::Oku::oku(&b, &mut i)) } else { quote!(let r = crate::r2r_bag::Oku::oku(&b, &mut i); #(#after)* return r) };
    let grows = (!write.is_empty()).then(|| quote!(mut));
    Some((
        quote! {
            let #grows o = Vec::new();
            #(#write)*
            if let Some(b) = crate::r2r_bag::iste(#key, &o) {
                let mut i = 0usize;
                #out;
            }
        },
        quote! {
            #key => {
                #(#read)*
                let r = #call(#(#give),*);
                crate::r2r_bag::Yaz::yaz(&r, &mut o);
                #(#back)*
            }
        },
    ))
}

/// Bağlanan bir crate.
struct Done {
    dir: PathBuf,
    name: String,
    /// `r2r_bag_<kimlik>` işlevleri.
    ids: Vec<String>,
    command: bool,
}

/// Bütün programların kapılarını bağlar. Döner: rapor satırları.
pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut out = vec![];
    let mut done: Vec<Done> = vec![];
    let mut saved: Vec<(PathBuf, Option<String>)> = vec![];
    for c in crates.iter().filter(|c| program::is_program(&c.dir) && !c.web && !c.dir.join("src/r2r_bag.rs").exists()) {
        if let Some(d) = one(c, &mut saved, &mut out) {
            done.push(d);
        }
    }
    if done.is_empty() {
        return out;
    }
    // Programın bağladığı kendi kütüphaneleri de onun üstünden bağlanır.
    let programs: Vec<&Crate> = crates.iter().filter(|c| program::runs_in_rattle(&c.dir)).collect();
    let mut used = vec![];
    for p in &programs {
        let below: Vec<&Done> = done.iter().filter(|d| d.dir != p.dir && dizi::path_deps(&p.dir).iter().any(|(_, x)| same(x, &d.dir))).collect();
        let own = done.iter().find(|d| d.dir == p.dir);
        if own.is_none() && below.is_empty() {
            continue;
        }
        finish(p, own, &below, &mut saved);
        used.push(*p);
    }
    for d in done.iter().filter(|d| !programs.iter().any(|p| p.dir == d.dir)) {
        if let Some(c) = crates.iter().find(|c| c.dir == d.dir) {
            finish(c, Some(d), &[], &mut saved);
        }
    }
    let ok = done
        .iter()
        .filter_map(|d| crates.iter().find(|c| c.dir == d.dir))
        .chain(used.iter().copied())
        .all(|c| port::cargo_ok(root, &c.pkg, &["--lib", "--features", FEATURE]) && port::cargo_ok(root, &c.pkg, &["--lib", "--features", "rattle"]));
    if !ok {
        for (f, t) in saved.iter().rev() {
            match t {
                Some(t) => drop(fs::write(f, t)),
                None => drop(fs::remove_file(f)),
            }
        }
        return vec!["kapılar bağlanamadı: bağlayan kod derlenmedi, geri alındı (kapılar eskisi gibi durur)".into()];
    }
    for p in used {
        out.push(format!("`{}`: Rust'ta kalan işler Rattle programına bağlandı (`{}_program`, özellik `{FEATURE}`)", p.name, p.name));
    }
    out
}

fn manifest_deps(dir: &Path) -> HashSet<String> {
    let doc: toml::Table = fs::read_to_string(dir.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    doc.get("dependencies").and_then(|d| d.as_table()).map(|d| d.keys().map(|k| k.replace('-', "_")).collect()).unwrap_or_default()
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn save(f: &Path, text: String, saved: &mut Vec<(PathBuf, Option<String>)>) {
    saved.push((f.to_path_buf(), fs::read_to_string(f).ok()));
    let _ = fs::write(f, text);
}

fn format_files(files: &[&Path]) {
    let _ = std::process::Command::new("rustfmt").args(["--edition", "2024", "--config", "skip_children=true"]).args(files).output();
}

fn one(c: &Crate, saved: &mut Vec<(PathBuf, Option<String>)>, out: &mut Vec<String>) -> Option<Done> {
    let src = c.dir.join("src");
    let mut files = Vec::new();
    rust_files_all(&src, &HashSet::new(), &mut files);
    files.sort();
    let gates: Vec<PathBuf> = files.iter().filter(|f| f.to_string_lossy().ends_with("_kapi.rs")).cloned().collect();
    let command = src.join("r2r_komut.rs");
    let deps = manifest_deps(&c.dir);
    let types = dizi::Types::with_enums(&c.dir);
    let (mut done, mut seen) = (HashSet::new(), HashSet::new());
    let mut ids = vec![];
    for g in &gates {
        let stem = g.file_stem()?.to_string_lossy().trim_end_matches("_kapi").to_string();
        let Some((links, shell)) = find_shell(&src.join("lib.rs"), g) else {
            out.push(format!("`{}`: {} bağlanmadı: kabuğu bulunamadı", c.name, g.display()));
            continue;
        };
        let (Ok(gt), Ok(st)) = (fs::read_to_string(g), fs::read_to_string(&shell)) else { continue };
        let parent_path = links.last()?.0.clone();
        let parent = syn::parse_file(&fs::read_to_string(&parent_path).ok()?).ok()?;
        let id = kopru::shell_id(&src, &src.join(g.strip_prefix(&src).ok()?.with_file_name(format!("{stem}_kabuk"))));
        let mut s = Scope {
            krate: &c.name,
            types: &types,
            json: deps.contains("serde_json"),
            anyhow: deps.contains("anyhow"),
            command: command.exists(),
            parent,
            parent_path,
            done: &mut done,
            impls: String::new(),
        };
        let Some(w) = pair(&mut s, &gt, &st, &id, &mut seen) else { continue };
        if !w.left.is_empty() {
            out.push(format!("`{}`: {stem}: bağlanmayan kapı: {}", c.name, w.left.join(", ")));
        }
        // Kaynağı başka crate'ten `#[path]` ile gelen kabuk iki kez açılmaz: ikinci crate aynı işlevi kullanır.
        if w.done.is_empty() || st.contains(&format!("fn r2r_bag_{id}(")) {
            continue;
        }
        save(g, w.gate, saved);
        save(&shell, w.shell, saved);
        format_files(&[g, &shell]);
        // Kabuğun işlevi köke kadar açılır.
        for (file, module) in links.iter().rev() {
            let t = fs::read_to_string(file).ok()?;
            let line = format!("#[cfg(feature = \"{FEATURE}\")]\n#[allow(unused_imports)]\npub(crate) use {module}::r2r_bag_{id};\n");
            if !t.contains(&line) {
                save(file, format!("{}\n\n{line}", t.trim_end()), saved);
            }
        }
        ids.push(id);
    }
    let has_command = command.exists();
    if has_command {
        let t = fs::read_to_string(&command).ok()?;
        let old = "            None => panic!(\"kapı bağlı değil: komut\"),";
        if t.contains(old) {
            let t = t.replace(old, COMMAND_ASK);
            let body = t.trim_end().strip_suffix('}').unwrap_or(&t).to_string();
            save(&command, body + COMMAND_MODEL.trim_start_matches('\n'), saved);
        }
    }
    if ids.is_empty() && !has_command {
        return None;
    }
    Some(Done { dir: c.dir.clone(), name: c.name.clone(), ids, command: has_command })
}

/// Kapıyı bildiren zincir ve aynı bildirimin Rust'taki kabuğu.
fn find_shell(lib: &Path, gate: &Path) -> Option<(Vec<(PathBuf, String)>, PathBuf)> {
    let gate = fs::canonicalize(gate).ok()?;
    let links = kopru::chain(lib, true, &gate, 0)?;
    let (file, name) = links.last()?.clone();
    let ast = syn::parse_file(&fs::read_to_string(&file).ok()?).ok()?;
    let shell = ast.items.iter().find_map(|i| match i {
        syn::Item::Mod(m) if m.ident == name.as_str() => m.attrs.iter().find_map(|a| {
            let t = a.to_token_stream().to_string().replace(' ', "");
            let p = t.strip_prefix("#[cfg_attr(not(feature=\"rattle\"),path=\"")?;
            Some(p[..p.find('"')?].to_string())
        }),
        _ => None,
    })?;
    let shell = fs::canonicalize(file.parent()?.join(shell)).ok()?;
    Some((links, shell))
}

/// `r2r_bag.rs`, `lib.rs`'teki bildirimi, Cargo özelliği; programsa `r2r_kopru.rt` ve `main`.
fn finish(c: &Crate, own: Option<&Done>, below: &[&Done], saved: &mut Vec<(PathBuf, Option<String>)>) {
    let src = c.dir.join("src");
    let manifest = c.dir.join("Cargo.toml");
    let m = fs::read_to_string(&manifest).unwrap_or_default();
    let doc: toml::Table = m.parse().unwrap_or_default();
    let deps = doc.get("dependencies").and_then(|d| d.as_table()).cloned().unwrap_or_default();
    let mut text = license_head(&fs::read_to_string(src.join("lib.rs")).unwrap_or_default()) + CODEC;
    if deps.contains_key("serde_json") {
        text += JSON;
    }
    if deps.contains_key("anyhow") {
        text += ANYHOW;
    }
    let mut calls = String::new();
    for id in own.map(|d| &d.ids[..]).unwrap_or_default() {
        calls += &format!("    if let Some(o) = crate::r2r_bag_{id}(ad, b) {{\n        return Some(o);\n    }}\n");
    }
    let mut links = String::new();
    for d in below {
        calls += &format!("    if let Some(o) = {}::r2r_bag::cagir(ad, b) {{\n        return Some(o);\n    }}\n", d.name);
        links += &format!("    {}::r2r_bag::bagla(f);\n", d.name);
    }
    if own.is_some_and(|d| d.command) {
        text += COMMAND;
        calls += "    if ad == \"komut\" {\n        return Some(komut(b));\n    }\n";
    }
    text += &format!(
        "\n/// Rattle programının isteği (Rust tarafı); `None`: böyle bir iş yok.\n#[cfg(all(feature = \"{FEATURE}\", not(feature = \"rattle\")))]\npub fn cagir(ad: &str, b: &[u8]) -> Option<Vec<u8>> {{\n    let _ = (ad, b);\n{calls}    None\n}}\n\
         \n/// Programın `main`'i dış kodu bağlar.\n#[cfg(feature = \"rattle\")]\npub fn bagla(f: fn(&str, &[u8]) -> Option<Vec<u8>>) {{\n    let _ = DIS.set(f);\n{links}}}\n"
    );
    save(&src.join("r2r_bag.rs"), text, saved);
    let lib = src.join("lib.rs");
    let t = fs::read_to_string(&lib).unwrap_or_default();
    if !t.contains("mod r2r_bag;") {
        save(&lib, format!("{}\n\n#[cfg(any(feature = \"rattle\", feature = \"{FEATURE}\"))]\n#[doc(hidden)]\npub mod r2r_bag;\n", t.trim_end()), saved);
    }
    let keys: Vec<String> = deps.iter().filter(|(k, _)| below.iter().any(|d| d.name == k.replace('-', "_"))).map(|(k, _)| format!("\"{k}/{FEATURE}\"")).collect();
    if doc.get("features").and_then(|f| f.as_table()).is_none_or(|f| !f.contains_key(FEATURE)) {
        let line = format!("{FEATURE} = [{}]\n", keys.join(", "));
        let new = match m.find("\n[features]\n") {
            Some(i) => format!("{}{line}{}", &m[..i + 12], &m[i + 12..]),
            None => format!("{}\n\n[features]\n{line}", m.trim_end()),
        };
        // `rattle` ile derlenen program, kütüphanesinin de Rattle hâlini görür (`r2r_bag::bagla` yalnız orada var).
        let new = if keys.is_empty() { new } else { new.replacen("\nrattle = []", &format!("\nrattle = [{}]", keys.join(", ").replace(FEATURE, "rattle")), 1) };
        save(&manifest, new, saved);
    }
    if !program::runs_in_rattle(&c.dir) {
        return;
    }
    save(&src.join("r2r_kopru.rt"), license_head(&t) + &RT.replace("KOK", &format!("{}_rust", c.name)), saved);
    let main = src.join("main.rs");
    let t = fs::read_to_string(&main).unwrap_or_default();
    if let Some(i) = t.rfind("#[cfg(feature = \"rattle\")]\nfn main()")
        && !t.contains("mod r2r_kopru;")
        && let Some(j) = t[i..].find("{\n")
    {
        let at = i + j + 2;
        let both = format!("#[cfg(all(feature = \"rattle\", feature = \"{FEATURE}\"))]\n");
        save(&main, format!("{}{both}mod r2r_kopru;\n\n{}    {both}    {}::r2r_bag::bagla(r2r_kopru::dis);\n{}", &t[..i], &t[i..at], c.name, &t[at..]), saved);
    }
}

/// Programın dış kodu var mı (BUILD.bazel için).
pub(crate) fn wired(dir: &Path) -> bool {
    dir.join("src/r2r_kopru.rt").exists()
}

const RT: &str = r#"//! Rust'ta kalan işlere açılan tek kapı (rust2rattle `bagla`): istek de cevap da bayt.

#[rust_path = "KOK::r2r_bag"]
extern "Rust" {
    type Yanit: Drop;
    fn disari(ad: &str, girdi: &[u8]) -> Yanit;
    fn var_mi(y: &Yanit) -> bool;
    fn baytlar(y: &Yanit) -> &[u8];
}

pub fn dis(ad: &str, girdi: &[u8]) -> Option<Vec<u8>> {
    // Rust tarafı da yazabilir: bizim bekleyen çıktımız önce gider.
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let y = disari(ad, girdi);
    if var_mi(&y) { Some(baytlar(&y).to_vec()) } else { None }
}
"#;

const COMMAND_ASK: &str = r#"            None => {
                use crate::r2r_bag::{Oku, Yaz};
                let mut o = Vec::new();
                c.yaz(&mut o);
                let (n, girdi): (u8, &[u8]) = match step {
                    Step::Output => (0, &[]),
                    Step::Status => (1, &[]),
                    Step::Spawn => (2, &[]),
                    Step::Wait(b) => (3, b),
                };
                girdi.yaz(&mut o);
                n.yaz(&mut o);
                let Some(b) = crate::r2r_bag::iste("komut", &o) else { panic!("kapı bağlı değil: komut") };
                let mut i = 0usize;
                let r: io::Result<(Option<i32>, Vec<u8>, Vec<u8>)> = Oku::oku(&b, &mut i);
                match r {
                    Ok((code, stdout, stderr)) => Ok(Output { status: ExitStatus { code }, stdout, stderr }),
                    Err(e) => Err(e),
                }
            }"#;

/// `model` modülünün sonuna: komutun bayt hâli (öteki tarafta `Oku for std::process::Command`).
const COMMAND_MODEL: &str = r#"
    impl crate::r2r_bag::Yaz for Command {
        fn yaz(&self, o: &mut Vec<u8>) {
            use crate::r2r_bag::Yaz;
            self.program.yaz(o);
            self.args.yaz(o);
            self.envs.yaz(o);
            self.env_cleared.yaz(o);
            self.dir.yaz(o);
            for s in [self.stdin, self.stdout, self.stderr] {
                let n: u8 = match s {
                    None => 0,
                    Some(Stdio::Inherit) => 1,
                    Some(Stdio::Null) => 2,
                    Some(Stdio::Piped) => 3,
                };
                n.yaz(o);
            }
        }
    }
}
"#;

const COMMAND: &str = r#"
#[cfg(all(feature = "r2r-bag", not(feature = "rattle")))]
impl Oku for std::process::Command {
    fn oku(b: &[u8], i: &mut usize) -> Self {
        use std::ffi::OsString;
        use std::process::{Command, Stdio};
        let mut c = Command::new(<OsString as Oku>::oku(b, i));
        c.args(<Vec<OsString> as Oku>::oku(b, i));
        let envs: Vec<(OsString, Option<OsString>)> = Oku::oku(b, i);
        if bool::oku(b, i) {
            c.env_clear();
        }
        for (k, v) in envs {
            match v {
                Some(v) => c.env(k, v),
                None => c.env_remove(k),
            };
        }
        if let Some(d) = <Option<std::path::PathBuf> as Oku>::oku(b, i) {
            c.current_dir(d);
        }
        let mut io = || match u8::oku(b, i) {
            1 => Some(Stdio::inherit()),
            2 => Some(Stdio::null()),
            3 => Some(Stdio::piped()),
            _ => None,
        };
        if let Some(s) = io() {
            c.stdin(s);
        }
        if let Some(s) = io() {
            c.stdout(s);
        }
        if let Some(s) = io() {
            c.stderr(s);
        }
        c
    }
}

/// Komutu gerçekten çalıştırır. `spawn` ile başlatılan, aynı isteğin beklemesine kadar burada durur.
#[cfg(all(feature = "r2r-bag", not(feature = "rattle")))]
fn komut(b: &[u8]) -> Vec<u8> {
    use std::process::{Child, Command, Output};
    static ACIK: std::sync::Mutex<Vec<(Vec<u8>, Child)>> = std::sync::Mutex::new(Vec::new());
    let mut i = 0usize;
    let mut c = <Command as Oku>::oku(b, &mut i);
    let kim = b[..i].to_vec();
    let girdi: Vec<u8> = Oku::oku(b, &mut i);
    let bos = |status| Output { status, stdout: vec![], stderr: vec![] };
    let r: std::io::Result<Option<Output>> = match u8::oku(b, &mut i) {
        0 => c.output().map(Some),
        1 => c.status().map(|s| Some(bos(s))),
        2 => c.spawn().map(|x| {
            ACIK.lock().unwrap().push((kim, x));
            None
        }),
        _ => {
            let eski = {
                let mut a = ACIK.lock().unwrap();
                a.iter().position(|(k, _)| *k == kim).map(|n| a.remove(n).1)
            };
            eski.map_or_else(|| c.spawn(), Ok).and_then(|mut x| {
                // Girdi ayrı kolda yazılır: çocuk hem okuyup hem yazıyorsa boru dolunca kilitlenmesin.
                let yazan = x.stdin.take().map(|mut s| {
                    std::thread::spawn(move || {
                        let _ = std::io::Write::write_all(&mut s, &girdi);
                    })
                });
                let r = x.wait_with_output().map(Some);
                if let Some(y) = yazan {
                    let _ = y.join();
                }
                r
            })
        }
    };
    let r = r.map(|o| o.map_or((None, vec![], vec![]), |o| (o.status.code(), o.stdout, o.stderr)));
    let mut o = Vec::new();
    r.yaz(&mut o);
    o
}
"#;

const JSON: &str = include_str!("bagla_json.txt");
const ANYHOW: &str = include_str!("bagla_anyhow.txt");
const CODEC: &str = include_str!("bagla_bayt.txt");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iki_taraf_yazilir() {
        let d = std::env::temp_dir().join("r2r-bagla");
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("src/yol.rs"), "pub enum Yol { Bos, Dolu(u8, String), Adli { x: f32 } } pub struct Tasiyan { pub y: Vec<Yol> }").unwrap();
        fs::write(d.join("src/lib.rs"), "pub mod yol;").unwrap();
        let types = dizi::Types::with_enums(&d);
        let parent = syn::parse_file("struct Tile { w: usize, v: Vec<f32> }\nstruct Kapali(Box<dyn Fn()>);").unwrap();
        let (mut done, mut seen) = (HashSet::new(), HashSet::new());
        let mut s = Scope { krate: "p", types: &types, json: true, anyhow: false, command: false, parent, parent_path: "x.rs".into(), done: &mut done, impls: String::new() };
        let slot = |n: &str| format!("{{ match KAPI_{n}.get() {{ Some(f) => f(), None => panic!(\"kapı bağlı değil\"), }} }}");
        let gate = format!(
            "//! Kapı.\nuse super::*;\nfn agent() -> crate::r2r_dis::UreqAgent {}\nfn get(a0: &crate::r2r_dis::UreqAgent, a1: &str, a2: Option<&Path>) -> Result<Option<Tile>, String> {}\nfn olmaz(a0: Kapali) {}\nfn degistir(a0: &mut Vec<u8>) -> Value {}\n",
            slot("A"),
            slot("G"),
            slot("O"),
            slot("D")
        );
        let shell = "fn agent() -> ureq::Agent { x() }\nfn get(a: &ureq::Agent, u: &str, p: Option<&Path>) -> Result<Option<Tile>, String> { x() }\nfn olmaz(k: Kapali) {}\nfn degistir(v: &mut Vec<u8>) -> Value { x() }\n";
        let w = pair(&mut s, &gate, shell, "ag_kabuk", &mut seen).unwrap();
        assert_eq!((w.done.len(), w.left), (3, vec!["olmaz".to_string()]));
        for t in [&w.gate, &w.shell] {
            assert!(syn::parse_file(t).is_ok(), "{t}");
            assert!(t.contains("impl crate::r2r_bag::Oku for Tile"), "{t}");
        }
        let flat = w.shell.replace(' ', "");
        assert!(flat.contains("get(&a0,&a1,a2.as_deref())"), "{flat}");
        assert!(flat.contains("degistir(&muta0)"), "{flat}");
        assert!(w.gate.contains("impl crate::r2r_bag::Oku for crate::r2r_dis::UreqAgent"));
        assert!(s.owned(&syn::parse_quote!(crate::yol::Tasiyan), 0));
        assert!(s.impls.contains("crate::yol::Yol::Adli { x: x0, }"), "{}", s.impls);
        assert!(dizi::Types::of(&d).full(&syn::parse_quote!(crate::yol::Tasiyan)).is_none());
        fs::remove_dir_all(d).ok();
    }
}

#[cfg(test)]
#[rustfmt::skip]
#[allow(dead_code, unused_imports, unexpected_cfgs, clippy::all)]
#[path = "bagla_bayt.txt"]
mod codec;

/// Baytlar tek kopyayla geçer; biçim öğe öğe yazılanla aynı kalmalı.
#[test]
fn dizi_bicimi() {
    use codec::{Oku, Yaz};
    let mut o = Vec::new();
    (vec![7u8, 0, 255], vec![1u16, 515], Vec::<u8>::new(), [9u8, 8]).yaz(&mut o);
    assert_eq!(o, [3, 0, 0, 0, 0, 0, 0, 0, 7, 0, 255, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 3, 2, 0, 0, 0, 0, 0, 0, 0, 0, 9, 8]);
    let mut i = 0;
    let g = <(Vec<u8>, Vec<u16>, Vec<u8>, [u8; 2]) as Oku>::oku(&o, &mut i);
    assert_eq!(g, (vec![7, 0, 255], vec![1, 515], vec![], [9, 8]));
    assert_eq!(i, o.len());
}
