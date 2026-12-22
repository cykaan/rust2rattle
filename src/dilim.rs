//! Dilim ve `str` üzerinde Rattle'ın henüz desteklemediği iki kalıp.

use crate::{find_crates, is_shell, rust_files};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;

pub(crate) type Texts = Vec<(PathBuf, String)>;

pub(crate) fn crate_texts(dir: &Path, crate_dirs: &HashSet<PathBuf>) -> Texts {
    let mut files = Vec::new();
    rust_files(&dir.join("src"), crate_dirs, &mut files);
    files
        .iter()
        .filter(|f| !is_shell(&f.display().to_string()))
        .filter_map(|f| fs::read_to_string(f).ok().map(|t| (f.clone(), t)))
        .collect()
}

pub(crate) fn write_all(texts: &Texts) {
    for (f, t) in texts {
        fs::write(f, t).ok();
    }
}

/// Dosyadaki öğeler, satır içi modüllerin içindekiler dahil.
pub(crate) fn items_deep<'a>(items: &'a [syn::Item], out: &mut Vec<&'a syn::Item>) {
    for it in items {
        out.push(it);
        if let syn::Item::Mod(m) = it
            && let Some((_, inner)) = &m.content
        {
            items_deep(inner, out);
        }
    }
}

/// Trait adı → (hazır yöntem adı, kaynak metni). Aynı ad iki kez tanımlıysa hangisi olduğu bilinmez: alınmaz.
fn trait_defaults(texts: &Texts) -> HashMap<String, Vec<(String, String)>> {
    let mut m: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut seen = HashSet::new();
    let mut twice = vec![];
    for (_, t) in texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for it in items {
            let syn::Item::Trait(tr) = it else { continue };
            let name = tr.ident.to_string();
            if !seen.insert(name.clone()) {
                twice.push(name);
                continue;
            }
            // Parametreli trait'in gövdesi impl'de başka adlarla yazılmalı: kapsam dışı.
            if !tr.generics.params.is_empty() {
                continue;
            }
            let fns = tr.items.iter().filter_map(|i| {
                let syn::TraitItem::Fn(f) = i else { return None };
                f.default.as_ref()?;
                // `where Self: Sized` yöntem dilimde zaten yok; `async`/`impl Trait` döndüren Rattle'da `final`.
                let sig = quote::ToTokens::to_token_stream(&f.sig).to_string();
                // İmzada `Self::Output`: dilim impl'inde Rattle'da reddedilir (uyum denetimi de engel sayar).
                if sig.contains("Self : Sized") || sig.contains("Self ::") || f.sig.asyncness.is_some() || sig.contains("-> impl") {
                    return None;
                }
                Some((f.sig.ident.to_string(), t.get(f.span().byte_range())?.to_string()))
            });
            let fns: Vec<_> = fns.collect();
            if !fns.is_empty() {
                m.insert(name, fns);
            }
        }
    }
    for n in twice {
        m.remove(&n);
    }
    m
}

/// `impl TagSliceExt for [MaybeUninit<Tag>]` (hashbrown): trait'in hazır yöntemi (`fill_empty`) dilim ya da `str`
/// impl'inden çağrılınca Rattle "a trait's default in its impl for `str` or a slice" der. Hazır gövde impl'e aynen
/// yazılır (yalnız Rattle derlemesinde; anlam aynı).
fn with_defaults(
    text: &str,
    defaults: &HashMap<String, Vec<(String, String)>>,
    only: Option<&HashSet<String>>,
    used: &mut std::collections::BTreeSet<String>,
) -> Option<(String, usize)> {
    let ast = syn::parse_file(text).ok()?;
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut ins: Vec<(usize, String)> = vec![];
    let mut n = 0;
    for it in items {
        let syn::Item::Impl(im) = it else { continue };
        let unsized_self = match &*im.self_ty {
            syn::Type::Slice(_) => true,
            syn::Type::Path(p) => p.path.is_ident("str"),
            _ => false,
        };
        // İlişkili tipli dilim impl'i Rattle'da hiç yok (rand'in `IndexedRandom`'ı): onu kapatan kural ayrı.
        let has_type = im.items.iter().any(|i| matches!(i, syn::ImplItem::Type(_)));
        if !unsized_self || has_type || crate::uyum::off_in_rattle(&im.attrs) {
            continue;
        }
        let Some(name) = im.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string()) else {
            continue;
        };
        let Some(fns) = defaults.get(&name) else { continue };
        let have: HashSet<String> = im
            .items
            .iter()
            .filter_map(|i| if let syn::ImplItem::Fn(f) = i { Some(f.sig.ident.to_string()) } else { None })
            .collect();
        let mut s = String::new();
        for (f, body) in fns.iter().filter(|(f, _)| !have.contains(f)) {
            let key = format!("{name}::{f}");
            if only.is_some_and(|o| !o.contains(&key)) {
                continue;
            }
            used.insert(key);
            s.push_str(&format!(
                "\n    // rattle-tr: `{name}::{f}`'in hazır gövdesi; Rattle dilim/`str` impl'inde hazır yöntemi desteklemiyor (rust2rattle).\n    #[cfg(feature = \"rattle\")]\n    {body}\n"
            ));
            n += 1;
        }
        if !s.is_empty() {
            ins.push((im.brace_token.span.close().byte_range().start, s));
        }
    }
    ins.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut out = text.to_string();
    for (at, s) in ins {
        out.insert_str(at, &s);
    }
    (n > 0).then_some((out, n))
}

