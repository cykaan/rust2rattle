//! Kanıtlı hedefte hiç çağrılmayan iç kod (aho-corasick'in vektörlü araması: Rattle'da kurulmaz, kodu yine de kanıt ister).
//! Neyin ölü olduğunu rustc'nin kendi `dead_code` denetimi söyler; hem kütüphanede hem iç testlerde ölü olan kapanır.
//! Rust'ta ve kanıtsız Rattle derlemesinde hiçbir şey değişmez.
//!
//! Yanında, aynı kodda ham göstericiyi canlı tutan bir kalıp: `unsafe { is_equal_raw(x.as_ptr(), y.as_ptr(), x.len()) }`
//! kanıtlı hedefte dilim karşılaştırmasıdır.

use super::*;
use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, raw_equality);
    out.extend(each_crate(root, |before, li, attempt| {
        let dir = before[li].0.parent()?.parent()?.to_path_buf();
        if !before.iter().any(|(_, t)| t.contains("unsafe")) {
            return None;
        }
        // Yalnız kanıtlı hedefte ölü olan aranır; özellik iş çıkmazsa geri alınır.
        let toml = dir.join("Cargo.toml");
        let manifest = fs::read_to_string(&toml).ok()?;
        proof_feature(before, li)?;
        let pkg = manifest.parse::<toml::Table>().ok()?.get("package")?.get("name")?.as_str()?.to_string();
        let found = dead(root, &pkg, &dir).and_then(|d| close(before, &d));
        let Some((texts, n)) = found else {
            fs::write(&toml, manifest).ok();
            return None;
        };
        if !attempt(&texts) {
            return Some(Err("kanıtlı hedefte kullanılmayan iç kod kapatılamadı"));
        }
        Some(Ok(format!("kanıtlı hedefte hiç kullanılmayan {n} iç öğe orada kapalı")))
    }));
    out
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

type Places = HashSet<(PathBuf, usize)>;

/// rustc'nin iki derlemede de (kütüphane, iç testler) kullanılmıyor dediği adların yerleri.
fn dead(root: &Path, pkg: &str, dir: &Path) -> Option<Places> {
    let once = |extra: &[&str]| {
        let mut args = vec!["check", "-q", "--message-format=json", "--lib"];
        args.extend(extra);
        let spec = pkg_spec(root, pkg);
        args.extend(["-p", &spec]);
        let features = port::proof_args(dir);
        args.extend(features.iter().map(String::as_str));
        let out = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(args)
            // Var olan bayraklar (`r2r_rustc`) kalır: Rattle'a özgü çağrılar rustc'de o işaretle derlenir.
            .env("RUSTFLAGS", format!("{} --force-warn dead_code", std::env::var("RUSTFLAGS").unwrap_or_default()))
            .current_dir(root)
            .output()
            .ok()?;
        out.status.success().then(|| places(&String::from_utf8_lossy(&out.stdout), root, dir))
    };
    let lib = once(&[])?;
    if lib.is_empty() {
        return None;
    }
    // Testleri derlenmiyorsa kanıtlanacak testi de yoktur.
    Some(match once(&["--profile", "test"]) {
        Some(tests) => lib.intersection(&tests).cloned().collect(),
        None => lib,
    })
}

fn places(json: &str, root: &Path, dir: &Path) -> Places {
    let mut out = Places::new();
    let own = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    for l in json.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else { continue };
        let m = &v["message"];
        if m["code"]["code"] != "dead_code" {
            continue;
        }
        for s in m["spans"].as_array().into_iter().flatten().filter(|s| s["is_primary"] == true) {
            let (Some(f), Some(line)) = (s["file_name"].as_str(), s["line_start"].as_u64()) else { continue };
            // Çalışma alanında yol köke, tek crate'te crate'e göredir.
            if let Some(f) = [root.join(f), dir.join(f)].iter().find_map(|f| fs::canonicalize(f).ok()).filter(|f| f.starts_with(&own)) {
                out.insert((f, line as usize));
            }
        }
    }
    out
}

fn line(i: &syn::Ident) -> usize {
    i.span().start().line
}

fn head(t: &syn::Type) -> Option<String> {
    let syn::Type::Path(p) = t else { return None };
    Some(p.path.segments.last()?.ident.to_string())
}

