//! Köprüden yapı geçirmek: köprü yalnız sayı, dilim ve metin taşır; açık alanlı yapılar (`&MapMesh`), demetli diziler
//! (`&mut Vec<Pose>`) bayta çevrilip karşıda yeniden kurulur. İki tarafın çevirme kodu aynı dosyadır (`r2r_dizi_*.rs`).
//!
//! Kapsam: sayı, `bool`, `char`, `String`, dizi, demet, `Vec`, `Option`, `Result` ve bütün alanları açık yapılar (crate'in
//! kendisinde ya da `path = ..` ile bağlı kütüphanenin kökünde). Enum, genel tip, ömür ve özel alan yok: elle kalır.

use quote::ToTokens;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const LEAVES: &[&str] = &[
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize", "f32", "f64", "bool", "char", "String",
];

/// Tipin arandığı yer: yol öneki (`crate`, `rr_format`) ve o crate'in dosyaları (modül yoluyla).
struct Place {
    prefix: String,
    files: Vec<(Vec<String>, syn::File)>,
}

pub struct Types {
    places: Vec<Place>,
    /// Kurulan yapılar: tam yol → alanlar.
    structs: RefCell<BTreeMap<String, Vec<(String, String)>>>,
    /// Enumlar yalnız `bagla`'da taşınır (`None`: köprü, onları almaz).
    enums: Option<RefCell<BTreeMap<String, syn::ItemEnum>>>,
}

impl Types {
    pub fn of(crate_dir: &Path) -> Types {
        let mut places = vec![place("crate", crate_dir, false)];
        for (name, dir) in path_deps(crate_dir) {
            places.push(place(&name, &dir, true));
        }
        Types { places, structs: RefCell::default(), enums: None }
    }

    pub fn with_enums(crate_dir: &Path) -> Types {
        Types { enums: Some(RefCell::default()), ..Types::of(crate_dir) }
    }

    pub fn built_enums(&self) -> Vec<(String, syn::ItemEnum)> {
        self.enums.iter().flat_map(|e| e.borrow().iter().map(|(p, e)| (p.clone(), e.clone())).collect::<Vec<_>>()).collect()
    }

    /// Kabukta yazılı tipin iki tarafta da geçerli tam yazımı; taşınamıyorsa `None`.
    pub fn full(&self, t: &syn::Type) -> Option<String> {
        self.resolve(t, 0, 0)
    }

    fn resolve(&self, t: &syn::Type, at: usize, depth: usize) -> Option<String> {
        if depth > 16 {
            return None;
        }
        let go = |t: &syn::Type| self.resolve(t, at, depth + 1);
        match t {
            syn::Type::Paren(p) => go(&p.elem),
            syn::Type::Array(a) => {
                matches!(&a.len, syn::Expr::Lit(_)).then_some(())?;
                Some(format!("[{}; {}]", go(&a.elem)?, a.len.to_token_stream()))
            }
            syn::Type::Tuple(tt) if tt.elems.len() <= 6 => {
                let v: Option<Vec<String>> = tt.elems.iter().map(go).collect();
                Some(format!("({})", v?.iter().map(|x| format!("{x},")).collect::<String>()))
            }
            syn::Type::Path(p) if p.qself.is_none() => {
                let last = p.path.segments.last()?;
                let name = last.ident.to_string();
                if let syn::PathArguments::AngleBracketed(a) = &last.arguments {
                    let v: Option<Vec<String>> = a
                        .args
                        .iter()
                        .map(|g| if let syn::GenericArgument::Type(t) = g { go(t) } else { None })
                        .collect();
                    let v = v?;
                    return match (name.as_str(), v.len()) {
                        ("Vec" | "Option", 1) | ("Result", 2) => Some(format!("{name}<{}>", v.join(", "))),
                        _ => None,
                    };
                }
                if p.path.segments.len() == 1 && LEAVES.contains(&name.as_str()) {
                    return Some(name);
                }
                let first = p.path.segments.first()?.ident.to_string();
                let from = self.places.iter().position(|x| p.path.segments.len() > 1 && x.prefix == first).unwrap_or(at);
                self.named(&name, from, depth)
            }
            _ => None,
        }
    }

