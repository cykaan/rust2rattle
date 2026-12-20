//! Tip yazma (`rust2rattle cast`): `x as *const _` ve `x as *mut _` dönüşümlerinde `_`'nin yerine
//! hedef tipi yazar. Rattle, hedefi sonradan çözülen işaretçi dönüşümünü reddeder ("Write the
//! pointer's type"); Rust'ta ikisi de aynı koddur. Tipi rust-analyzer söyler; yazılan her dosyadan
//! sonra `cargo check` çalışır, derlenmeyen dönüşüm eski haline döner.
//!
//! Aynı adım `x.fork()` / `x.try_fork()` çağrılarını (rand_core `SeedableRng`) `<T>::from_rng(&mut x)` /
//! `<T>::try_from_rng(&mut x)` yapar: rattle-tr'de bu ikisi kapalı (kanıtlayıcı `Self: Rng` koşulunu
//! aktaramıyor), gövdeleri tam olarak bu çağrı. `T` de rust-analyzer'dan gelir.

use super::*;
use crate::incelt::{Ra, cargo_check};
use crate::kabukla::Text;
use quote::ToTokens;
use syn::visit::{self, Visit};

/// Yazılan düzeltme: `_`'nin bayt aralığı ve yerine yazılan tip.
type Edit = (usize, usize, String);

/// Bir dönüşüm: ifadenin bayt aralığı ve `_`'nin bayt aralığı.
struct Cast {
    expr: (usize, usize),
    hole: (usize, usize),
}

/// `x.fork()` / `x.try_fork()`: çağrının ve alıcının (`x`) bayt aralığı.
struct Fork {
    call: (usize, usize),
    recv: (usize, usize),
    /// Metot adının (`fork`) başladığı bayt: rust-analyzer'a tanımı buradan sorulur.
    method: usize,
    /// `try_fork` mu; alıcı yazarken paranteze alınmalı mı.
    try_: bool,
    paren: bool,
    /// Alıcı düz bir ad ya da alan mı (`a`, `self.rng`).
    named: bool,
}

/// Bir adın hover metninden tipi: `let mut a: T` → `T`, `Ag\n\nrng: T` → `T`, `r: &mut R` → `&mut R`.
fn name_type(hover: &str) -> Option<String> {
    let last = hover.lines().rev().find(|l| !l.trim().is_empty())?;
    let (_, ty) = last.split_once(": ")?;
    let ty = ty.trim().trim_end_matches(',');
    (!ty.is_empty() && !ty.contains(['(', ')']) && !ty.contains("->")).then(|| ty.to_string())
}

struct Finder<'a> {
    t: &'a Text<'a>,
    out: Vec<Cast>,
    forks: Vec<Fork>,
    /// Dosyadaki genel tip parametrelerinin adları (`fn f<R: SeedableRng>` → `R`).
    generics: HashSet<String>,
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_expr_cast(&mut self, c: &'ast syn::ExprCast) {
        if let syn::Type::Ptr(p) = &*c.ty
            && let syn::Type::Infer(i) = &*p.elem
        {
            let expr = self.t.extent(c.to_token_stream());
            let hole = self.t.extent(i.to_token_stream());
            if expr.0 < expr.1 && hole.0 < hole.1 {
                self.out.push(Cast { expr, hole });
            }
        }
        visit::visit_expr_cast(self, c);
    }

    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        let name = m.method.to_string();
        if (name == "fork" || name == "try_fork") && m.args.is_empty() && m.turbofish.is_none() {
            let call = self.t.extent(m.to_token_stream());
            let recv = self.t.extent(m.receiver.to_token_stream());
            if call.0 < call.1 && recv.0 < recv.1 {
                use syn::Expr::*;
                let paren = !matches!(
                    &*m.receiver,
                    Path(_) | Field(_) | MethodCall(_) | Call(_) | Index(_) | Paren(_)
                );
                let method = self.t.extent(m.method.to_token_stream()).0;
                let named = matches!(&*m.receiver, Path(_) | Field(_));
                self.forks.push(Fork {
                    call,
                    recv,
                    method,
                    try_: name == "try_fork",
                    paren,
                    named,
                });
            }
        }
        visit::visit_expr_method_call(self, m);
    }

    /// `println!("{}", a.fork())` gibi makroların argümanları syn için düz token'dır; virgülle ayrılmış
    /// ifadeler olarak okunabiliyorsa içleri de taranır (konumlar kaynaktaki yerleridir).
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        use syn::parse::Parser;
        let p = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        if let Ok(args) = p.parse2(m.tokens.clone()) {
            for e in &args {
                self.visit_expr(e);
            }
        }
        visit::visit_macro(self, m);
    }

    fn visit_type_param(&mut self, p: &'ast syn::TypeParam) {
        self.generics.insert(p.ident.to_string());
        visit::visit_type_param(self, p);
    }
}