/// Ölü işlevler, yöntemler ve ölü türlerin impl'leri. Hiçbirinde `unsafe` yoksa kapatmanın kanıta yararı da yoktur.
fn close(before: &Texts, dead: &Places) -> Option<(Texts, usize)> {
    let mut texts = before.clone();
    let (mut n, mut raw) = (0, false);
    // Ölü trait yöntemleri: bildirimiyle birlikte her impl'de kapanır.
    let mut methods: HashSet<(String, String)> = HashSet::new();
    let parsed: Vec<Option<(syn::File, HashSet<usize>)>> = before
        .iter()
        .map(|(f, t)| {
            let real = fs::canonicalize(f).ok()?;
            let lines = dead.iter().filter(|(d, _)| *d == real).map(|(_, l)| *l).collect();
            Some((syn::parse_file(t).ok()?, lines))
        })
        .collect();
    for (ast, lines) in parsed.iter().flatten() {
        each_item(&ast.items, &mut |i| {
            if let syn::Item::Trait(t) = i
                && !lines.contains(&line(&t.ident))
            {
                for f in t.items.iter().filter_map(|x| if let syn::TraitItem::Fn(f) = x { Some(f) } else { None }) {
                    if lines.contains(&line(&f.sig.ident)) {
                        methods.insert((t.ident.to_string(), f.sig.ident.to_string()));
                    }
                }
            }
        });
    }
    for ((_, text), p) in texts.iter_mut().zip(&parsed) {
        let Some((ast, lines)) = p else { continue };
        let mut types = HashSet::new();
        each_item(&ast.items, &mut |i| {
            let id = match i {
                syn::Item::Struct(x) => &x.ident,
                syn::Item::Enum(x) => &x.ident,
                syn::Item::Trait(x) => &x.ident,
                _ => return,
            };
            if lines.contains(&line(id)) {
                types.insert(id.to_string());
            }
        });
        let mut gone = HashSet::new();
        each_item(&ast.items, &mut |i| {
            if let syn::Item::Fn(f) = i
                && lines.contains(&line(&f.sig.ident))
            {
                gone.insert(f.sig.ident.to_string());
            }
        });
        let mut edits: Vec<Edit> = vec![];
        let mut gate = |attrs: &[syn::Attribute], span: proc_macro2::Span, body: String| {
            let at = start_of(attrs, span);
            edits.push((at..at, format!("{}\n", off())));
            raw |= body.split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == "unsafe");
        };
        each_item(&ast.items, &mut |i| match i {
            syn::Item::Fn(f) if lines.contains(&line(&f.sig.ident)) => gate(&f.attrs, f.span(), toks(f)),
            // Ölü işlevin Rattle ikizi: rustc onu görmez, adı aynıdır.
            syn::Item::Fn(f) if gone.contains(&f.sig.ident.to_string()) && f.attrs.iter().any(|a| toks(a).contains("r2r_rustc")) => gate(&f.attrs, f.span(), toks(f)),
            syn::Item::Trait(t) => {
                for x in &t.items {
                    if let syn::TraitItem::Fn(f) = x
                        && methods.contains(&(t.ident.to_string(), f.sig.ident.to_string()))
                    {
                        gate(&f.attrs, f.span(), toks(f));
                    }
                }
            }
            syn::Item::Impl(im) => {
                let of = im.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string());
                if head(&im.self_ty).is_some_and(|t| types.contains(&t)) || of.as_ref().is_some_and(|t| types.contains(t)) {
                    gate(&im.attrs, im.span(), toks(im));
                    return;
                }
                for x in &im.items {
                    let syn::ImplItem::Fn(f) = x else { continue };
                    let name = f.sig.ident.to_string();
                    if lines.contains(&line(&f.sig.ident)) || of.as_ref().is_some_and(|t| methods.contains(&(t.clone(), name))) {
                        gate(&f.attrs, f.span(), toks(f));
                    }
                }
            }
            _ => {}
        });
        n += edits.len();
        *text = apply(text, edits);
    }
    raw.then_some((texts, n))
}

/// Aracın kendi modülleri (`__r2r_..`) dışında bütün öğeler, satır içi modüllerdekiler de.
fn each_item<'a>(items: &'a [syn::Item], f: &mut dyn FnMut(&'a syn::Item)) {
    for i in items {
        if let syn::Item::Mod(m) = i {
            if let Some((_, inner)) = &m.content
                // `__r2r_bakis`'in tek işlevi hamdır ve her derlemede aynı yerden çağrılır; öbürlerinin yalnız Rattle'da kullanılanı olur.
                && (!m.ident.to_string().starts_with("__r2r") || m.ident == "__r2r_bakis")
            {
                each_item(inner, f);
            }
            continue;
        }
        f(i);
    }
}

// ---------------------------------------------------------------- ham bayt eşitliği

fn raw_equality(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let edits = equality_edits(t);
        n += edits.len();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("ham bayt karşılaştırması kanıtlı hedefte dilimle yazılamadı"));
    }
    Some(Ok(format!("{n} ham bayt karşılaştırması kanıtlı hedefte dilimle")))
}

