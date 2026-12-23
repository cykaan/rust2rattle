//! `kopru`: bir kabuğun (`kabuk.rs`) arayüzünden Rattle köprüsünü üretir. Üç dosya çıkar:
//! - `<kabuk>_kopru.rs`: Rust tarafı, kabuğun `kopru` modülü (Rattle'ın çağırabildiği düz fonksiyonlar),
//! - `kopru.rt`: aynı fonksiyonların Rattle'daki `extern "Rust"` bildirimi,
//! - `rattle_<kabuk>.rs`: Rattle derlemesinde kabuğun yerine geçen, aynı arayüzü köprüden geçiren dosya.
//!
//! Tip kalıpları: dizi → dilim; dizi dilimi/vektörü → düz dilim; dizi ya da demet dönüşü → çıkış
//! dilimi; `Result<(), String>` → `Hata`; `Result<sayı, String>` → `Hata` ve bir sayılık çıkış dilimi; `Result<Tip, String>` → `<Tip>Sonuc`; `String` dönüşü →
//! `Metin`; `Copy` yapı → `u64` numara (Rust tarafında bir tabloda). Gerisi elle yazılacak diye
//! işaretlenir (`unimplemented!`), derleme yine geçer.

use quote::ToTokens;
use std::collections::{BTreeSet, HashSet};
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
    /// `&mut [T]`: Rust tarafı yerinde yazar (miniz_oxide'nin `apply_match`'i).
    SliceMut(String),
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
    /// `Option<sayı>` dönüşü: köprüde `bool` + tek elemanlı çıkış dilimi (fastrand'ın `random_seed`'i).
    OptScalar(String),
    /// `Result<sayı, String>`: sayı bir çıkış diliminden döner.
    ResultScalar(String),
    /// Bayta çevrilip dönen değer (`dizi`), tam yazımıyla.
    Packed(String),
}

