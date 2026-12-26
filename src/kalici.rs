//! `'static` ömürlü değer isteyen iki std çağrısı: `Box::leak` (`dyn` kutusunda) ve `Location::caller`.

use crate::dilim::{Texts, crate_texts, write_all};
use crate::find_crates;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// `yol(` çağrılarının yol dahil başlangıç–bitişi (`(` hariç). `tam`: yalnız çıplak `yol` (önünde `x::` yok).
fn calls(text: &str, path: &str, bare: bool) -> Vec<(usize, usize)> {
    let pat = format!("{path}(");
    let mut v = vec![];
    let mut from = 0;
    while let Some(i) = text[from..].find(&pat) {
        let s = from + i;
        let e = s + path.len();
        from = e;
        let in_path = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let start = text[..s].rfind(|c| !in_path(c)).map_or(0, |p| p + text[p..].chars().next().map_or(1, char::len_utf8));
        let head = &text[start..s];
        if !(head.is_empty() || !bare && head.ends_with("::")) {
            continue;
        }
        let line = text[..s].rfind('\n').map_or(0, |p| p + 1);
        if text[line..s].contains("//") || text[..start].trim_end().ends_with("fn") {
            continue;
        }
        v.push((start, e));
    }
    v
}

/// Seçilen çağrıları `new` ile değiştirip `lib.rs`'in başına `head` ekler.
fn rewrite(before: &Texts, li: usize, at: &[(usize, (usize, usize))], new: &str, head: &str) {
    let mut texts = before.clone();
    for &(i, (s, e)) in at.iter().rev() {
        texts[i].1.replace_range(s..e, new);
    }
    let h = crate::kuresel::header_end(&texts[li].1);
    texts[li].1.insert_str(h, head);
    write_all(&texts);
}

fn all_calls(texts: &Texts, path: &str, bare: bool) -> Vec<(usize, (usize, usize))> {
    texts.iter().enumerate().flat_map(|(i, (_, t))| calls(t, path, bare).into_iter().map(move |r| (i, r))).collect()
}

pub(crate) const RUST: &str = "#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]";
pub(crate) const RATTLE: &str = "#[cfg(all(feature = \"rattle\", not(r2r_rustc)))]";
/// `dyn` kutusunun kendisi kutulanıp bırakılır; içindeki değere ulaşan `&'static mut dyn ..` aynı.
const LEAK: &str = "($e:expr) => { &mut **Box::leak(Box::new($e)) };";

fn leak_macro(arms: &[(&str, &str)]) -> String {
    let mut s = String::from("// rust2rattle: Rattle'da `Box::leak` yalnız boyutu bilinen tipte var; `dyn` kutusu bir kez daha kutulanır.\n");
    for (cfg, arm) in arms {
        s.push_str(&format!("{cfg}\n#[allow(unused_macros)]\nmacro_rules! __r2r_leak {{ {arm} }}\n"));
    }
    s
}