    fn named(&self, name: &str, at: usize, depth: usize) -> Option<String> {
        let place = &self.places[at];
        for (module, file) in &place.files {
            for i in &file.items {
                match i {
                    syn::Item::Type(a) if a.ident == name && a.generics.params.is_empty() => {
                        return self.resolve(&a.ty, at, depth + 1);
                    }
                    syn::Item::Struct(s) if s.ident == name => {
                        if !s.generics.params.is_empty() {
                            return None;
                        }
                        let path = [&[place.prefix.clone()], &module[..], &[name.to_string()]].concat().join("::");
                        if self.structs.borrow().contains_key(&path) {
                            return Some(path);
                        }
                        let syn::Fields::Named(fields) = &s.fields else { return None };
                        let mut out = vec![];
                        for f in &fields.named {
                            matches!(f.vis, syn::Visibility::Public(_)).then_some(())?;
                            out.push((f.ident.as_ref()?.to_string(), self.resolve(&f.ty, at, depth + 1)?));
                        }
                        self.structs.borrow_mut().insert(path.clone(), out);
                        return Some(path);
                    }
                    syn::Item::Enum(e) if e.ident == name => {
                        let enums = self.enums.as_ref()?;
                        if !e.generics.params.is_empty() || e.attrs.iter().any(|a| a.path().is_ident("non_exhaustive")) {
                            return None;
                        }
                        let path = [&[place.prefix.clone()], &module[..], &[name.to_string()]].concat().join("::");
                        if !enums.borrow().contains_key(&path) {
                            for f in e.variants.iter().flat_map(|v| &v.fields) {
                                self.resolve(&f.ty, at, depth + 1)?;
                            }
                            enums.borrow_mut().insert(path.clone(), e.clone());
                        }
                        return Some(path);
                    }
                    _ => {}
                }
            }
        }
        // `use rr_format::MapMesh;` ile gelen ad: bağlı kütüphanenin kökünde.
        (at == 0).then_some(())?;
        self.named(name, self.used(name)?, depth + 1)
    }

    fn used(&self, name: &str) -> Option<usize> {
        let files = &self.places[0].files;
        self.places.iter().enumerate().skip(1).find_map(|(n, p)| {
            files
                .iter()
                .flat_map(|(_, f)| &f.items)
                .any(|i| {
                    let syn::Item::Use(u) = i else { return false };
                    let s = u.tree.to_token_stream().to_string();
                    s.starts_with(&format!("{} ::", p.prefix)) && s.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == name)
                })
                .then_some(n)
        })
    }

    /// Şimdiye kadar kurulan yapılar: tam yol → alanlar.
    pub fn built(&self) -> Vec<(String, Vec<(String, String)>)> {
        self.structs.borrow().iter().map(|(p, f)| (p.clone(), f.clone())).collect()
    }

    /// `r2r_dizi_*.rs`'in metni.
    pub fn code(&self) -> String {
        let mut s = CODEC.to_string();
        for (path, fields) in self.structs.borrow().iter() {
            let write: String = fields.iter().map(|(f, _)| format!("        self.{f}.yaz(o);\n")).collect();
            let read: String = fields.iter().map(|(f, t)| format!("            {f}: <{t} as Dizi>::oku(b, i),\n")).collect();
            s.push_str(&format!(
                "\nimpl Dizi for {path} {{\n    fn yaz(&self, o: &mut Vec<u8>) {{\n{write}    }}\n    fn oku(b: &[u8], i: &mut usize) -> Self {{\n        {path} {{\n{read}        }}\n    }}\n}}\n"
            ));
        }
        s
    }
}

/// `module` dosyasında `pub mod name;` var mı.
fn declares(files: &[(Vec<String>, syn::File)], module: &[String], name: &str) -> bool {
    files.iter().filter(|(m, _)| m == module).flat_map(|(_, f)| &f.items).any(|i| {
        matches!(i, syn::Item::Mod(m) if m.ident == name && matches!(m.vis, syn::Visibility::Public(_))
            && !m.attrs.iter().any(|a| a.path().is_ident("cfg")))
    })
}