/// Dosyadaki fork çağrıları ve genel tip parametrelerinin adları.
fn forks(text: &str) -> (Vec<Fork>, HashSet<String>) {
    let Ok(ast) = syn::parse_file(text) else {
        return (vec![], HashSet::new());
    };
    let t = Text::new(text);
    let mut f = Finder {
        t: &t,
        out: vec![],
        forks: vec![],
        generics: HashSet::new(),
    };
    f.visit_file(&ast);
    (f.forks, f.generics)
}

/// `fork`'un tanımı (`file` içinde `at` baytı) `SeedableRng` trait'inin kendi varsayılan gövdesi mi?
/// Değilse bir tip `fork`'u kendi gövdesiyle yeniden yazmıştır: `from_rng`'ye çevirmek davranışı değiştirir.
fn is_default_fork(file_text: &str, at: usize) -> bool {
    struct T<'a> {
        t: &'a Text<'a>,
        at: usize,
        hit: bool,
    }
    impl<'ast> Visit<'ast> for T<'_> {
        fn visit_item_trait(&mut self, tr: &'ast syn::ItemTrait) {
            if tr.ident == "SeedableRng" {
                let (s, e) = self.t.extent(tr.to_token_stream());
                self.hit |= s <= self.at && self.at < e;
            }
            visit::visit_item_trait(self, tr);
        }
    }
    let Ok(ast) = syn::parse_file(file_text) else {
        return false;
    };
    let t = Text::new(file_text);
    let mut v = T {
        t: &t,
        at,
        hit: false,
    };
    v.visit_file(&ast);
    v.hit
}

/// fork düzeltmesi: alıcının tipi `T` ya da `&mut T`, çağrının tipi `T` (fork) ya da `Result<T, _>`
/// (try_fork) olmalı; değilse başka bir `fork` metodudur, dokunulmaz.
fn fork_edit(text: &str, f: &Fork, recv_ty: &str, call_ty: &str) -> Option<Edit> {
    let (by_ref, ty) = match recv_ty.strip_prefix("&mut ") {
        Some(t) => (true, t.trim()),
        None => (false, recv_ty.trim()),
    };
    if !writable(ty) {
        return None;
    }
    let ok = if f.try_ {
        call_ty
            .strip_prefix("Result<")
            .is_some_and(|r| r.starts_with(ty) && r[ty.len()..].starts_with(','))
    } else {
        call_ty == ty
    };
    if !ok {
        return None;
    }
    let r = &text[f.recv.0..f.recv.1];
    let r = if f.paren {
        format!("({r})")
    } else {
        r.to_string()
    };
    let arg = if by_ref {
        format!("&mut *{r}")
    } else {
        format!("&mut {r}")
    };
    let func = if f.try_ { "try_from_rng" } else { "from_rng" };
    Some((f.call.0, f.call.1, format!("<{ty}>::{func}({arg})")))
}

fn casts(text: &str) -> Vec<Cast> {
    let Ok(ast) = syn::parse_file(text) else {
        return vec![];
    };
    let t = Text::new(text);
    let mut f = Finder {
        t: &t,
        out: vec![],
        forks: vec![],
        generics: HashSet::new(),
    };
    f.visit_file(&ast);
    f.out
}

/// `*const u8` → `u8`. Çözülmemiş (`_`, `{unknown}`) ya da yazılamayan (`impl`, kapanış) tip: yok.
fn pointee(ty: &str) -> Option<&str> {
    let p = ty
        .strip_prefix("*const ")
        .or_else(|| ty.strip_prefix("*mut "))?
        .trim();
    writable(p).then_some(p)
}

/// Kaynağa yazılabilir tip: çözülmemiş (`_`, `{unknown}`) ya da yazılamayan (`impl`, kapanış) değil.
fn writable(p: &str) -> bool {
    let bad = p.is_empty()
        || p.split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|w| w == "_")
        || p.contains('{')
        || p.contains("impl ")
        || p.contains('\n')
        || p.contains("'_");
    !bad
}