/// Bilinen gövde: dörder bayt okuyan karşılaştırma (aho-corasick, memchr). Çağrısı aynı uzunlukta iki dilimdir.
fn equality_edits(text: &str) -> Vec<Edit> {
    if !text.contains(".as_ptr(), ") || !text.contains("read_unaligned()") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let known = "letxend=x.add(n.wrapping_sub(4));letyend=y.add(n.wrapping_sub(4));whilex<xend{letvx=x.cast::<u32>().read_unaligned();\
                 letvy=y.cast::<u32>().read_unaligned();ifvx!=vy{returnfalse;}x=x.add(4);y=y.add(4);}\
                 letvx=xend.cast::<u32>().read_unaligned();letvy=yend.cast::<u32>().read_unaligned();vx==vy}";
    let names: Vec<String> = ast
        .items
        .iter()
        .filter_map(|i| if let syn::Item::Fn(f) = i { Some(f) } else { None })
        .filter(|f| f.sig.unsafety.is_some() && toks(&f.block).replace(' ', "").ends_with(known))
        .map(|f| f.sig.ident.to_string())
        .collect();
    struct V<'t>(&'t str, Vec<String>, Vec<Edit>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_expr_unsafe(&mut self, u: &'a syn::ExprUnsafe) {
            if let [syn::Stmt::Expr(syn::Expr::Call(c), None)] = &u.block.stmts[..]
                && self.1.contains(&toks(&c.func))
                && let [a, b, n] = &c.args.iter().map(|x| toks(x).replace(' ', "")).collect::<Vec<_>>()[..]
                && let (Some(a), Some(b), Some(l)) = (a.strip_suffix(".as_ptr()"), b.strip_suffix(".as_ptr()"), n.strip_suffix(".len()"))
                && (l == a || l == b)
                && [a, b].iter().all(|x| x.chars().all(|c| c.is_alphanumeric() || c == '_'))
            {
                let r = u.span().byte_range();
                let old = &self.0[r.clone()];
                self.2.push((r, format!("{{ #[cfg(not(feature = \"{PROOF_FEATURE}\"))] {{ {old} }} #[cfg(feature = \"{PROOF_FEATURE}\")] {{ {a}[..{n}] == {b}[..{n}] }} }}")));
            }
            visit::visit_expr_unsafe(self, u);
        }
    }
    let mut v = V(text, names, vec![]);
    v.visit_file(&ast);
    v.2
}

/// `trait X: Iterator { fn f(self) where Self: Sized + ExactSizeIterator }`: `Self: Iterator`'a iki yoldan varılır, Rattle'ın
/// kanıtı hangisini alacağını bilemez. Trait açıkça da yazılır; Rust'ta anlamı değişmez.
pub(crate) fn two_ways(text: &str) -> Vec<Edit> {
    if !text.contains("ExactSizeIterator") && !text.contains("DoubleEndedIterator") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out = vec![];
    let last = |b: &syn::TypeParamBound| if let syn::TypeParamBound::Trait(t) = b { t.path.segments.last().map(|s| s.ident.to_string()) } else { None };
    each_item(&ast.items, &mut |i| {
        let syn::Item::Trait(t) = i else { return };
        let Some(base) = t.supertraits.iter().find(|b| last(b).as_deref() == Some("Iterator")) else { return };
        for f in t.items.iter().filter_map(|x| if let syn::TraitItem::Fn(f) = x { Some(f) } else { None }) {
            for p in f.sig.generics.where_clause.iter().flat_map(|w| &w.predicates) {
                let syn::WherePredicate::Type(p) = p else { continue };
                let names: Vec<_> = p.bounds.iter().filter_map(last).collect();
                if toks(&p.bounded_ty) == "Self"
                    && names.iter().any(|n| n == "ExactSizeIterator" || n == "DoubleEndedIterator")
                    && !names.iter().any(|n| n == "Iterator")
                    && let Some(first) = p.bounds.first()
                {
                    let at = first.span().byte_range().start;
                    out.push((at..at, format!("{} + ", &text[base.span().byte_range()])));
                }
            }
        }
    });
    out
}

