//! `kopru`: bir kabuğun (`kabuk.rs`) arayüzünden Rattle köprüsünü üretir. Üç dosya çıkar:
//! - `<kabuk>_kopru.rs`: Rust tarafı, kabuğun `kopru` modülü (Rattle'ın çağırabildiği düz fonksiyonlar),
//! - `kopru.rt`: aynı fonksiyonların Rattle'daki `extern "Rust"` bildirimi,
//! - `rattle_<kabuk>.rs`: Rattle derlemesinde kabuğun yerine geçen, aynı arayüzü köprüden geçiren dosya.
//!
//! Tip kalıpları: dizi → dilim; dizi dilimi/vektörü → düz dilim; dizi ya da demet dönüşü → çıkış
//! dilimi; `Result<(), String>` → `Hata`; `Result<Tip, String>` → `<Tip>Sonuc`; `String` dönüşü →
//! `Metin`; `Copy` yapı → `u64` numara (Rust tarafında bir tabloda). Gerisi elle yazılacak diye
//! işaretlenir (`unimplemented!`), derleme yine geçer.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const SCALARS: &[&str] = &[
    "bool", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64",
];

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    Unit,
    Scalar(String),
    Arr(String, usize),
    Slice(String),
    Vec(String),
    /// `&[[T; N]]` (`owned` değilse) ya da `Vec<[T; N]>`.
    Arrs(String, usize, bool),
    Str,
    String,
    /// Opak yapı: değer olarak ya da referansla (`Some(mut)`).
    Opaque(String, Option<bool>),
    /// `Copy` yapı: `u64` numara.
    Handle(String),
    Tuple(Vec<Ty>),
    ResultUnit,
    ResultOpaque(String),
}

struct Shape {
    name: String,
    copy: bool,
    derives: Vec<String>,
    docs: Vec<String>,
    pub_fields: bool,
}

#[derive(Default)]
pub struct Out {
    rust: String,
    rt: String,
    wrap: String,
    pub hand: Vec<String>,
    pub bridged: usize,
    used: BTreeSet<&'static str>,
    sonuc: BTreeSet<String>,
}

fn scalar(t: &syn::Type) -> Option<String> {
    let syn::Type::Path(p) = t else { return None };
    let id = p.path.get_ident()?.to_string();
    SCALARS.contains(&id.as_str()).then_some(id)
}

fn arr(t: &syn::Type) -> Option<(String, usize)> {
    let syn::Type::Array(a) = t else { return None };
    let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Int(n),
        ..
    }) = &a.len
    else {
        return None;
    };
    Some((scalar(&a.elem)?, n.base10_parse().ok()?))
}

/// `Vec<X>`'in X'i.
fn vec_of(t: &syn::Type) -> Option<&syn::Type> {
    generic_of(t, "Vec").and_then(|v| v.first().copied())
}

fn generic_of<'a>(t: &'a syn::Type, name: &str) -> Option<Vec<&'a syn::Type>> {
    let syn::Type::Path(p) = t else { return None };
    let seg = p.path.segments.last()?;
    if seg.ident != name {
        return None;
    }
    let syn::PathArguments::AngleBracketed(a) = &seg.arguments else {
        return None;
    };
    Some(
        a.args
            .iter()
            .filter_map(|g| {
                if let syn::GenericArgument::Type(t) = g {
                    Some(t)
                } else {
                    None
                }
            })
            .collect(),
    )
}

fn ident_of(t: &syn::Type, this: &str) -> Option<String> {
    let syn::Type::Path(p) = t else { return None };
    let id = p.path.get_ident()?.to_string();
    Some(if id == "Self" { this.to_string() } else { id })
}

fn is_string(t: &syn::Type) -> bool {
    matches!(t, syn::Type::Path(p) if p.path.is_ident("String"))
}