/// Projedeki her crate'te dönüşümlerin tipini yazar. Döndürür: rapor satırları.
pub(crate) fn run(root: &Path, target: Option<&str>) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    // Önce bak: hiç dönüşüm yoksa rust-analyzer'ı açmaya gerek yok.
    let mut work: Vec<(&Crate, Vec<PathBuf>)> = Vec::new();
    for c in &crates {
        if c.web != target.is_some_and(|t| t.starts_with("wasm32")) {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&c.dir, &crate_dirs, &mut files);
        files.retain(|f| {
            !is_shell(&f.to_string_lossy())
                && fs::read_to_string(f)
                    .is_ok_and(|t| !casts(&t).is_empty() || !forks(&t).0.is_empty())
        });
        if !files.is_empty() {
            work.push((c, files));
        }
    }
    if work.is_empty() {
        return vec![];
    }
    let mut ra = Ra::start(root, target);
    let mut report = Vec::new();
    for (c, files) in work {
        // dosya → (özgün metin, yazılan dönüşümler: `_`'nin yeri, yazılan tip)
        let mut done: Vec<(PathBuf, String, Vec<Edit>)> = Vec::new();
        let mut unknown = 0;
        let mut fork_unknown = 0;
        // Kendi fork'u olan ya da genel tipteki çağrılar: (dosya:satır, neden).
        let mut fork_kept: Vec<String> = Vec::new();
        for f in files {
            let f = fs::canonicalize(&f).unwrap_or(f);
            let text = fs::read_to_string(&f).unwrap();
            let mut edits = Vec::new();
            for cast in casts(&text) {
                match ra
                    .expr_type(&f, &text, cast.expr.0, cast.expr.1)
                    .as_deref()
                    .and_then(pointee)
                {
                    Some(p) => edits.push((cast.hole.0, cast.hole.1, p.to_string())),
                    None => unknown += 1,
                }
            }
            let (fks, generics) = forks(&text);
            for fk in fks {
                // İçinde başka düzeltme olan (ya da başkasının içinde kalan) çağrıya dokunma.
                if edits
                    .iter()
                    .any(|(s, e, _)| *s < fk.call.1 && fk.call.0 < *e)
                {
                    continue;
                }
                let recv_ty = ra.expr_type(&f, &text, fk.recv.0, fk.recv.1);
                let call_ty = ra.expr_type(&f, &text, fk.call.0, fk.call.1);
                let line = text[..fk.call.0].matches('\n').count() + 1;
                let at = format!("{}:{line}", f.strip_prefix(root).unwrap_or(&f).display());
                // Makro içinde aralık hover'ı çalışmaz; alıcı düz bir ad ya da alansa (`a`, `self.rng`)
                // tipi adın tanımından alınır (`let mut a: T`, `rng: T`). Çağrının tipi, gerçek
                // `SeedableRng::fork` için alıcınınkiyle aynıdır; başka bir fork olmadığını tanım kontrolü sağlar.
                let (recv_ty, call_ty) = match (recv_ty, call_ty) {
                    (Some(r), Some(c)) => (Some(r), Some(c)),
                    _ if fk.named => match ra
                        .hover_at(&f, &text, fk.recv.1 - 1)
                        .as_deref()
                        .and_then(name_type)
                    {
                        Some(t) => {
                            let base = t.strip_prefix("&mut ").unwrap_or(&t).trim().to_string();
                            let c = if fk.try_ {
                                format!("Result<{base}, _>")
                            } else {
                                base
                            };
                            (Some(t), Some(c))
                        }
                        None => (None, None),
                    },
                    _ => (None, None),
                };
                let Some(e) = recv_ty
                    .zip(call_ty)
                    .and_then(|(r, c)| fork_edit(&text, &fk, &r, &c))
                else {
                    // Tip yok (çoğunlukla makro içi): elle yapılacak değişikliği hazır yaz.
                    let r = &text[fk.recv.0..fk.recv.1];
                    let r = if fk.paren {
                        format!("({r})")
                    } else {
                        r.to_string()
                    };
                    let func = if fk.try_ { "try_from_rng" } else { "from_rng" };
                    fork_unknown += 1;
                    fork_kept.push(format!(
                        "{at} (tip bulunamadı; tip fork'u yeniden yazmadıysa: `{}` → `<TİP>::{func}(&mut {r})`)",
                        &text[fk.call.0..fk.call.1]
                    ));
                    continue;
                };
                // `<T>::` içindeki tip: genel parametreyse hangi gövdenin çalışacağı derlemede belli olur.
                let ty = e.2[1..e.2.find(">::").unwrap_or(1)].to_string();
                if ty == "Self" || generics.contains(&ty) {
                    fork_kept.push(format!(
                        "{at} (genel tip `{ty}`: bir tip fork'u yeniden yazmış olabilir)"
                    ));
                    continue;
                }
                // fork'un tanımı SeedableRng'nin varsayılan gövdesi değilse tip onu yeniden yazmıştır.
                match ra.definition(&f, &text, fk.method) {
                    Some((df, dat)) if fs::read_to_string(&df).is_ok_and(|t| is_default_fork(&t, dat)) => {
                        edits.push(e)
                    }
                    Some((df, _)) => fork_kept.push(format!(
                        "{at} (`{ty}` fork'u kendi gövdesiyle yazmış: {})",
                        df.display()
                    )),
                    None => fork_kept.push(format!(
                        "{at} (fork'un tanımı bulunamadı; {ty} fork'u yeniden yazmadıysa: `{}` → `{}`)",
                        &text[fk.call.0..fk.call.1],
                        e.2
                    )),
                }
            }
            if !edits.is_empty() {
                done.push((f, text, edits));
            }
        }
        let fork_tried: Vec<(PathBuf, Edit)> = done
            .iter()
            .flat_map(|(f, _, es)| {
                es.iter()
                    .filter(|e| e.2.contains("from_rng("))
                    .map(|e| (f.clone(), e.clone()))
            })
            .collect();
        // Yaz, derle; hatanın düştüğü satırdaki dönüşüm geri alınır, en çok üç tur.
        for _ in 0..3 {
            for (f, text, edits) in &done {
                fs::write(f, apply(text, edits)).unwrap();
            }
            let (errors, _, _) = cargo_check(&c.dir, &c.pkg, target);
            if errors.is_empty() {
                break;
            }
            let mut dropped = 0;
            for (f, text, edits) in &mut done {
                let new = apply(text, edits);
                let lines: HashSet<usize> = errors
                    .iter()
                    .filter(|(ef, _)| ef == f)
                    .map(|(_, l)| *l)
                    .collect();
                let before = edits.len();
                // Satır numarası yazılmış metne göre: her düzeltmenin yeni metindeki satırı.
                let mut shift: isize = 0;
                edits.retain(|(s, e, ty)| {
                    let at = (*s as isize + shift) as usize;
                    shift += ty.len() as isize - (*e - *s) as isize;
                    !lines.contains(&(new[..at].matches('\n').count() + 1))
                });
                dropped += before - edits.len();
            }
            if dropped == 0 {
                // Hata bir dönüşüme bağlanamadı: bu crate'te hepsinden vazgeç.
                for (_, _, edits) in &mut done {
                    edits.clear();
                }
            }
        }
        let (mut written, mut forked) = (0, 0);
        for (f, text, edits) in &done {
            fs::write(f, apply(text, edits)).unwrap();
            forked += edits.iter().filter(|e| e.2.contains("from_rng(")).count();
            written += edits.len();
        }
        written -= forked;
        // Derlenmediği için geri alınan fork düzeltmeleri.
        for (f, e) in &fork_tried {
            if !done.iter().any(|(df, _, es)| df == f && es.contains(e)) {
                let text = fs::read_to_string(f).unwrap_or_default();
                let line = text[..e.0.min(text.len())].matches('\n').count() + 1;
                fork_kept.push(format!(
                    "{}:{line} (`{}` derlenmedi, geri alındı)",
                    f.strip_prefix(root).unwrap_or(f).display(),
                    e.2
                ));
            }
        }
        for k in &fork_kept {
            report.push(format!(
                "`{}`: fork çevrilmedi, elle bakılmalı: {k}",
                c.name
            ));
        }
        if forked + fork_unknown > 0 {
            report.push(format!(
                "`{}`: {forked} fork/try_fork çağrısı from_rng'ye çevrildi{}",
                c.name,
                if fork_unknown > 0 {
                    format!(", {fork_unknown} tanesinin tipi bulunamadı")
                } else {
                    String::new()
                }
            ));
        }
        if written + unknown > 0 {
            report.push(format!(
                "`{}`: {written} işaretçi dönüşümünün tipi yazıldı{}",
                c.name,
                if unknown > 0 {
                    format!(", {unknown} tanesinin tipi bulunamadı")
                } else {
                    String::new()
                }
            ));
        }
    }
    report
}