pub(crate) fn defaults_into_unsized_impls(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let before = crate_texts(&c.dir, &dirs);
        let defaults = trait_defaults(&before);
        if defaults.is_empty() {
            continue;
        }
        let apply = |only: Option<&HashSet<String>>| {
            write_all(&before);
            let mut used = Default::default();
            let mut n = 0;
            for (f, t) in &before {
                if let Some((nt, k)) = with_defaults(t, &defaults, only, &mut used) {
                    fs::write(f, nt).ok();
                    n += k;
                }
            }
            (n, used)
        };
        let (mut n, used) = apply(None);
        if n == 0 {
            continue;
        }
        let toml = c.dir.join("Cargo.toml");
        let manifest = fs::read_to_string(&toml).ok();
        crate::kapat::ensure_rattle_feature(&toml);
        let ok = || crate::sabit::checks_ok(root, &c.pkg);
        let total = used.len();
        let mut done = total;
        if !ok() {
            // Hepsi birden olmadı: tek tek (gövdesi trait'in modülündeki bir ada bağlı olan kalır).
            let good: HashSet<String> = if total <= 16 {
                used.into_iter().filter(|k| apply(Some(&HashSet::from([k.clone()]))).0 > 0 && ok()).collect()
            } else {
                HashSet::new()
            };
            done = good.len();
            n = apply(Some(&good)).0;
            if done > 0 && !ok() {
                done = 0;
            }
        }
        if done == 0 {
            write_all(&before);
            if let Some(m) = manifest {
                fs::write(&toml, m).ok();
            }
            out.push(format!("{}: hazır trait yöntemleri dilim/`str` impl'ine yazılamadı (derlenmedi), dokunulmadı", c.name));
            continue;
        }
        let rest = if done < total { format!("; {} yöntem derlenmedi, yazılmadı", total - done) } else { String::new() };
        out.push(format!("{}: {n} hazır trait yöntemi dilim/`str` impl'ine yazıldı (yalnız Rattle){rest}", c.name));
    }
    out
}

const DILIM_MOD: &str = r#"// rust2rattle: Rattle'ın `size_of_val`'i dilim almıyor (tip parametresi boyutsuz olamaz).
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_dilim {
    // Rust derlemesinde argümanın tam bir dilim olduğu denetlenir (`&Vec<T>` ya da `&&[T]` burada derlenmez).
    #[cfg(any(not(feature = "rattle"), r2r_rustc))]
    pub(crate) trait Dilim {}
    #[cfg(any(not(feature = "rattle"), r2r_rustc))]
    impl<T> Dilim for [T] {}
    #[cfg(any(not(feature = "rattle"), r2r_rustc))]
    #[inline]
    pub(crate) fn size_of_val<S: Dilim + ?Sized>(s: &S) -> usize { core::mem::size_of_val(s) }
    // Bellekteki bir dilimin boyu `isize::MAX`'ı aşamaz: çarpma taşmaz.
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    #[inline]
    pub(crate) fn size_of_val<T>(s: &[T]) -> usize { s.len().wrapping_mul(core::mem::size_of::<T>()) }
}
"#;