struct Shape {
    name: String,
    copy: bool,
    derives: Vec<String>,
    docs: Vec<String>,
    pub_fields: bool,
    vis: String,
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
    /// Yapıları bayta çevirip geçirme (`dizi`); yalnız programların kütüphanelerinde.
    data: Option<crate::dizi::Types>,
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
        if let Some(args) = generic_of(t, "Option") {
            return match args.as_slice() {
                [a] => scalar(a).map(Ty::OptScalar),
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
                Ty::Scalar(n) => Some(Ty::ResultScalar(n)),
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
                    (Some(x), _, true) => Some(Ty::SliceMut(x)),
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
    vis: String,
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

fn shown(v: &syn::Visibility) -> bool {
    !matches!(v, syn::Visibility::Inherited)
}

/// `pub `, `pub(crate) ` ya da boş.
fn vis_src(v: &syn::Visibility) -> String {
    if shown(v) {
        format!("{} ", src(v))
    } else {
        String::new()
    }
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
        // Bayta çevrilip dönen `&mut` parametreler: (ad, tip).
        let mut muts: Vec<(String, String)> = vec![];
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
                    // Opak tip köprüde kendi kutusunda: gerçek değer `.0`; yöntem çağrısı referansı kendi alır.
                    if matches!(ty, Ty::Opaque(..)) {
                        recv = Some("s.0".into());
                    }
                }
                syn::FnArg::Typed(p) => {
                    let syn::Pat::Ident(name) = &*p.pat else {
                        return Err("desen parametresi".into());
                    };
                    let n = name.ident.to_string();
                    let Some(ty) = self.ty(&p.ty, this, shapes) else {
                        let (full, real, wrap, back) =
                            self.packed(&n, &p.ty).ok_or_else(|| format!("`{n}` parametresinin tipi"))?;
                        params.push((n.clone(), "&[u8]".into()));
                        real_args.push(real);
                        wrap_args.push(wrap);
                        if back {
                            muts.push((n, full));
                        }
                        continue;
                    };
                    self.param(&n, &n, &ty, &mut params, &mut real_args, &mut wrap_args)?;
                }
            }
        }
        let ret = match &sig.output {
            syn::ReturnType::Default => Ty::Unit,
            syn::ReturnType::Type(_, t) => match self.ty(t, this, shapes) {
                Some(t) if muts.is_empty() => t,
                _ => {
                    let full = self.data.as_ref().and_then(|d| d.full(t)).ok_or("dönüş tipi")?;
                    Ty::Packed(full)
                }
            },
        };
        let ret = if ret == Ty::Unit && !muts.is_empty() { Ty::Packed("()".into()) } else { ret };
        if ret == Ty::Str && !params.iter().any(|(_, t)| t.starts_with('&')) {
            return Err("referans parametresiz `&str` dönüşü".into());
        }
        let call = match (&recv, it.this) {
            (Some(r), _) => format!("{r}.{}({})", sig.ident, real_args.join(", ")),
            (None, Some(t)) => format!("super::{t}::{}({})", sig.ident, real_args.join(", ")),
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
            Ty::Packed(full) => {
                self.used.insert("bayt");
                let before: String = muts.iter().map(|(n, t)| format!("let mut {n}_ic: {t} = ac({n});\n")).collect();
                let write: String = muts.iter().map(|(n, _)| format!("{n}_ic.yaz(&mut r2r_o);\n")).collect();
                let read: String = muts.iter().map(|(n, t)| format!("*{n} = <{t} as Dizi>::oku(r2r_b, &mut r2r_i);\n")).collect();
                (
                    "Baytlar".into(),
                    format!("{before}let r2r_d: {full} = {call};\nlet mut r2r_o = Vec::new();\nr2r_d.yaz(&mut r2r_o);\n{write}Baytlar(r2r_o)"),
                    format!(
                        "let r2r_k = {};\nlet r2r_b = kopru::baytlar(&r2r_k);\nlet mut r2r_i = 0;\nlet r2r_d = <{full} as Dizi>::oku(r2r_b, &mut r2r_i);\n{read}r2r_d",
                        kcall("")
                    ),
                )
            }
            Ty::Unit => (String::new(), call, kcall("")),
            Ty::Scalar(s) => (s.clone(), call, kcall("")),
            Ty::Str => ("&str".into(), call, kcall("")),
            Ty::Opaque(n, None) => (
                n.clone(),
                format!("{n}({call})"),
                format!("{n}({})", kcall("")),
            ),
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
            Ty::OptScalar(s) => {
                params.push(("out".into(), format!("&mut [{s}]")));
                (
                    String::from("bool"),
                    format!(
                        "match {call} {{\n    Some(v) => {{\n        out[0] = v;\n        true\n    }}\n    None => false,\n}}"
                    ),
                    format!(
                        "let mut o = [{}; 1];\nif {} {{ Some(o[0]) }} else {{ None }}",
                        zero(s),
                        kcall("&mut o")
                    ),
                )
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
            Ty::ResultScalar(t) => {
                self.used.insert("hata");
                params.push(("out".into(), format!("&mut [{t}]")));
                (
                    "Hata".into(),
                    format!("Hata({call}.map(|v| out[0] = v).err())"),
                    format!(
                        "let mut o = [{}; 1];\nlet h = {};\nif kopru::hata_var(&h) {{ Err(kopru::hata_metni(&h).to_string()) }} else {{ Ok(o[0]) }}",
                        zero(t),
                        kcall("&mut o")
                    ),
                )
            }
            Ty::ResultOpaque(n) => {
                self.sonuc.insert(n.clone());
                let s = snake(n);
                let k = kcall("");
                (
                    format!("{n}Sonuc"),
                    format!("{n}Sonuc({call}.map({n}))"),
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
        let _ = writeln!(self.rt, "    pub safe fn {bridge}({ps}){arrow};");
        // Rattle tarafı: kabuktaki imzanın aynısı
        let _ = writeln!(
            self.wrap,
            "{}\n{}{} {{\n{wbody}\n}}",
            it.docs.join("\n"),
            it.vis,
            src(sig)
        );
        self.bridged += 1;
        Ok(())
    }

    /// Köprünün taşıyamadığı parametre baytla: (tam tip, Rust tarafı argüman, Rattle tarafı argüman, geri yazılır mı).
    fn packed(&mut self, n: &str, t: &syn::Type) -> Option<(String, String, String, bool)> {
        let data = self.data.as_ref()?;
        let out = match t {
            syn::Type::Reference(r) if r.lifetime.is_some() => return None,
            syn::Type::Reference(r) => match (&*r.elem, r.mutability.is_some()) {
                (syn::Type::Slice(s), false) => {
                    let full = format!("Vec<{}>", data.full(&s.elem)?);
                    (full.clone(), format!("&ac::<{full}>({n})"), format!("&paketle_dilim({n})"), false)
                }
                (e, false) => {
                    let full = data.full(e)?;
                    (full.clone(), format!("&ac::<{full}>({n})"), format!("&paketle({n})"), false)
                }
                (syn::Type::Slice(_), true) => return None,
                (e, true) => (data.full(e)?, format!("&mut {n}_ic"), format!("&paketle(&*{n})"), true),
            },
            _ => {
                let full = data.full(t)?;
                (full.clone(), format!("ac::<{full}>({n})"), format!("&paketle(&{n})"), false)
            }
        };
        self.used.insert("dizi");
        Some(out)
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
            Ty::SliceMut(s) => (format!("&mut [{s}]"), n.to_string(), name.to_string()),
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
            Ty::Opaque(t, None) => (t.clone(), format!("{n}.0"), format!("{name}.0")),
            Ty::Opaque(t, Some(false)) => {
                (format!("&{t}"), format!("&{n}.0"), format!("&{name}.0"))
            }
            Ty::Opaque(t, Some(true)) => (
                format!("&mut {t}"),
                format!("&mut {n}.0"),
                format!("&mut {name}.0"),
            ),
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

/// `rust_path`: Rust tarafı crate'inin adı (Bazel'de `<paket>_rust`).
#[cfg(test)]
fn generate(text: &str, rust_crate: &str, stem: &str, id: &str) -> Result<Out, String> {
    generate_with(text, rust_crate, stem, id, None)
}

fn generate_with(text: &str, rust_crate: &str, stem: &str, id: &str, data: Option<crate::dizi::Types>) -> Result<Out, String> {
    let file = syn::parse_file(text).map_err(|e| format!("kabuk okunamadı: {e}"))?;
    let mut shapes = vec![];
    for item in &file.items {
        let syn::Item::Struct(s) = item else { continue };
        if !shown(&s.vis) {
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
            vis: vis_src(&s.vis),
            pub_fields: s.fields.iter().any(|f| shown(&f.vis)),
        });
    }
    let mut out = Out { data, ..Out::default() };
    let mut items_wrap: Vec<(Option<String>, String)> = vec![];
    // Aynı adlı serbest fonksiyonlar `#[cfg]` ikizleridir (miniz_oxide'nin `update_adler32`'si):
    // köprü bir kez kurulur, Rust tarafı hangisi derlendiyse onu çağırır.
    let mut seen_fns: HashSet<String> = HashSet::new();
    for item in &file.items {
        match item {
            syn::Item::Impl(im) if im.trait_.is_none() => {
                let Some(this) = ident_of(&im.self_ty, "") else {
                    continue;
                };
                if Out::shape(&shapes, &this).is_none() {
                    // Tür kabukta değil (Rattle tarafında tanımlı): metotları köprüden geçemez, Rattle
                    // derlemesinde eksik kalırdı. Sessizce atlamak yerine elle yazılacak say.
                    for ii in &im.items {
                        if let syn::ImplItem::Fn(f) = ii {
                            out.hand.push(format!(
                                "{this}::{}: tür kabukta değil, metodu köprüden geçmez",
                                f.sig.ident
                            ));
                        }
                    }
                    continue;
                }
                for ii in &im.items {
                    let syn::ImplItem::Fn(f) = ii else { continue };
                    if !shown(&f.vis) {
                        continue;
                    }
                    let it = Item {
                        vis: vis_src(&f.vis),
                        this: Some(&this),
                        sig: &f.sig,
                        docs: docs(&f.attrs),
                    };
                    let before = out.wrap.len();
                    if let Err(why) = out.item(&it, &shapes) {
                        out.hand.push(format!("{this}::{}: {why}", f.sig.ident));
                        let _ = writeln!(
                            out.wrap,
                            "{}{} {{\nunimplemented!(\"rust2rattle kopru: elle yazılacak ({why})\")\n}}",
                            vis_src(&f.vis),
                            src(&f.sig)
                        );
                    }
                    let w = out.wrap.split_off(before);
                    items_wrap.push((Some(this.clone()), w));
                }
            }
            syn::Item::Impl(im) => {
                // Kabuktaki trait uygulaması (türü nerede tanımlı olursa olsun) köprüden geçmez.
                if let Some(this) = ident_of(&im.self_ty, "") {
                    out.hand.push(format!(
                        "{this}: `{}` uygulaması",
                        src(&im.trait_.as_ref().unwrap().1)
                    ));
                }
            }
            syn::Item::Fn(f) if shown(&f.vis) && seen_fns.insert(f.sig.ident.to_string()) => {
                let it = Item {
                    vis: vis_src(&f.vis),
                    this: None,
                    sig: &f.sig,
                    docs: docs(&f.attrs),
                };
                let before = out.wrap.len();
                if let Err(why) = out.item(&it, &shapes) {
                    out.hand.push(format!("{}: {why}", f.sig.ident));
                    let _ = writeln!(
                        out.wrap,
                        "{}{} {{\nunimplemented!(\"rust2rattle kopru: elle yazılacak ({why})\")\n}}",
                        vis_src(&f.vis),
                        src(&f.sig)
                    );
                }
                let w = out.wrap.split_off(before);
                items_wrap.push((None, w));
            }
            syn::Item::Const(c) if shown(&c.vis) => {
                out.hand.push(format!("{}: sabit", c.ident));
            }
            // Köprü yalnız sayı, dilim, metin ve opak tip taşır; trait geçmez. Kabuktaki trait'i kalan kod
            // kullanıyorsa (crypto-common'ın `OutputSizeUser`'ı) trait'in dayandığı kütüphane Rattle'a taşınmalı.
            syn::Item::Trait(t) if shown(&t.vis) => {
                out.hand.push(format!(
                    "{}: trait köprüden geçmez (dayandığı kütüphane Rattle'a taşınmalı)",
                    t.ident
                ));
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
        // Kabuğun tipleri `pub(crate)` olabilir; Rattle'a açık kendi kutuları.
        for o in &opaque {
            let _ = writeln!(rust, "pub struct {o}(super::{o});");
        }
    }
    // Aynı çevirme kodunu iki taraf da kullanır.
    let codec = (out.used.contains("dizi") || out.used.contains("bayt"))
        .then(|| format!("#[allow(unused_imports)]\nuse crate::r2r_dizi_{id}::{{Dizi, ac, paketle, paketle_dilim}};\n"));
    rust += codec.as_deref().unwrap_or("");
    if out.used.contains("bayt") {
        rust += "\n/// Baytlara çevrilmiş bir dönüş; Rattle tarafı okuyup değeri yeniden kurar.\npub struct Baytlar(Vec<u8>);\npub fn baytlar(b: &Baytlar) -> &[u8] {\n&b.0\n}\n";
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
    if out.used.contains("bayt") {
        types.push("Baytlar".into());
    }
    if out.used.contains("hata") {
        types.push("Hata".into());
    }
    if out.used.contains("metin") {
        types.push("Metin".into());
    }
    types.extend(out.sonuc.iter().map(|n| format!("{n}Sonuc")));
    let mut rt = format!(
        "// `{stem}.rs`'in Rattle'dan görüldüğü hâli; Rust tarafı `{stem}_kopru.rs`. rust2rattle kopru üretti.\n\
         // Sözleşmeleri kanıtsız kabul edilir (Rattle'da dış kod); Rust tarafı güvenli Rust olduğundan `safe`.\n\n#[rust_path = \"{rust_crate}::kopru_{id}\"]\nunsafe extern \"Rust\" {{\n"
    );
    for t in &types {
        let _ = writeln!(rt, "    pub type {t}: Drop;");
    }
    if out.used.contains("bayt") {
        rt += "    pub safe fn baytlar(b: &Baytlar) -> &[u8];\n";
    }
    if out.used.contains("hata") {
        rt += "    pub safe fn hata_var(h: &Hata) -> bool;\n    pub safe fn hata_metni(h: &Hata) -> &str;\n";
    }
    if out.used.contains("metin") {
        rt += "    pub safe fn metin_al(m: &Metin) -> &str;\n";
    }
    for n in &out.sonuc {
        let s = snake(n);
        let _ = write!(
            rt,
            "    pub safe fn {s}_sonuc_tamam(r: &{n}Sonuc) -> bool;\n    pub safe fn {s}_sonuc_hata(r: &{n}Sonuc) -> &str;\n    pub safe fn {s}_sonuc_al(r: {n}Sonuc) -> {n};\n"
        );
    }
    rt += &out.rt;
    rt += "}\n";

    // Rattle tarafı
    let mut wrap = format!(
        "//! Rattle derlemesinde `{stem}.rs`'in yerine geçer: arayüz aynı, içi `kopru.rt` üzerinden Rust\n\
         //! tarafına (`{stem}_kopru.rs`) gider. rust2rattle kopru üretti.\n\nuse crate::kopru_{id} as kopru;\n"
    );
    wrap += codec.as_deref().unwrap_or("");
    // Kabuğun kendi `use` satırları (std/core/alloc/crate/super kökenli): Rattle tarafı aynı modülün
    // yerine geçer, aynı adları görmeli (clap_lex'in `OsStr`'si). Dış kütüphane aktarmaları gelmez.
    for item in &file.items {
        let syn::Item::Use(u) = item else { continue };
        let root = match &u.tree {
            syn::UseTree::Path(p) => p.ident.to_string(),
            syn::UseTree::Glob(_) => "*".into(),
            _ => continue,
        };
        if ["std", "core", "alloc", "crate", "super", "self"].contains(&root.as_str()) {
            let mut line = src(item);
            if !line.contains("allow") {
                line = format!("#[allow(unused_imports)]\n{line}");
            }
            wrap += &format!("{line}\n");
        }
    }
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
                "#[derive({})]\n{}struct {}(u64);",
                keep.join(", "),
                s.vis,
                s.name
            );
        } else {
            let _ = writeln!(wrap, "{}struct {1}(kopru::{1});", s.vis, s.name);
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

/// Bir kabuğun köprüsü kurulduktan sonra: kaç fonksiyon geçti, neler elle kaldı.
pub struct Bridged {
    pub id: String,
    pub bridged: usize,
    pub hand: Vec<String>,
    /// Zaten kurulmuştu, dokunulmadı.
    pub already: bool,
}

/// Kabuk dosyasının crate içindeki kimliği: `src/`'ye göre yolu, `/` yerine `_` (`motor/fizik_kabuk.rs`
/// → `motor_fizik_kabuk`). Rattle'da modül adı `kopru_<kimlik>` olur.
pub(crate) fn shell_id(src: &Path, shell: &Path) -> String {
    shell
        .strip_prefix(src)
        .unwrap_or(shell)
        .with_extension("")
        .to_string_lossy()
        .replace(['/', '\\', '-'], "_")
}

/// `lib.rs`'ten kabuğa giden modül zinciri: (bildiren dosya, modülün adı) sırasıyla; sonuncusu
/// kabuğun kendisini bildirir.
pub(crate) fn chain(file: &Path, mod_rs: bool, target: &Path, depth: usize) -> Option<Vec<(PathBuf, String)>> {
    if depth > 12 {
        return None;
    }
    let ast = syn::parse_file(&std::fs::read_to_string(file).ok()?).ok()?;
    let dir = file.parent()?;
    for item in &ast.items {
        let syn::Item::Mod(m) = item else { continue };
        if m.content.is_some() {
            continue;
        }
        let name = m.ident.to_string();
        // Kapı: `#[cfg_attr(feature = "rattle", path = "x_kapi.rs")] mod kabuk;`
        let gate = m.attrs.iter().find_map(|a| {
            let t = a.to_token_stream().to_string().replace(' ', "");
            let p = t.strip_prefix("#[cfg_attr(feature=\"rattle\",path=\"")?;
            Some(dir.join(&p[..p.find('"')?]))
        });
        if gate.is_some_and(|g| std::fs::canonicalize(g).is_ok_and(|g| g == target)) {
            return Some(vec![(file.to_path_buf(), name)]);
        }
        let path_attr = m.attrs.iter().find_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) => Some(s.value()),
                _ => None,
            },
            _ => None,
        });
        let (child, child_mod_rs) = match path_attr {
            Some(p) => (dir.join(p), true),
            None => {
                let base = if mod_rs {
                    dir.to_path_buf()
                } else {
                    dir.join(file.file_stem()?)
                };
                let a = base.join(format!("{name}.rs"));
                if a.exists() {
                    (a, false)
                } else {
                    (base.join(&name).join("mod.rs"), true)
                }
            }
        };
        let Ok(child) = std::fs::canonicalize(&child) else {
            continue;
        };
        if child == target {
            return Some(vec![(file.to_path_buf(), name)]);
        }
        if let Some(mut rest) = chain(&child, child_mod_rs, target, depth + 1) {
            rest.insert(0, (file.to_path_buf(), name));
            return Some(rest);
        }
    }
    None
}

/// `from` klasöründen `to` dosyasına göreli yol (ikisi de aynı crate'te).
pub(crate) fn relative(from: &Path, to: &Path) -> String {
    let f: Vec<_> = from.components().collect();
    let t: Vec<_> = to.components().collect();
    let common = f.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let mut p = PathBuf::new();
    for _ in common..f.len() {
        p.push("..");
    }
    for c in &t[common..] {
        p.push(c);
    }
    p.to_string_lossy().replace('\\', "/")
}

/// Bir kabuğun köprüsünü kurar: üç dosyayı yazar, kabuğu bildiren dosyayı, üst modülleri, `lib.rs`'i
/// ve Cargo.toml'un özelliklerini bağlar. Aynı kabukta ikinci kez çalışınca dokunmaz.
pub fn bridge(shell: &Path) -> Result<Bridged, String> {
    let shell = std::fs::canonicalize(shell).map_err(|e| format!("{}: {e}", shell.display()))?;
    let text = std::fs::read_to_string(&shell).map_err(|e| e.to_string())?;
    let crate_dir = shell
        .ancestors()
        .skip(1)
        .find(|d| d.join("Cargo.toml").exists())
        .ok_or("Cargo.toml bulunamadı")?
        .to_path_buf();
    let src_dir = crate_dir.join("src");
    let lib = src_dir.join("lib.rs");
    let id = shell_id(&src_dir, &shell);
    let module = format!("kopru_{id}");
    let dir = shell.parent().unwrap();
    let stem = shell
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("kabuk")
        .to_string();
    let rust = dir.join(format!("{stem}_kopru.rs"));
    let rt = src_dir.join(format!("{module}.rt"));
    let wrap = dir.join(format!("rattle_{stem}.rs"));
    let lib_text = std::fs::read_to_string(&lib)
        .map_err(|_| "kütüphane değil (src/lib.rs yok)".to_string())?;
    if lib_text.contains(&format!("mod {module};")) {
        return Ok(Bridged {
            id,
            bridged: 0,
            hand: vec![],
            already: true,
        });
    }
    let links = chain(&lib, true, &shell, 0).ok_or("kabuk lib.rs'ten modül olarak bulunamadı")?;
    let pkg = crate_name(&shell).ok_or("paket adı okunamadı")?;
    let data = crate::program::has_parts().then(|| crate::dizi::Types::of(&crate_dir));
    let out = generate_with(&text, &format!("{pkg}_rust"), &stem, &id, data)?;
    let codec = out.data.as_ref().filter(|_| out.used.contains("dizi") || out.used.contains("bayt")).map(|d| d.code());
    if let Some(c) = &codec {
        let f = src_dir.join(format!("r2r_dizi_{id}.rs"));
        std::fs::write(&f, crate::license_head(&text) + c).map_err(|e| format!("{}: {e}", f.display()))?;
    }
    for (p, t) in [(&rust, &out.rust), (&rt, &out.rt), (&wrap, &out.wrap)] {
        std::fs::write(p, crate::license_head(&text) + t).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let _ = std::process::Command::new("rustfmt")
        .args(["--edition", "2024"])
        .arg(&rust)
        .arg(&wrap)
        .status();

    // 1. Kabuğa Rust tarafı modülü.
    if !text.contains("mod kopru;") {
        let line = format!(
            "\n// Rattle'ın çağırdığı Rust tarafı (rust2rattle kopru).\n#[cfg(feature = \"kopru\")]\n#[path = \"{stem}_kopru.rs\"]\npub mod kopru;\n"
        );
        std::fs::write(&shell, text + &line).map_err(|e| e.to_string())?;
    }

    // 2. Kabuğu bildiren dosya: Rattle'da (ve `kopru-dene`'de) kabuğun yerine Rattle tarafı geçer.
    let (decl, name) = links.last().unwrap().clone();
    let decl_text = std::fs::read_to_string(&decl).map_err(|e| e.to_string())?;
    let ast = syn::parse_file(&decl_text).map_err(|e| e.to_string())?;
    let item = ast
        .items
        .iter()
        .find_map(|i| match i {
            syn::Item::Mod(m) if m.ident == name && m.content.is_none() => Some(m),
            _ => None,
        })
        .unwrap();
    use syn::spanned::Spanned;
    let first = item
        .attrs
        .first()
        .map_or(item.span(), |a| a.span())
        .start()
        .line;
    let last = item.span().end().line;
    let ddir = decl.parent().unwrap();
    let (s_rel, w_rel) = (relative(ddir, &shell), relative(ddir, &wrap));
    let vis = vis_src(&item.vis);
    let block = format!(
        "// Rattle'da (ve `kopru-dene` ile Rust'ta) kabuğun yerine köprüden geçen hâli (rust2rattle kopru).\n\
         #[cfg_attr(any(feature = \"rattle\", feature = \"kopru-dene\"), path = \"{w_rel}\")]\n\
         #[cfg_attr(not(any(feature = \"rattle\", feature = \"kopru-dene\")), path = \"{s_rel}\")]\n\
         {vis}mod {name};\n\
         #[cfg(feature = \"kopru-dene\")]\n#[path = \"{s_rel}\"]\nmod gercek_{name};\n\
         #[cfg(all(feature = \"kopru\", not(feature = \"kopru-dene\")))]\npub use {name}::kopru as {module};\n\
         #[cfg(feature = \"kopru-dene\")]\npub use gercek_{name}::kopru as {module};"
    );
    let mut lines: Vec<String> = decl_text.lines().map(String::from).collect();
    lines.splice(first - 1..last, [block]);
    std::fs::write(&decl, lines.join("\n") + "\n").map_err(|e| e.to_string())?;

    // 3. Üst modüller `kopru_<kimlik>`'i köke kadar açar; kök Rattle'da `.rt`'yi modül yapar.
    // Koşullar zincir boyunca birikir: üstteki aktarma, alttaki her koşullu modül varsa geçerlidir.
    let mut acc_cfgs = String::new();
    for (file, child) in links[..links.len() - 1].iter().rev() {
        let t = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        // `#[cfg(feature = "arbitrary")] mod arbitrary;` gibi koşullu modülün aktarması da aynı koşulla
        // (bitflags, crypto-common): yoksa özellik kapalıyken `kopru-dene` derlemesi modülü bulamaz.
        let cfgs: String = syn::parse_file(&t)
            .ok()
            .and_then(|f| {
                f.items.into_iter().find_map(|i| match i {
                    syn::Item::Mod(m) if m.ident == child.as_str() => Some(m.attrs),
                    _ => None,
                })
            })
            .unwrap_or_default()
            .iter()
            .filter(|a| a.path().is_ident("cfg"))
            .map(|a| format!("{}\n", src(a)))
            .collect();
        acc_cfgs += &cfgs;
        let add = format!("\n{acc_cfgs}#[cfg(feature = \"kopru\")]\npub use {child}::{module};\n");
        if !t.contains(add.trim()) {
            std::fs::write(file, t + &add).map_err(|e| e.to_string())?;
        }
    }
    let t = std::fs::read_to_string(&lib).map_err(|e| e.to_string())?;
    let add = format!(
        "\n// Rattle'da köprünün bildirimi: `{module}.rt` (rust2rattle kopru).\n#[cfg(all(feature = \"rattle\", not(feature = \"kopru\")))]\nmod {module};\n"
    ) + &codec.map_or(String::new(), |_| {
        format!(
            "// Yapıların köprüdeki bayt hâli, iki tarafta aynı kod.\n#[cfg(any(feature = \"rattle\", feature = \"kopru\"))]\nmod r2r_dizi_{id};\n"
        )
    });
    std::fs::write(&lib, t + &add).map_err(|e| e.to_string())?;

    // 4. Cargo özellikleri.
    let manifest = crate_dir.join("Cargo.toml");
    let m = std::fs::read_to_string(&manifest).map_err(|e| e.to_string())?;
    let doc: toml::Table = m.parse().map_err(|e| format!("Cargo.toml: {e}"))?;
    let have = doc.get("features").and_then(|f| f.as_table());
    let missing: Vec<&str> = [
        ("kopru", "kopru = []"),
        ("kopru-dene", "kopru-dene = [\"kopru\"]"),
        ("rattle", "rattle = []"),
    ]
    .into_iter()
    .filter(|(k, _)| !have.is_some_and(|h| h.contains_key(*k)))
    .map(|(_, l)| l)
    .collect();
    if !missing.is_empty() {
        let lines = missing.join("\n");
        let m = match m.find("\n[features]\n") {
            Some(i) => format!(
                "{}\n[features]\n{lines}\n{}",
                &m[..i],
                &m[i + "\n[features]\n".len()..]
            ),
            None if m.starts_with("[features]\n") => {
                format!("[features]\n{lines}\n{}", &m["[features]\n".len()..])
            }
            None => format!("{}\n[features]\n{lines}\n", m.trim_end()),
        };
        std::fs::write(&manifest, m).map_err(|e| e.to_string())?;
    }
    Ok(Bridged {
        id,
        bridged: out.bridged,
        hand: out.hand,
        already: false,
    })
}

/// Komut: tek kabuğun köprüsü.
pub fn run(shell: &Path) -> Result<(), String> {
    let b = bridge(shell)?;
    if b.already {
        println!(
            "köprü zaten kurulu (kopru_{}); kabuk değiştiyse üretilen dosyaları silip yeniden çalıştırın",
            b.id
        );
        return Ok(());
    }
    println!(
        "köprü kopru_{}: {} fonksiyon, elle yazılacak: {}",
        b.id,
        b.bridged,
        b.hand.len()
    );
    for h in &b.hand {
        println!("  elle: {h}");
    }
    println!("Dene: cargo test --features kopru-dene (crate'in testleri köprüden geçer)");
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
    fn secenekli_sayi_donusu() {
        let src = "pub(super) fn random_seed() -> Option<u64> { Some(1) }";
        let o = generate(src, "m_rust", "g_kabuk", "g_kabuk").unwrap();
        assert!(o.hand.is_empty(), "{:?}", o.hand);
        assert!(
            o.rt.contains("fn random_seed(out: &mut [u64]) -> bool;"),
            "{}",
            o.rt
        );
    }

    #[test]
    fn yerinde_yazilan_dilim() {
        let src = "pub(super) fn apply(out: &mut [u8], at: usize) { out[at] = 1; }";
        let o = generate(src, "m_rust", "core_kabuk", "core_kabuk").unwrap();
        assert!(o.hand.is_empty(), "{:?}", o.hand);
        assert!(o.rt.contains("out: &mut [u8], at: usize"), "{}", o.rt);
    }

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
            pub fn count(s: &str) -> Result<u64, String> { todo!() }
        "#;
        let o = generate(src, "x_rust", "kabuk", "kabuk").unwrap();
        assert_eq!(o.bridged, 6);
        assert_eq!(o.hand, ["Sim::odd: `x` parametresinin tipi"]);
        assert!(o.rt.contains("fn sim_add(s: &mut Sim, p: &[f32], t: &[u32]) -> Hata;"));
        assert!(o.rt.contains("fn sim_pose(s: &Sim, b: u64, out0: &mut [f32], out1: &mut [f32]);"));
        assert!(o.rt.contains("fn make(s: &str) -> SimSonuc;"));
        assert!(o.rt.contains("type Metin: Drop;"));
        assert!(o.rt.contains("fn count(s: &str, out: &mut [u64]) -> Hata;"));
        assert!(o.rust.contains("Hata(super::count(s).map(|v| out[0] = v).err())"));
        assert!(o.wrap.contains("Ok(o[0])"));
        assert!(o.wrap.contains("pub struct Body(u64);"));
        assert!(o.rust.contains("position(|x| *x == v)"));
    }
}

/// Köprülü crate'te dosyada kalan `use rapier3d::prelude::*;` Rattle'da o kütüphaneyi bulamaz (yalnız köprü `.rt`'si
/// görür). Kayıtta olmayan kütüphanenin kabuklama dipnotundaki satırı Rattle'da ve `kopru-dene`'de kapanır: kalan kod
/// onun trait'ini gerçekten kullanıyorsa `kopru-dene` derlemesi bunu gösterir.
pub(crate) fn gate_left_imports(dir: &Path, missing: &HashSet<String>) {
    let mut files = Vec::new();
    crate::rust_files(&dir.join("src"), &HashSet::new(), &mut files);
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let Some(at) = text.find(crate::incelt::FOOTER) else { continue };
        let mut new = text[..at].to_string();
        for line in text[at..].split_inclusive('\n') {
            let root = line.strip_prefix("use ").and_then(|l| l.trim_start_matches("::").split("::").next());
            if root.is_some_and(|r| missing.contains(r)) {
                new.push_str("#[cfg(not(any(feature = \"rattle\", feature = \"kopru-dene\")))]\n");
            }
            new.push_str(line);
        }
        if new != text {
            std::fs::write(&f, new).ok();
        }
    }
}