fn apply(text: &str, edits: &[Edit]) -> String {
    let mut out = text.to_string();
    let mut sorted: Vec<_> = edits.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (s, e, ty) in sorted {
        out.replace_range(*s..*e, ty);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dönüşümleri_bulur() {
        let src = "fn f(a: &[u8]) { let p = a as *const _ as usize; let q = &mut 1 as *mut i32; }";
        let c = casts(src);
        assert_eq!(c.len(), 1);
        assert_eq!(&src[c[0].hole.0..c[0].hole.1], "_");
        assert_eq!(&src[c[0].expr.0..c[0].expr.1], "a as *const _");
    }

    #[test]
    fn fork_çağrıları() {
        let src = "fn f(a: &mut X, mut b: Y) { let c = a.fork(); let d = b.try_fork(); let e = (a).fork(); p.fork(1); }";
        let (fs, _) = forks(src);
        assert_eq!(fs.len(), 3);
        assert_eq!(&src[fs[0].method..fs[0].method + 4], "fork");
        let e0 = fork_edit(src, &fs[0], "&mut X", "X").unwrap();
        assert_eq!(e0.2, "<X>::from_rng(&mut *a)");
        assert_eq!(&src[e0.0..e0.1], "a.fork()");
        let e1 = fork_edit(src, &fs[1], "Y", "Result<Y, Infallible>").unwrap();
        assert_eq!(e1.2, "<Y>::try_from_rng(&mut b)");
        // Başka bir fork (örn. süreç çatallama): dönüş tipi alıcıyla aynı değil.
        assert!(fork_edit(src, &fs[0], "&mut X", "Pid").is_none());
        assert!(fork_edit(src, &fs[1], "Y", "Result<YY, E>").is_none());
        assert!(fork_edit(src, &fs[0], "&mut {unknown}", "{unknown}").is_none());
    }

    #[test]
    fn varsayılan_fork() {
        let src = "pub trait SeedableRng { fn fork(&mut self) -> Self { todo!() } }\nimpl SeedableRng for X { fn fork(&mut self) -> Self { X } }";
        assert!(is_default_fork(src, src.find("fork").unwrap()));
        assert!(!is_default_fork(src, src.rfind("fork").unwrap()));
        let (_, g) = forks("fn f<R: SeedableRng>(r: &mut R) -> R { r.fork() }");
        assert!(g.contains("R"));
        let src = r#"fn f() { println!("{} {}", a.fork().x, vec![b.try_fork()].len()); }"#;
        let (fs, _) = forks(src);
        let calls: Vec<_> = fs.iter().map(|f| &src[f.call.0..f.call.1]).collect();
        assert_eq!(calls, ["a.fork()", "b.try_fork()"]);
    }

    #[test]
    fn ad_tipi() {
        assert_eq!(
            name_type("let mut a: Xoshiro256PlusPlus").as_deref(),
            Some("Xoshiro256PlusPlus")
        );
        assert_eq!(
            name_type("forkdene::Ag\n\nrng: Xoshiro256PlusPlus").as_deref(),
            Some("Xoshiro256PlusPlus")
        );
        assert_eq!(name_type("r: &mut R").as_deref(), Some("&mut R"));
        assert_eq!(name_type("fn f(a: u8) -> X"), None);
    }

    #[test]
    fn hedef_tip() {
        assert_eq!(pointee("*const u8"), Some("u8"));
        assert_eq!(pointee("*mut Node<K, V>"), Some("Node<K, V>"));
        assert_eq!(pointee("*const [u8]"), Some("[u8]"));
        assert_eq!(pointee("*const _"), None);
        assert_eq!(pointee("*const {unknown}"), None);
        assert_eq!(pointee("*const impl Fn()"), None);
        assert_eq!(pointee("*const Foo<'_>"), None);
        assert_eq!(pointee("*const my_mod::Thing"), Some("my_mod::Thing"));
        assert_eq!(pointee("&u8"), None);
    }
}