const LOCATION_MOD: &str = r#"// rust2rattle: Rattle'ın `Location::caller()`'ı değer döndürür; `&'static` isteyen kod için her yer bir kez saklanır.
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_yer {
    #[cfg(any(not(feature = "rattle"), r2r_rustc))]
    #[inline]
    #[track_caller]
    pub(crate) fn caller() -> &'static ::core::panic::Location<'static> { ::core::panic::Location::caller() }

    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    use ::__r2r_std::{boxed::Box, collections::BTreeMap, panic::Location, string::{String, ToString}, sync::Mutex};
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    #[derive(Clone, Copy)]
    struct Yer(&'static Location<'static>); // çıplak yazınca Rattle bu küreselin kanıtını yanlış kuruyor
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    static YERLER: Mutex<Option<BTreeMap<String, Yer>>> = Mutex::new(None);
    // Tablo, kaynaktaki çağrı yeri sayısı kadar büyür; her çağrıda bellek ayrılıp bırakılmaz.
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    #[track_caller]
    pub(crate) fn caller() -> &'static Location<'static> {
        let yer = Location::caller();
        let ad = yer.to_string();
        let mut kilit = match YERLER.lock() {
            Ok(k) => k,
            Err(e) => e.into_inner(),
        };
        let mut yerler = kilit.take().unwrap_or_default();
        let bulunan = yerler.get(&ad).copied();
        let sonuc = match bulunan {
            Some(Yer(y)) => y,
            None => {
                let y: &'static Location<'static> = Box::leak(Box::new(yer));
                yerler.insert(ad, Yer(y));
                y
            }
        };
        *kilit = Some(yerler);
        sonuc
    }
}
"#;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let lib = c.dir.join("src/lib.rs");
        let toml = c.dir.join("Cargo.toml");
        let ok = || crate::sabit::checks_ok(root, &c.pkg);
        // İki kural da eklediği başlıkla tanınır: ikinci çalıştırmada kendi çıktısına dokunmaz.
        for leak in [true, false] {
            let before = crate_texts(&c.dir, &dirs);
            let Some(li) = before.iter().position(|(f, _)| *f == lib) else { continue };
            let (path, mark) = if leak { ("Box::leak", "__r2r_leak") } else { ("Location::caller", "mod __r2r_yer") };
            if before[li].1.contains(mark) {
                continue;
            }
            let at = all_calls(&before, path, leak);
            // Bırakılan kutu `Box::from_raw` ile geri alınıyorsa (anyhow) dıştaki ikinci kutu her seferinde sızar: dokunma.
            let taken_back = leak && before.iter().any(|(_, t)| t.contains("Box::from_raw"));
            if at.is_empty() || taken_back || leak && at.len() > 12 {
                continue;
            }
            let manifest = fs::read_to_string(&toml).ok();
            crate::kapat::ensure_rattle_feature(&toml);
            crate::sistem::ensure_check_cfg(&toml);
            let done = if leak {
                // Boyutu bilinen kutu (`Box<T>`) Rattle'da zaten çalışır. Hangisi öyle, Rust derleyicisi söyler.
                let sized = leak_macro(&[("", "($e:expr) => {{ fn boyutlu<T>(b: Box<T>) -> Box<T> { b } Box::leak(boyutlu($e)) }};")]);
                let dynamic: Vec<_> = at
                    .into_iter()
                    .filter(|x| {
                        rewrite(&before, li, &[*x], "__r2r_leak!", &sized);
                        !ok()
                    })
                    .collect();
                // Rattle biçimi önce Rust'ta denenir (tip ve ömür), sonra yalnız Rattle'a bırakılır.
                !dynamic.is_empty()
                    && {
                        rewrite(&before, li, &dynamic, "__r2r_leak!", &leak_macro(&[("", LEAK)]));
                        ok() && {
                            let arms = [(RUST, "($e:expr) => { Box::leak($e) };"), (RATTLE, LEAK)];
                            rewrite(&before, li, &dynamic, "__r2r_leak!", &leak_macro(&arms));
                            ok()
                        }
                    }
                    && {
                        out.push(format!("{}: `dyn` kutusuna uygulanan {} `Box::leak` Rattle'da çift kutuyla", c.name, dynamic.len()));
                        true
                    }
            } else {
                rewrite(&before, li, &at, "crate::__r2r_yer::caller", LOCATION_MOD);
                crate::kuresel::ensure_std_for_rattle(&lib);
                ok() && {
                    out.push(format!("{}: {} `Location::caller()` Rattle'da saklanan `&'static` yer döndürür", c.name, at.len()));
                    true
                }
            };
            if !done {
                write_all(&before);
                if let Some(m) = manifest {
                    fs::write(&toml, m).ok();
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn cagri_yerleri() {
        let t = "// Location::caller()\nlet a = Location::caller(); std::panic::Location::caller(); MyLocation::caller();";
        let v: Vec<&str> = super::calls(t, "Location::caller", false).into_iter().map(|(s, e)| &t[s..e]).collect();
        assert_eq!(v, ["Location::caller", "std::panic::Location::caller"]);
        let t = "Box::leak(x); alloc::boxed::Box::leak(y); MyBox::leak(z)";
        assert_eq!(super::calls(t, "Box::leak", true), [(0, 9)]);
    }

    /// Rattle'a yazılan `caller()`'ın kendisi, Rust'ta (orada `Location::caller()` başvuru: `*` ile değere iner).
    #[test]
    fn yer_tablosu_ayni_basvuruyu_verir() {
        let i = super::LOCATION_MOD.find("#[derive(Clone, Copy)]").unwrap();
        let body = super::LOCATION_MOD[i..].trim_end().trim_end_matches('}').replace(super::RATTLE, "").replace("let yer = Location::caller()", "let yer = *Location::caller()");
        let src = format!(
            "use std::{{collections::BTreeMap, panic::Location, sync::Mutex}};\n{body}\n\
             #[track_caller] fn loc() -> &'static Location<'static> {{ caller() }}\n\
             trait T {{ fn f(&self) -> u8; }} impl T for u8 {{ fn f(&self) -> u8 {{ *self }} }}\n\
             macro_rules! leak {{ {} }}\n\
             fn main() {{ let mut v = vec![]; for _ in 0..3 {{ v.push(loc()); }} let b = loc();\n\
             assert!(std::ptr::eq(v[0], v[2]) && !std::ptr::eq(v[0], b)); assert_eq!(b.line(), line!() - 1);\n\
             assert_eq!(v[0].file(), file!()); let d: Box<dyn T> = Box::new(7u8); let s: &'static dyn T = leak!(d); assert_eq!(s.f(), 7); }}",
            super::LEAK
        );
        let d = std::env::temp_dir().join(format!("r2r-yer-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.rs"), src).unwrap();
        let run = |c: &mut std::process::Command| {
            let o = c.current_dir(&d).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        run(std::process::Command::new("rustc").args(["--edition", "2021", "-A", "warnings", "a.rs", "-o", "a"]));
        run(&mut std::process::Command::new(d.join("a")));
        std::fs::remove_dir_all(&d).ok();
    }
}