fn place(prefix: &str, dir: &Path, root_only: bool) -> Place {
    let src = dir.join("src");
    let mut files = Vec::new();
    crate::rust_files_all(&src, &Default::default(), &mut files);
    files.retain(|f| !crate::is_shell(&f.display().to_string()));
    files.sort_by_key(|f| (!f.ends_with("src/lib.rs"), f.clone()));
    let mut files: Vec<(Vec<String>, syn::File)> = files
        .iter()
        .filter_map(|f| Some((crate::turet::module_path(&src, f), syn::parse_file(&std::fs::read_to_string(f).ok()?).ok()?)))
        .collect();
    if root_only {
        // Başka crate'te yalnız kökten `pub mod` ile görünen modüller.
        let open: Vec<Vec<String>> = files.iter().filter(|(m, _)| (0..m.len()).all(|n| declares(&files, &m[..n], &m[n]))).map(|(m, _)| m.clone()).collect();
        files.retain(|(m, _)| open.contains(m));
    }
    Place { prefix: prefix.to_string(), files }
}

/// `[dependencies]`'te `path = ..` ile (ya da çalışma alanından) bağlanan kütüphaneler.
pub(crate) fn path_deps(dir: &Path) -> Vec<(String, PathBuf)> {
    let read = |p: &Path| -> toml::Table { std::fs::read_to_string(p).ok().and_then(|t| t.parse().ok()).unwrap_or_default() };
    let own = read(&dir.join("Cargo.toml"));
    let shared = dir.ancestors().skip(1).find_map(|d| {
        let t = read(&d.join("Cargo.toml"));
        Some((d.to_path_buf(), t.get("workspace")?.get("dependencies")?.as_table()?.clone()))
    });
    let Some(deps) = own.get("dependencies").and_then(|d| d.as_table()) else { return vec![] };
    deps.iter()
        .filter_map(|(name, d)| {
            let path = match d.get("path").and_then(|p| p.as_str()) {
                Some(p) => dir.join(p),
                None => {
                    d.get("workspace")?;
                    let (root, t) = shared.as_ref()?;
                    root.join(t.get(name)?.get("path")?.as_str()?)
                }
            };
            Some((name.replace('-', "_"), path))
        })
        .collect()
}

const CODEC: &str = r#"//! Yapıları köprüden geçiren bayt çevirisi; Rust ve Rattle tarafı bu dosyayı ortak kullanır. rust2rattle üretti.
#![allow(dead_code)]

pub trait Dizi: Sized {
    fn yaz(&self, o: &mut Vec<u8>);
    fn oku(b: &[u8], i: &mut usize) -> Self;
}

pub fn paketle<T: Dizi>(v: &T) -> Vec<u8> {
    let mut o = Vec::new();
    v.yaz(&mut o);
    o
}

/// `Vec<T>` ile aynı biçim.
pub fn paketle_dilim<T: Dizi>(v: &[T]) -> Vec<u8> {
    let mut o = Vec::new();
    (v.len() as u64).yaz(&mut o);
    for x in v {
        x.yaz(&mut o);
    }
    o
}

pub fn ac<T: Dizi>(b: &[u8]) -> T {
    let mut i = 0;
    T::oku(b, &mut i)
}

fn bayt(b: &[u8], i: &mut usize) -> u8 {
    let x = b[*i];
    *i += 1;
    x
}

macro_rules! sayi {
    ($($t:ident $n:literal,)*) => { $(
        impl Dizi for $t {
            fn yaz(&self, o: &mut Vec<u8>) {
                o.extend_from_slice(&self.to_le_bytes());
            }
            fn oku(b: &[u8], i: &mut usize) -> Self {
                let mut a = [0u8; $n];
                for x in a.iter_mut() {
                    *x = bayt(b, i);
                }
                $t::from_le_bytes(a)
            }
        }
    )* };
}
sayi! { u8 1, u16 2, u32 4, u64 8, i8 1, i16 2, i32 4, i64 8, }