/// `size_of_val(..)` çağrılarının yol dahil başlangıç–bitişi (`(` hariç); yorum satırları sayılmaz.
fn size_of_val_calls(text: &str) -> Vec<(usize, usize)> {
    let mut v = vec![];
    let mut from = 0;
    while let Some(i) = text[from..].find("size_of_val(") {
        let s = from + i;
        let e = s + "size_of_val".len();
        from = e;
        let path = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let start = text[..s].rfind(|c| !path(c)).map_or(0, |p| p + text[p..].chars().next().map_or(1, char::len_utf8));
        let head = &text[start..s];
        // Yalnız çıplak ad ya da `mem::` yolu; `fn size_of_val(`, `.size_of_val(`, `my_size_of_val(` değil.
        if !(head.is_empty() || head == "mem::" || head.ends_with("::mem::"))
            || text[..start].trim_end().ends_with("fn")
            || text[..start].ends_with('.')
        {
            continue;
        }
        let line = text[..s].rfind('\n').map_or(0, |p| p + 1);
        if text[line..s].contains("//") {
            continue;
        }
        v.push((start, e));
    }
    v
}

/// Dilime uygulanan `size_of_val` (chacha20'nin `size_of_val(iv)`'si) → uzunluk × öğe boyu. Hangi çağrının dilim
/// aldığını Rust derleyicisi söyler: hepsi birden olmazsa tek tek denenir, derlenmeyen yer olduğu gibi kalır.
pub(crate) fn slice_size_of_val(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let before = crate_texts(&c.dir, &dirs);
        let calls: Vec<(usize, (usize, usize))> = before
            .iter()
            .enumerate()
            .flat_map(|(i, (_, t))| size_of_val_calls(t).into_iter().map(move |r| (i, r)))
            .collect();
        let lib = c.dir.join("src/lib.rs");
        let Some(li) = before.iter().position(|(f, _)| *f == lib) else { continue };
        // Araç ikinci kez çalıştırıldıysa eklenen modülün kendisi yeniden yazılmasın.
        if calls.is_empty() || before[li].1.contains("mod __r2r_dilim") {
            continue;
        }
        let toml = c.dir.join("Cargo.toml");
        let manifest = fs::read_to_string(&toml).ok();
        crate::kapat::ensure_rattle_feature(&toml);
        crate::sistem::ensure_check_cfg(&toml);
        let try_with = |chosen: &[usize]| {
            let mut texts = before.clone();
            for &k in chosen.iter().rev() {
                let (i, (s, e)) = calls[k];
                texts[i].1.replace_range(s..e, "crate::__r2r_dilim::size_of_val");
            }
            let at = crate::kuresel::header_end(&texts[li].1);
            texts[li].1.insert_str(at, DILIM_MOD);
            write_all(&texts);
            crate::sabit::checks_ok(root, &c.pkg)
        };
        let all: Vec<usize> = (0..calls.len()).collect();
        let mut good = vec![];
        if try_with(&all) {
            good = all;
        } else if calls.len() <= 12 {
            good = all.into_iter().filter(|k| try_with(&[*k])).collect();
            if !good.is_empty() && !try_with(&good) {
                good.clear();
            }
        }
        if good.is_empty() {
            write_all(&before);
            if let Some(m) = manifest {
                fs::write(&toml, m).ok();
            }
            continue;
        }
        out.push(format!("{}: dilime uygulanan {} `size_of_val` Rattle'da uzunluk × öğe boyu", c.name, good.len()));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn hazir_govde_dilim_implinde() {
        let t = "trait T {\n    fn a(&mut self);\n    #[inline]\n    fn b(&mut self) { self.a() }\n}\nimpl T for [u8] {\n    fn a(&mut self) {}\n}\nimpl T for u8 {\n    fn a(&mut self) {}\n}\n";
        let d = super::trait_defaults(&vec![("x.rs".into(), t.to_string())]);
        let (o, n) = super::with_defaults(t, &d, None, &mut Default::default()).unwrap();
        assert_eq!(n, 1);
        assert_eq!(o.matches("fn b(&mut self) { self.a() }").count(), 2);
        assert!(o.find("impl T for u8").unwrap() > o.rfind("fn b(").unwrap());
        syn::parse_file(&o).unwrap();
        // ikinci çalıştırmada değişmez
        assert!(super::with_defaults(&o, &d, None, &mut Default::default()).is_none());
    }

    #[test]
    fn size_of_val_yerleri() {
        let t = "use core::mem::size_of_val;\n// size_of_val(x)\nfn size_of_val(a: u8) {}\nlet a = core::mem::size_of_val(b) + size_of_val(c) + my_size_of_val(d) + e.size_of_val(f) + Y::size_of_val(g);";
        let v: Vec<&str> = super::size_of_val_calls(t).into_iter().map(|(s, e)| &t[s..e]).collect();
        assert_eq!(v, ["core::mem::size_of_val", "size_of_val"]);
    }
}