impl Out {
    fn shape<'a>(shapes: &'a [Shape], name: &str) -> Option<&'a Shape> {
        shapes.iter().find(|s| s.name == name)
    }

    fn ty(&self, t: &syn::Type, this: &str, shapes: &[Shape]) -> Option<Ty> {
        if let syn::Type::Tuple(tt) = t {
            if tt.elems.is_empty() {
                return Some(Ty::Unit);
            }
            let parts: Option<Vec<Ty>> = tt
                .elems
                .iter()
                .map(|e| match self.ty(e, this, shapes)? {
                    x @ (Ty::Scalar(_) | Ty::Arr(..)) => Some(x),
                    _ => None,
                })
                .collect();
            return parts.map(Ty::Tuple);
        }
        if let Some(s) = scalar(t) {
            return Some(Ty::Scalar(s));
        }
        if let Some((s, n)) = arr(t) {
            return Some(Ty::Arr(s, n));
        }
        if is_string(t) {
            return Some(Ty::String);
        }
        if let Some(e) = vec_of(t) {
            return match (scalar(e), arr(e)) {
                (Some(s), _) => Some(Ty::Vec(s)),
                (_, Some((s, n))) => Some(Ty::Arrs(s, n, true)),
                _ => None,
            };
        }
        if let Some(args) = generic_of(t, "Result") {
            if args.len() != 2 || !is_string(args[1]) {
                return None;
            }
            return match self.ty(args[0], this, shapes)? {
                Ty::Unit => Some(Ty::ResultUnit),
                Ty::Opaque(n, None) => Some(Ty::ResultOpaque(n)),
                _ => None,
            };
        }
        if let syn::Type::Reference(r) = t {
            if r.lifetime.is_some() {
                return None;
            }
            let m = r.mutability.is_some();
            if let syn::Type::Slice(s) = &*r.elem {
                return match (scalar(&s.elem), arr(&s.elem), m) {
                    (Some(x), _, false) => Some(Ty::Slice(x)),
                    (_, Some((x, n)), false) => Some(Ty::Arrs(x, n, false)),
                    _ => None,
                };
            }
            if matches!(&*r.elem, syn::Type::Path(p) if p.path.is_ident("str")) && !m {
                return Some(Ty::Str);
            }
            return match self.ty(&r.elem, this, shapes)? {
                Ty::Opaque(n, None) => Some(Ty::Opaque(n, Some(m))),
                Ty::Handle(n) if !m => Some(Ty::Handle(n)),
                _ => None,
            };
        }
        let id = ident_of(t, this)?;
        let s = Self::shape(shapes, &id)?;
        Some(if s.copy {
            Ty::Handle(id)
        } else {
            Ty::Opaque(id, None)
        })
    }
}

fn snake(name: &str) -> String {
    let mut s = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            s.push('_');
        }
        s.extend(c.to_lowercase());
    }
    s
}

fn zero(s: &str) -> &'static str {
    match s {
        "f32" | "f64" => "0.0",
        "bool" => "false",
        _ => "0",
    }
}

/// Bir yöntem ya da serbest fonksiyon. `this`: yapının adı (yöntemse).
struct Item<'a> {
    this: Option<&'a str>,
    sig: &'a syn::Signature,
    docs: Vec<String>,
}

fn docs(attrs: &[syn::Attribute]) -> Vec<String> {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(syn::MetaNameValue {
                value:
                    syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(s),
                        ..
                    }),
                ..
            }) => Some(format!("///{}", s.value())),
            _ => None,
        })
        .collect()
}

/// Kaynaktaki hâliyle (rustfmt sonra düzeltir).
fn src(t: impl quote::ToTokens) -> String {
    t.to_token_stream().to_string()
}