/// `trait R { fn a(&mut self, c: &C<'_>); fn b(&mut self) -> .. { None } }`, `impl<F, T> R for F where F: FnMut(&C<'_>) -> T` (regex):
/// hazır yöntem `F` için çağrılırken gereken ömür sınırı trait'te yok, kanıt üretilmiyor. Hazır gövde impl'e olduğu gibi
/// yazılır; Rust'ta anlamı değişmez.
pub(crate) fn closure_defaults(text: &str) -> Vec<Edit> {
    if !text.contains(": Fn") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut traits = HashMap::new();
    each_item(&ast.items, &mut |i| {
        if let syn::Item::Trait(t) = i {
            traits.insert(t.ident.to_string(), t);
        }
    });
    let mut out = vec![];
    each_item(&ast.items, &mut |i| {
        let syn::Item::Impl(im) = i else { return };
        let Some(t) = im.trait_.as_ref().and_then(|(_, p, _)| p.get_ident()).and_then(|p| traits.get(&p.to_string())) else { return };
        let of = toks(&im.self_ty);
        // Yalnız parametrenin kendisine, o da başvuru alan bir kapanışsa.
        let closure = im.generics.type_params().any(|p| p.ident == of)
            && im.generics.where_clause.iter().flat_map(|w| &w.predicates).any(|w| {
                let syn::WherePredicate::Type(w) = w else { return false };
                let b = toks(&w.bounds);
                toks(&w.bounded_ty) == of && b.starts_with("Fn") && b.contains("(&")
            });
        if !closure {
            return;
        }
        let have: Vec<String> = im.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f.sig.ident.to_string()) } else { None }).collect();
        let mut new = String::new();
        for f in t.items.iter().filter_map(|x| if let syn::TraitItem::Fn(f) = x { Some(f) } else { None }) {
            let Some(body) = &f.default else { continue };
            if have.contains(&f.sig.ident.to_string()) {
                continue;
            }
            for a in f.attrs.iter().filter(|a| !a.path().is_ident("doc")) {
                new += &format!("\n    {}", &text[a.span().byte_range()]);
            }
            new += &format!("\n    {} {}\n", &text[f.sig.span().byte_range()], &text[body.span().byte_range()]);
        }
        if !new.is_empty() {
            let end = im.brace_token.span.close().byte_range().start;
            out.push((end..end, new));
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dead_code_closes_with_its_impls() {
        let dir = std::env::temp_dir().join(format!("r2r_olu_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.rs");
        let src = "trait P {\n    unsafe fn far(self);\n    fn near(self);\n}\nimpl P for u8 {\n    unsafe fn far(self) {}\n    fn near(self) {}\n}\nstruct S;\nimpl Clone for S { fn clone(&self) -> S { S } }\nfn used() {}\nfn gone() {}\n";
        fs::write(&f, src).unwrap();
        let real = fs::canonicalize(&f).unwrap();
        let at = |l: &[usize]| l.iter().map(|l| (real.clone(), *l)).collect::<Places>();
        let (t, n) = close(&vec![(f.clone(), src.to_string())], &at(&[2, 9, 12])).unwrap();
        assert_eq!((n, t[0].1.matches("cfg(not").count()), (4, 4), "{}", t[0].1);
        assert!(!t[0].1.contains(&format!("{}\nfn used", off())) && t[0].1.contains(&format!("{}\nimpl Clone for S", off())));
        // Ölü kodda `unsafe` yoksa dokunulmaz.
        assert!(close(&vec![(f, src.to_string())], &at(&[12])).is_none());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn iterator_is_named_when_two_bounds_lead_to_it() {
        let t = "trait X: Iterator { fn f(self) where Self: Sized + ExactSizeIterator; fn g(self) where Self: Sized; }";
        assert_eq!(apply(t, two_ways(t)), t.replacen("Self: Sized +", "Self: Iterator + Sized +", 1));
        assert!(two_ways(&apply(t, two_ways(t))).is_empty());
    }

    #[test]
    fn closures_get_the_default_methods() {
        let t = "trait R { fn a(&mut self, c: &C<'_>);\n    /// Belge.\n    fn b<'r>(&'r mut self) -> Option<&'r u8> { None } }\nimpl<F, T> R for F where F: FnMut(&C<'_>) -> T { fn a(&mut self, c: &C<'_>) {} }\nimpl R for u8 { fn a(&mut self, c: &C<'_>) {} }";
        let new = apply(t, closure_defaults(t));
        assert!(new.matches("fn b<'r>(&'r mut self) -> Option<&'r u8> { None }").count() == 2 && new.matches("Belge").count() == 1, "{new}");
        assert!(closure_defaults(&new).is_empty());
    }

    #[test]
    fn raw_equality_compares_slices() {
        let t = "fn p(h: &[u8], x: &[u8]) -> bool { unsafe { eq(h.as_ptr(), x.as_ptr(), x.len()) } }\nunsafe fn eq(mut x: *const u8, mut y: *const u8, n: usize) -> bool { let xend = x.add(n.wrapping_sub(4)); let yend = y.add(n.wrapping_sub(4)); while x < xend { let vx = x.cast::<u32>().read_unaligned(); let vy = y.cast::<u32>().read_unaligned(); if vx != vy { return false; } x = x.add(4); y = y.add(4); } let vx = xend.cast::<u32>().read_unaligned(); let vy = yend.cast::<u32>().read_unaligned(); vx == vy }";
        let e = equality_edits(t);
        assert!(e.len() == 1 && e[0].1.contains("h[..x.len()] == x[..x.len()]"), "{e:?}");
        assert!(equality_edits(&t.replace("vx != vy", "vx > vy")).is_empty());
    }
}