macro_rules! ara {
    ($($t:ident $w:ident, |$v:ident| $to:expr, |$r:ident| $from:expr;)*) => { $(
        impl Dizi for $t {
            fn yaz(&self, o: &mut Vec<u8>) {
                let $v = *self;
                let w: $w = $to;
                w.yaz(o);
            }
            fn oku(b: &[u8], i: &mut usize) -> Self {
                let $r = <$w as Dizi>::oku(b, i);
                $from
            }
        }
    )* };
}
ara! {
    usize u64, |v| v as u64, |r| r as usize;
    isize i64, |v| v as i64, |r| r as isize;
    f32 u32, |v| v.to_bits(), |r| f32::from_bits(r);
    f64 u64, |v| v.to_bits(), |r| f64::from_bits(r);
    bool u8, |v| v as u8, |r| r != 0;
    char u32, |v| v as u32, |r| char::from_u32(r).expect("harf");
}

impl Dizi for String {
    fn yaz(&self, o: &mut Vec<u8>) {
        (self.len() as u64).yaz(o);
        o.extend_from_slice(self.as_bytes());
    }
    fn oku(b: &[u8], i: &mut usize) -> Self {
        let n = <u64 as Dizi>::oku(b, i) as usize;
        let s = b[*i..*i + n].to_vec();
        *i += n;
        String::from_utf8(s).expect("metin")
    }
}

impl<T: Dizi> Dizi for Vec<T> {
    fn yaz(&self, o: &mut Vec<u8>) {
        (self.len() as u64).yaz(o);
        for x in self.iter() {
            x.yaz(o);
        }
    }
    fn oku(b: &[u8], i: &mut usize) -> Self {
        let n = <u64 as Dizi>::oku(b, i);
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(T::oku(b, i));
        }
        v
    }
}

impl<T: Dizi, const N: usize> Dizi for [T; N] {
    fn yaz(&self, o: &mut Vec<u8>) {
        for x in self.iter() {
            x.yaz(o);
        }
    }
    fn oku(b: &[u8], i: &mut usize) -> Self {
        std::array::from_fn::<T, N, _>(|_| T::oku(b, i))
    }
}

impl<T: Dizi> Dizi for Option<T> {
    fn yaz(&self, o: &mut Vec<u8>) {
        match self {
            Some(x) => {
                o.push(1);
                x.yaz(o);
            }
            None => o.push(0),
        }
    }
    fn oku(b: &[u8], i: &mut usize) -> Self {
        if bayt(b, i) == 1 { Some(T::oku(b, i)) } else { None }
    }
}

impl<T: Dizi, E: Dizi> Dizi for Result<T, E> {
    fn yaz(&self, o: &mut Vec<u8>) {
        match self {
            Ok(x) => {
                o.push(1);
                x.yaz(o);
            }
            Err(e) => {
                o.push(0);
                e.yaz(o);
            }
        }
    }
    fn oku(b: &[u8], i: &mut usize) -> Self {
        if bayt(b, i) == 1 { Ok(T::oku(b, i)) } else { Err(E::oku(b, i)) }
    }
}

impl Dizi for () {
    fn yaz(&self, _: &mut Vec<u8>) {}
    fn oku(_: &[u8], _: &mut usize) -> Self {}
}

macro_rules! demet {
    ($(($($t:ident $n:tt),+))*) => { $(
        impl<$($t: Dizi),+> Dizi for ($($t,)+) {
            fn yaz(&self, o: &mut Vec<u8>) {
                $(self.$n.yaz(o);)+
            }
            fn oku(b: &[u8], i: &mut usize) -> Self {
                ($($t::oku(b, i),)+)
            }
        }
    )* };
}
demet! { (A 0) (A 0, B 1) (A 0, B 1, C 2) (A 0, B 1, C 2, D 3) (A 0, B 1, C 2, D 3, E 4) (A 0, B 1, C 2, D 3, E 4, F 5) }
"#;