impl Out {
    /// Tek bir fonksiyonun üç tarafı; desteklenmeyen bir tipte `Err(sebep)`.
    fn item(&mut self, it: &Item, shapes: &[Shape]) -> Result<(), String> {
        let sig = it.sig;
        if !sig.generics.params.is_empty()
            || sig.asyncness.is_some()
            || sig.unsafety.is_some()
            || sig.variadic.is_some()
        {
            return Err("genel (generic), async ya da unsafe".into());
        }
        let this = it.this.unwrap_or("");
        let bridge = match it.this {
            Some(t) => format!("{}_{}", snake(t), sig.ident),
            None => sig.ident.to_string(),
        };
        // (köprü parametresi adı, tipi), gerçek çağrıya argüman, Rattle tarafında argüman
        let mut params: Vec<(String, String)> = vec![];
        let mut real_args: Vec<String> = vec![];
        let mut wrap_args: Vec<String> = vec![];
        let mut recv: Option<String> = None;
        for input in &sig.inputs {
            match input {
                syn::FnArg::Receiver(r) => {
                    let ty = if r.reference.is_none() {
                        Ty::Opaque(this.into(), None)
                    } else {
                        Ty::Opaque(this.into(), Some(r.mutability.is_some()))
                    };
                    let ty = match Self::shape(shapes, this) {
                        Some(s) if s.copy => Ty::Handle(this.into()),
                        _ => ty,
                    };
                    self.param(
                        "self",
                        "s",
                        &ty,
                        &mut params,
                        &mut real_args,
                        &mut wrap_args,
                    )?;
                    recv = real_args.pop();
                }
                syn::FnArg::Typed(p) => {
                    let syn::Pat::Ident(name) = &*p.pat else {
                        return Err("desen parametresi".into());
                    };
                    let n = name.ident.to_string();
                    let ty = self
                        .ty(&p.ty, this, shapes)
                        .ok_or_else(|| format!("`{n}` parametresinin tipi"))?;
                    self.param(&n, &n, &ty, &mut params, &mut real_args, &mut wrap_args)?;
                }
            }
        }
        let ret = match &sig.output {
            syn::ReturnType::Default => Ty::Unit,
            syn::ReturnType::Type(_, t) => self.ty(t, this, shapes).ok_or("dönüş tipi")?,
        };
        if ret == Ty::Str && !params.iter().any(|(_, t)| t.starts_with('&')) {
            return Err("referans parametresiz `&str` dönüşü".into());
        }
        let call = match (&recv, it.this) {
            (Some(r), _) => format!("{r}.{}({})", sig.ident, real_args.join(", ")),
            (None, Some(t)) => format!("{t}::{}({})", sig.ident, real_args.join(", ")),
            (None, None) => format!("super::{}({})", sig.ident, real_args.join(", ")),
        };
        let kcall = |extra: &str| {
            let mut a = wrap_args.clone();
            if !extra.is_empty() {
                a.push(extra.into());
            }
            format!("kopru::{bridge}({})", a.join(", "))
        };
        // dönüşe göre: köprünün dönüş tipi, Rust gövdesi, Rattle gövdesi
        let (bret, body, wbody) = match &ret {
            Ty::Unit => (String::new(), call, kcall("")),
            Ty::Scalar(s) => (s.clone(), call, kcall("")),
            Ty::Str => ("&str".into(), call, kcall("")),
            Ty::Opaque(n, None) => (n.clone(), call, format!("{n}({})", kcall(""))),
            Ty::Handle(n) => {
                self.used.insert("tablo");
                (
                    String::from("u64"),
                    format!("{}_no({call})", snake(n)),
                    format!("{n}({})", kcall("")),
                )
            }
            Ty::Arr(s, n) => {
                params.push(("out".into(), format!("&mut [{s}]")));
                (
                    String::new(),
                    format!("out.copy_from_slice(&{call})"),
                    format!("let mut o = [{}; {n}];\n{};\no", zero(s), kcall("&mut o")),
                )
            }
            Ty::Tuple(parts) => {
                let mut body = format!(
                    "let ({}) = {call};",
                    (0..parts.len())
                        .map(|i| format!("v{i}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                let mut wbody = String::new();
                let mut outs = vec![];
                let mut back = vec![];
                for (i, p) in parts.iter().enumerate() {
                    let (s, n, one) = match p {
                        Ty::Arr(s, n) => (s, *n, false),
                        Ty::Scalar(s) => (s, 1, true),
                        _ => unreachable!(),
                    };
                    params.push((format!("out{i}"), format!("&mut [{s}]")));
                    body += &if one {
                        format!("\nout{i}[0] = v{i};")
                    } else {
                        format!("\nout{i}.copy_from_slice(&v{i});")
                    };
                    let _ = writeln!(wbody, "let mut o{i} = [{}; {n}];", zero(s));
                    outs.push(format!("&mut o{i}"));
                    back.push(if one {
                        format!("o{i}[0]")
                    } else {
                        format!("o{i}")
                    });
                }
                let mut a = wrap_args.clone();
                a.extend(outs);
                let _ = write!(
                    wbody,
                    "kopru::{bridge}({});\n({})",
                    a.join(", "),
                    back.join(", ")
                );
                (String::new(), body, wbody)
            }
            Ty::ResultUnit => {
                self.used.insert("hata");
                let k = kcall("");
                (
                    "Hata".into(),
                    format!("Hata({call}.err())"),
                    format!(
                        "let h = {k};\nif kopru::hata_var(&h) {{ Err(kopru::hata_metni(&h).to_string()) }} else {{ Ok(()) }}"
                    ),
                )
            }
            Ty::ResultOpaque(n) => {
                self.sonuc.insert(n.clone());
                let s = snake(n);
                let k = kcall("");
                (
                    format!("{n}Sonuc"),
                    format!("{n}Sonuc({call})"),
                    format!(
                        "let r = {k};\nif kopru::{s}_sonuc_tamam(&r) {{ Ok({n}(kopru::{s}_sonuc_al(r))) }} else {{ Err(kopru::{s}_sonuc_hata(&r).to_string()) }}"
                    ),
                )
            }
            Ty::String => {
                self.used.insert("metin");
                (
                    String::from("Metin"),
                    format!("Metin({call})"),
                    format!("kopru::metin_al(&{}).to_string()", kcall("")),
                )
            }
            _ => return Err("dönüş tipi".into()),
        };
        let ps = params
            .iter()
            .map(|(n, t)| format!("{n}: {t}"))
            .collect::<Vec<_>>()
            .join(", ");
        let arrow = if bret.is_empty() {
            String::new()
        } else {
            format!(" -> {bret}")
        };
        let _ = writeln!(
            self.rust,
            "{}\npub fn {bridge}({ps}){arrow} {{\n{body}\n}}",
            it.docs.join("\n")
        );
        let _ = writeln!(self.rt, "    fn {bridge}({ps}){arrow};");
        // Rattle tarafı: kabuktaki imzanın aynısı
        let _ = writeln!(
            self.wrap,
            "{}\npub {} {{\n{wbody}\n}}",
            it.docs.join("\n"),
            src(sig)
        );
        self.bridged += 1;
        Ok(())
    }

    fn param(
        &mut self,
        name: &str,
        bname: &str,
        ty: &Ty,
        params: &mut Vec<(String, String)>,
        real: &mut Vec<String>,
        wrap: &mut Vec<String>,
    ) -> Result<(), String> {
        let n = bname;
        let (bt, r, w) = match ty {
            Ty::Scalar(s) => (s.clone(), n.to_string(), name.to_string()),
            Ty::Arr(s, k) => (
                format!("&[{s}]"),
                format!("{n}.try_into().expect(\"{n}: {k} sayı\")"),
                format!("&{name}"),
            ),
            Ty::Slice(s) => (format!("&[{s}]"), n.to_string(), name.to_string()),
            Ty::Vec(s) => (
                format!("&[{s}]"),
                format!("{n}.to_vec()"),
                format!("&{name}"),
            ),
            Ty::Arrs(s, k, owned) => {
                self.used.insert("duz");
                let r = format!("parca::<{s}, {k}>({n})");
                if *owned {
                    (format!("&[{s}]"), r, format!("&duz(&{name})"))
                } else {
                    (format!("&[{s}]"), format!("&{r}"), format!("&duz({name})"))
                }
            }
            Ty::Str => ("&str".into(), n.to_string(), name.to_string()),
            Ty::String => (
                "&str".into(),
                format!("{n}.to_string()"),
                format!("&{name}"),
            ),
            Ty::Opaque(t, None) => (t.clone(), n.to_string(), format!("{name}.0")),
            Ty::Opaque(t, Some(false)) => (format!("&{t}"), n.to_string(), format!("&{name}.0")),
            Ty::Opaque(t, Some(true)) => {
                (format!("&mut {t}"), n.to_string(), format!("&mut {name}.0"))
            }
            Ty::Handle(t) => {
                self.used.insert("tablo");
                (
                    "u64".into(),
                    format!("{}({n})", snake(t)),
                    format!("{name}.0"),
                )
            }
            _ => return Err(format!("`{name}` parametresinin tipi")),
        };
        params.push((n.to_string(), bt));
        real.push(r);
        wrap.push(w);
        Ok(())
    }
}

/// Kabuk dosyasının yanındaki üç dosyanın yolu: Rust tarafı, `.rt`, Rattle tarafı.
pub fn paths(shell: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let dir = shell.parent().unwrap_or(Path::new("."));
    let stem = shell
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("kabuk");
    (
        dir.join(format!("{stem}_kopru.rs")),
        dir.join("kopru.rt"),
        dir.join(format!("rattle_{stem}.rs")),
    )
}

/// `rust_path`: Rust tarafı crate'inin adı (Bazel'de `<paket>_rust`).
pub fn generate(text: &str, rust_crate: &str, stem: &str) -> Result<Out, String> {
    let file = syn::parse_file(text).map_err(|e| format!("kabuk okunamadı: {e}"))?;
    let mut shapes = vec![];
    for item in &file.items {
        let syn::Item::Struct(s) = item else { continue };
        if !matches!(s.vis, syn::Visibility::Public(_)) {
            continue;
        }
        let mut derives = vec![];
        for a in s.attrs.iter().filter(|a| a.path().is_ident("derive")) {
            let _ = a.parse_nested_meta(|m| {
                if let Some(id) = m.path.get_ident() {
                    derives.push(id.to_string());
                }
                Ok(())
            });
        }
        shapes.push(Shape {
            name: s.ident.to_string(),
            copy: derives.iter().any(|d| d == "Copy"),
            derives,
            docs: docs(&s.attrs),
            pub_fields: s
                .fields
                .iter()
                .any(|f| matches!(f.vis, syn::Visibility::Public(_))),
        });
    }
    let mut out = Out::default();
    let mut items_wrap: Vec<(Option<String>, String)> = vec![];
    for item in &file.items {
        match item {
            syn::Item::Impl(im) if im.trait_.is_none() => {
                let Some(this) = ident_of(&im.self_ty, "") else {
                    continue;
                };
                if Out::shape(&shapes, &this).is_none() {
                    continue;
                }
                for ii in &im.items {
                    let syn::ImplItem::Fn(f) = ii else { continue };
                    if !matches!(f.vis, syn::Visibility::Public(_)) {
                        continue;
                    }
                    let it = Item {
                        this: Some(&this),
                        sig: &f.sig,
                        docs: docs(&f.attrs),
                    };
                    let before = out.wrap.len();
                    if let Err(why) = out.item(&it, &shapes) {
                        out.hand.push(format!("{this}::{}: {why}", f.sig.ident));
                        let _ = writeln!(
                            out.wrap,
                            "pub {} {{\nunimplemented!(\"rust2rattle kopru: elle yazılacak ({why})\")\n}}",
                            src(&f.sig)
                        );
                    }
                    let w = out.wrap.split_off(before);
                    items_wrap.push((Some(this.clone()), w));
                }
            }
            syn::Item::Impl(im) => {
                if let Some(this) = ident_of(&im.self_ty, "")
                    && Out::shape(&shapes, &this).is_some()
                {
                    out.hand.push(format!(
                        "{this}: `{}` uygulaması",
                        src(&im.trait_.as_ref().unwrap().1)
                    ));
                }
            }
            syn::Item::Fn(f) if matches!(f.vis, syn::Visibility::Public(_)) => {
                let it = Item {
                    this: None,
                    sig: &f.sig,
                    docs: docs(&f.attrs),
                };
                let before = out.wrap.len();
                if let Err(why) = out.item(&it, &shapes) {
                    out.hand.push(format!("{}: {why}", f.sig.ident));
                    let _ = writeln!(
                        out.wrap,
                        "pub {} {{\nunimplemented!(\"rust2rattle kopru: elle yazılacak ({why})\")\n}}",
                        src(&f.sig)
                    );
                }
                let w = out.wrap.split_off(before);
                items_wrap.push((None, w));
            }
            syn::Item::Const(c) if matches!(c.vis, syn::Visibility::Public(_)) => {
                out.hand.push(format!("{}: sabit", c.ident));
            }
            syn::Item::Mod(m) if m.ident == "kopru" => {}
            _ => {}
        }
    }
    for s in &shapes {
        if s.pub_fields {
            out.hand.push(format!(
                "{}: açık alanları var, Rattle tarafında opak olur",
                s.name
            ));
        }
        let dropped: Vec<_> = s
            .derives
            .iter()
            .filter(|d| {
                !matches!(d.as_str(), "Clone" | "Copy")
                    && !(s.copy && matches!(d.as_str(), "Debug" | "PartialEq" | "Eq" | "Hash"))
            })
            .collect();
        if !dropped.is_empty() {
            out.hand.push(format!(
                "{}: türetmeler köprüde yok: {}",
                s.name,
                dropped
                    .iter()
                    .map(|d| d.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !s.copy && s.derives.iter().any(|d| d == "Clone") {
            out.hand.push(format!("{}: Clone köprüde yok", s.name));
        }
    }
    let opaque: Vec<&str> = shapes
        .iter()
        .filter(|s| !s.copy)
        .map(|s| s.name.as_str())
        .collect();

    // Rust tarafı
    let mut rust = format!(
        "//! `{stem}.rs`'in Rattle'a dönük yüzü: Rattle'ın `kopru.rt`'den çağırdığı düz fonksiyonlar.\n\
         //! rust2rattle kopru üretti; elle değiştirmeyin, kabuk değişince yeniden üretin.\n\n\
         #![allow(dead_code, unused_imports)]\n\nuse super::*;\n"
    );
    if !opaque.is_empty() {
        let _ = writeln!(rust, "pub use super::{{{}}};", opaque.join(", "));
    }
    if out.used.contains("hata") {
        rust += "\n/// Bir işin hatası (yoksa yok).\npub struct Hata(Option<String>);\npub fn hata_var(h: &Hata) -> bool {\nh.0.is_some()\n}\npub fn hata_metni(h: &Hata) -> &str {\nh.0.as_deref().unwrap_or(\"\")\n}\n";
    }
    if out.used.contains("metin") {
        rust += "\n/// Dönen bir metin; Rattle tarafı okuyup kopyalar.\npub struct Metin(String);\npub fn metin_al(m: &Metin) -> &str {\n&m.0\n}\n";
    }
    for n in &out.sonuc {
        let s = snake(n);
        let _ = write!(
            rust,
            "\n/// `{n}` ya da hata.\npub struct {n}Sonuc(Result<{n}, String>);\npub fn {s}_sonuc_tamam(r: &{n}Sonuc) -> bool {{\nr.0.is_ok()\n}}\n\
             pub fn {s}_sonuc_hata(r: &{n}Sonuc) -> &str {{\nr.0.as_ref().err().map_or(\"\", |e| e.as_str())\n}}\n\
             /// Önce `{s}_sonuc_tamam` sorulur; hatalı sonuçta durur.\npub fn {s}_sonuc_al(r: {n}Sonuc) -> {n} {{\nr.0.expect(\"{s}_sonuc_al: hatalı sonuç\")\n}}\n"
        );
    }
    if out.used.contains("duz") {
        rust += "\nfn parca<T: Copy, const N: usize>(v: &[T]) -> Vec<[T; N]> {\nv.chunks_exact(N).map(|c| c.try_into().expect(\"tam bölünür\")).collect()\n}\n";
    }
    for s in shapes.iter().filter(|s| s.copy) {
        let (n, l) = (&s.name, snake(&s.name));
        let up = l.to_uppercase();
        let find = if s.derives.iter().any(|d| d == "PartialEq") {
            "if let Some(i) = t.iter().position(|x| *x == v) {\nreturn i as u64;\n}\n"
        } else {
            ""
        };
        let _ = write!(
            rust,
            "\n// shortcut: `{n}` değerleri bir tabloda tutulur, numarası köprüden geçer; tablo hiç küçülmez,\n\
             // çok sayıda `{n}` dönen sıcak döngülerde kalıcı bir numaralandırmaya geçilmeli.\n\
             static {up}: std::sync::Mutex<Vec<{n}>> = std::sync::Mutex::new(Vec::new());\n\
             fn {l}_no(v: {n}) -> u64 {{\nlet mut t = {up}.lock().expect(\"tablo\");\n{find}t.push(v);\n(t.len() - 1) as u64\n}}\n\
             fn {l}(n: u64) -> {n} {{\n{up}.lock().expect(\"tablo\")[n as usize]\n}}\n"
        );
    }
    rust += "\n";
    rust += &out.rust;

    // Rattle bildirimi
    let mut types: Vec<String> = opaque.iter().map(|s| s.to_string()).collect();
    if out.used.contains("hata") {
        types.push("Hata".into());
    }
    if out.used.contains("metin") {
        types.push("Metin".into());
    }
    types.extend(out.sonuc.iter().map(|n| format!("{n}Sonuc")));
    let mut rt = format!(
        "// `{stem}.rs`'in Rattle'dan görüldüğü hâli; Rust tarafı `{stem}_kopru.rs`. rust2rattle kopru üretti.\n\
         // Sözleşmeleri kanıtsız kabul edilir (Rattle'da dış kod).\n\n#[rust_path = \"{rust_crate}::kopru\"]\nextern \"Rust\" {{\n"
    );
    for t in &types {
        let _ = writeln!(rt, "    type {t}: Drop;");
    }
    if out.used.contains("hata") {
        rt += "    fn hata_var(h: &Hata) -> bool;\n    fn hata_metni(h: &Hata) -> &str;\n";
    }
    if out.used.contains("metin") {
        rt += "    fn metin_al(m: &Metin) -> &str;\n";
    }
    for n in &out.sonuc {
        let s = snake(n);
        let _ = write!(
            rt,
            "    fn {s}_sonuc_tamam(r: &{n}Sonuc) -> bool;\n    fn {s}_sonuc_hata(r: &{n}Sonuc) -> &str;\n    fn {s}_sonuc_al(r: {n}Sonuc) -> {n};\n"
        );
    }
    rt += &out.rt;
    rt += "}\n";

    // Rattle tarafı
    let mut wrap = format!(
        "//! Rattle derlemesinde `{stem}.rs`'in yerine geçer: arayüz aynı, içi `kopru.rt` üzerinden Rust\n\
         //! tarafına (`{stem}_kopru.rs`) gider. rust2rattle kopru üretti.\n\nuse crate::kopru;\n"
    );
    if out.used.contains("duz") {
        wrap += "\nfn duz<T: Copy, const N: usize>(v: &[[T; N]]) -> Vec<T> {\nv.iter().flatten().copied().collect()\n}\n";
    }
    for s in &shapes {
        let _ = write!(
            wrap,
            "\n{}",
            s.docs.iter().map(|d| format!("{d}\n")).collect::<String>()
        );
        if s.copy {
            let keep: Vec<&str> = s
                .derives
                .iter()
                .map(String::as_str)
                .filter(|d| matches!(*d, "Clone" | "Copy" | "Debug" | "PartialEq" | "Eq" | "Hash"))
                .collect();
            let _ = writeln!(
                wrap,
                "#[derive({})]\npub struct {}(u64);",
                keep.join(", "),
                s.name
            );
        } else {
            let _ = writeln!(wrap, "pub struct {0}(kopru::{0});", s.name);
        }
        let methods: String = items_wrap
            .iter()
            .filter(|(t, _)| t.as_deref() == Some(&s.name))
            .map(|(_, w)| w.as_str())
            .collect();
        if !methods.is_empty() {
            let _ = write!(wrap, "\nimpl {} {{\n{methods}}}\n", s.name);
        }
    }
    for (_, w) in items_wrap.iter().filter(|(t, _)| t.is_none()) {
        let _ = write!(wrap, "\n{w}");
    }
    out.rust = rust;
    out.rt = rt;
    out.wrap = wrap;
    Ok(out)
}

/// Komut: üç dosyayı yazar, kabuğa `mod kopru` satırını ekler, crate kökü için gereken satırları yazdırır.
pub fn run(shell: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(shell).map_err(|e| format!("{}: {e}", shell.display()))?;
    let stem = shell
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("kabuk")
        .to_string();
    let pkg = crate_name(shell).ok_or("Cargo.toml bulunamadı")?;
    let out = generate(&text, &format!("{pkg}_rust"), &stem)?;
    let (rust, rt, wrap) = paths(shell);
    for (p, t) in [(&rust, &out.rust), (&rt, &out.rt), (&wrap, &out.wrap)] {
        std::fs::write(p, t).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let _ = std::process::Command::new("rustfmt")
        .args(["--edition", "2024"])
        .arg(&rust)
        .arg(&wrap)
        .status();
    let rust_name = rust.file_name().unwrap().to_string_lossy();
    if !text.contains("mod kopru") {
        let line = format!(
            "\n// Rattle'ın çağırdığı Rust tarafı (rust2rattle kopru).\n#[cfg(feature = \"kopru\")]\n#[path = \"{rust_name}\"]\npub mod kopru;\n"
        );
        std::fs::write(shell, text.clone() + &line).map_err(|e| e.to_string())?;
    }
    println!(
        "köprü: {} fonksiyon, elle yazılacak: {}",
        out.bridged,
        out.hand.len()
    );
    for h in &out.hand {
        println!("  elle: {h}");
    }
    println!(
        "\nyazıldı: {}, {}, {}\n\ncrate köküne (lib.rs) `mod {stem};` yerine:\n\
         #[cfg_attr(any(feature = \"rattle\", feature = \"kopru-dene\"), path = \"rattle_{stem}.rs\")]\n\
         mod {stem};\n#[cfg(feature = \"rattle\")]\nmod kopru;\n\
         #[cfg(feature = \"kopru-dene\")]\n#[path = \"{stem}.rs\"]\nmod gercek_{stem};\n\
         #[cfg(feature = \"kopru-dene\")]\nuse gercek_{stem}::kopru;\n\
         #[cfg(all(feature = \"kopru\", not(feature = \"kopru-dene\")))]\npub use {stem}::kopru;\n\n\
         Cargo.toml [features]: kopru = [], kopru-dene = [\"kopru\"], rattle = []\n\
         Dene: cargo test --features kopru-dene (testler köprüden geçer)",
        rust.display(),
        rt.display(),
        wrap.display()
    );
    Ok(())
}

/// Kabuğun crate'inin adı, `-` yerine `_`.
fn crate_name(shell: &Path) -> Option<String> {
    let dir = std::fs::canonicalize(shell).ok()?;
    for d in dir.ancestors().skip(1) {
        let Ok(t) = std::fs::read_to_string(d.join("Cargo.toml")) else {
            continue;
        };
        let v: toml::Value = t.parse().ok()?;
        return Some(v.get("package")?.get("name")?.as_str()?.replace('-', "_"));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kaliplar() {
        let src = r#"
            pub struct Sim(u8);
            #[derive(Clone, Copy, PartialEq)]
            pub struct Body(u32);
            impl Sim {
                pub fn new(g: [f32; 3]) -> Sim { todo!() }
                pub fn add(&mut self, p: &[[f32; 3]], t: Vec<[u32; 3]>) -> Result<(), String> { todo!() }
                pub fn pose(&self, b: Body) -> ([f32; 3], f32) { todo!() }
                pub fn name(&self) -> String { todo!() }
                pub fn odd(&self, x: Option<u8>) {}
            }
            pub fn make(s: &str) -> Result<Sim, String> { todo!() }
        "#;
        let o = generate(src, "x_rust", "kabuk").unwrap();
        assert_eq!(o.bridged, 5);
        assert_eq!(o.hand, ["Sim::odd: `x` parametresinin tipi"]);
        assert!(o.rt.contains("fn sim_add(s: &mut Sim, p: &[f32], t: &[u32]) -> Hata;"));
        assert!(o.rt.contains("fn sim_pose(s: &Sim, b: u64, out0: &mut [f32], out1: &mut [f32]);"));
        assert!(o.rt.contains("fn make(s: &str) -> SimSonuc;"));
        assert!(o.rt.contains("type Metin: Drop;"));
        assert!(o.wrap.contains("pub struct Body(u64);"));
        assert!(o.rust.contains("position(|x| *x == v)"));
    }
}
