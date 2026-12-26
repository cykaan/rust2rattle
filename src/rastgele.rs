//! Rastgele sayı kütüphanelerinin ham kodu, kanıtlı hedefte güvenli eşiyle:
//! - getrandom: baytlar, std'nin denetimli sistem çağrısıyla doğrudan verilen dilime yazılır;
//! - rand'ın sayı dizisi doldurması: aynı baytlar tek seferde bir `Vec`'e alınır, sayılar ondan okunur (üretecin
//!   tükettiği bayt sayısı ve sırası aynıdır);
//! - `Rc<UnsafeCell<T>>`'de tutulan üreteç: `RefCell`.
//!
//! Öbür hedeflerde kod değişmez.

use crate::dilim::Texts;
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use syn::spanned::Spanned;

type Find = fn(&str) -> Vec<Edit>;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let rules: [(Find, &str); 6] = [
        (system_edits, "işletim sisteminden gelen baytlar kanıtlı hedefte std'nin denetimli çağrısıyla (`fill_uninit` orada kapalı)"),
        (nonzero_edits, "takma adlı `NonZero`'nun `new_unchecked`'i kanıtlı hedefte denetimli"),
        (fill_edits, "sayı dizisi kanıtlı hedefte ayrı bir bayt dizisinden doldurulur"),
        (error_edits, "`type Error: Error` kanıtlı hedefte `Debug + Display`: `Error = Infallible` bağlı üst trait'te kanıtı üretilmiyor"),
        (seed_edits, "karma tohumu kanıtlı hedefte yığın adresinden değil std'nin `RandomState`'inden, küresel tohum `OnceLock`'ta"),
        (cell_edits, "`Rc<UnsafeCell<..>>` kanıtlı hedefte `RefCell`"),
    ];
    let mut out = vec![];
    for (find, what) in rules {
        out.extend(each_crate(root, |before: &Texts, li, attempt| {
            let mut texts = before.clone();
            let mut hit = false;
            for (_, t) in &mut texts {
                let edits = find(t);
                hit |= !edits.is_empty();
                *t = apply(t, edits);
            }
            if !hit {
                return None;
            }
            proof_feature(before, li)?;
            // Denetimli çağrı dolu bir dilim ister; bunu Rattle'ın hazır taktiği gösterir, sorulması için bu satır gerekir.
            let ready = texts.iter().any(|(_, t)| t.contains("::os::linux::getrandom(rest, 0)")).then(|| before[li].0.parent()?.parent().map(|d| d.join("proofs"))).flatten();
            let ok = attempt(&texts);
            if let Some(d) = ready.filter(|d| ok && !d.exists()) {
                fs::create_dir_all(&d).ok()?;
                fs::write(d.join("Lib.antt"), "pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n").ok()?;
            }
            Some(if ok { Ok(what.to_string()) } else { Err(what) })
        }));
    }
    out
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

/// getrandom'un kökü: `fill`, `fill_uninit`. Altlarındaki ham kod böylece ölür, onu `olu` kapatır.
fn system_edits(text: &str) -> Vec<Edit> {
    // Köke dönen iki yardımcı (`util.rs`): arka uçlar adlarını dışa açtığı için yerlerinde kalır, gövdeleri değişir.
    if text.contains("crate::fill_uninit(dst)?;") && !text.contains(PROOF_FEATURE) {
        let Ok(ast) = syn::parse_file(text) else { return vec![] };
        let mut out = vec![];
        for f in ast.items.iter().filter_map(|i| if let syn::Item::Fn(f) = i { Some(f) } else { None }) {
            let ty = match f.sig.ident.to_string().as_str() {
                "inner_u32" => "u32",
                "inner_u64" => "u64",
                _ => continue,
            };
            let at = start_of(&f.attrs, f.span());
            out.push((
                at..at,
                format!(
                    "{}\npub fn inner_{ty}() -> Result<{ty}, Error> {{\n    let mut bytes = [0u8; ::core::mem::size_of::<{ty}>()];\n    crate::fill(&mut bytes)?;\n    Ok({ty}::from_ne_bytes(bytes))\n}}\n\n{}\n",
                    on(),
                    off()
                ),
            ));
        }
        return if out.len() == 2 { out } else { vec![] };
    }
    if !text.contains("util::slice_as_uninit_mut(dest)") || !text.contains("extern crate std as __r2r_std;") || text.contains(PROOF_FEATURE) {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out: Vec<Edit> = vec![];
    for i in &ast.items {
        if let syn::Item::Fn(f) = i
            && ["fill", "fill_uninit"].contains(&f.sig.ident.to_string().as_str())
        {
            let at = start_of(&f.attrs, f.span());
            out.push((at..at, format!("{}\n", off())));
        }
    }
    if out.len() != 2 {
        return vec![];
    }
    out.push((text.len()..text.len(), SYSTEM.replace("ON\n", &(on() + "\n"))));
    out
}

const SYSTEM: &str = r#"
/// rust2rattle: kanıtlı hedefte baytlar denetimli çağrıyla doğrudan `dest`'e yazılır.
ON
pub fn fill(dest: &mut [u8]) -> Result<(), Error> {
    const EINTR: isize = -4;
    let mut done = 0;
    while done < dest.len() {
        let rest = &mut dest[done..];
        let most = rest.len();
        #[cfg(all(feature = "rattle", not(r2r_rustc)))]
        let ret: isize = if 0 < most { ::__r2r_std::os::linux::getrandom(rest, 0) } else { 0 };
        // rustc ile denetlenirken: aynı kaynağın dosyası.
        #[cfg(not(all(feature = "rattle", not(r2r_rustc))))]
        let ret: isize = {
            use crate::__r2r_std::io::Read;
            match crate::__r2r_std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(rest)) {
                Ok(()) => most as isize,
                Err(_) => -5,
            }
        };
        match usize::try_from(ret) {
            Ok(0) => return Err(Error::UNEXPECTED),
            Ok(len) if len <= most => done += len,
            Ok(_) => return Err(Error::UNEXPECTED),
            Err(_) if ret == EINTR => continue,
            Err(_) => {
                let code = i32::try_from(ret).map_err(|_| Error::UNEXPECTED)?;
                return Err(Error::from_neg_error_code(code));
            }
        }
    }
    Ok(())
}
"#;

/// `type N = core::num::NonZeroI32;` .. `unsafe { N::new_unchecked(x) }`.
fn nonzero_edits(text: &str) -> Vec<Edit> {
    if !text.contains("::new_unchecked(") {
        return vec![];
    }
    let mut out = vec![];
    for (at, m) in text.match_indices("::new_unchecked(") {
        let from = text[..at].rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
        let name = &text[from..at];
        let alias = text.match_indices(&format!("type {name} = ")).any(|(i, d)| text[i + d.len()..].split(';').next().is_some_and(|t| t.contains("NonZero")));
        if name.is_empty() || !alias {
            continue;
        }
        let Some(open) = text[..from].trim_end().strip_suffix('{').and_then(|t| t.trim_end().strip_suffix("unsafe")).map(str::len) else { continue };
        let arg = at + m.len();
        let Some(end) = text[arg..].find(')').map(|e| arg + e) else { continue };
        let Some(close) = text[end + 1..].find('}').filter(|c| text[end + 1..end + 1 + c].trim().is_empty()).map(|c| end + 2 + c) else { continue };
        if text[arg..end].contains('(') || text[..open].ends_with("))]\n{ ") {
            continue;
        }
        out.push((
            open..close,
            format!("{{ {} {{ {} }} {} {{ match {name}::new({}) {{ Some(x) => x, None => panic!(\"zero\") }} }} }}", off(), &text[open..close], on(), &text[arg..end]),
        ));
    }
    // Aynı ifade ikinci koşuda yeniden sarılmasın.
    out.retain(|(r, _): &Edit| !text[..r.start].trim_end().ends_with(&format!("{} {{", off())));
    out
}

/// rand: `rng.fill_bytes(unsafe { slice::from_raw_parts_mut(this.as_mut_ptr() as *mut u8, size) });` (makro gövdesinde).
fn fill_edits(text: &str) -> Vec<Edit> {
    let (head, last) = ("macro_rules! impl_fill {", "*x = impl_fill!(to_le! $to_le x);");
    let (Some(m), None) = (text.find(head), text.find("r2r_from!")) else { return vec![] };
    let Some(call) = text[m..].find("rng.fill_bytes(").map(|i| m + i) else { return vec![] };
    let Some(end) = text[call..].find(");\n").map(|e| call + e + 2) else { return vec![] };
    // Çağrının içindeki `)` satır sonunda `;` almaz: ilk `);` çağrının sonudur.
    let flat: String = text[call..end].lines().filter(|l| !l.trim_start().starts_with("//")).flat_map(str::split_whitespace).collect();
    if flat != "rng.fill_bytes(unsafe{slice::from_raw_parts_mut(this.as_mut_ptr()as*mutu8,size)});" || !text[end..].contains(last) {
        return vec![];
    }
    let arms = "
    // rust2rattle: kanıtlı hedefte sayı, baytlarından kurulur.
    (r2r_from! plain $x:ident) => {
        $x
    };
    (r2r_from! wrapping $x:ident) => {
        Wrapping($x)
    };";
    let old = &text[call..end];
    let new = "{
                    let mut bytes = ::std::vec![0u8; size];
                    rng.fill_bytes(&mut bytes);
                    let mut from = bytes.chunks_exact(::core::mem::size_of::<$t>());
                    for x in this.iter_mut() {
                        let mut one = [0u8; ::core::mem::size_of::<$t>()];
                        if let Some(part) = from.next() {
                            one.copy_from_slice(part);
                        }
                        let one = <$t>::from_ne_bytes(one);
                        *x = impl_fill!(r2r_from! $to_le one);
                    }
                }";
    vec![(m + head.len()..m + head.len(), arms.to_string()), (call..end, format!("{}\n                {old}\n                {}\n                {new}", off(), on()))]
}

/// rand_core: `trait TryRng { type Error: core::error::Error; }`, `trait Rng: TryRng<Error = Infallible>`. `R: Rng`'yi başka bir
/// trait'in yöntemine geçiren her çağrı, `Error`'ın içindeki ömürler yüzünden kanıtsız kalıyor.
fn error_edits(text: &str) -> Vec<Edit> {
    // Aynı sınırı isteyen iç yardımcı: `fn panic_msg(err: impl core::error::Error)`.
    let arg = "(err: impl core::error::Error)";
    if text.contains("TryRng") && text.contains(arg) {
        let new = format!("({} err: impl core::error::Error, {} err: impl ::core::fmt::Debug + ::core::fmt::Display)", off(), on());
        return text.match_indices(arg).map(|(at, _)| (at..at + arg.len(), new.clone())).collect();
    }
    if !text.contains("<Error = Infallible>") || text.contains("type Error: ::core::fmt::Debug") {
        return vec![];
    }
    let old = "type Error: core::error::Error;";
    text.match_indices(old).map(|(at, _)| (at..at + old.len(), format!("{}\n    {old}\n    {}\n    type Error: ::core::fmt::Debug + ::core::fmt::Display;", off(), on()))).collect()
}

/// foldhash: tohum yığın adresinden, küresel tohum elle kurulmuş bir hücreden. Std'nin tohumu çekirdekten gelir, yani adresten
/// daha az tahmin edilir; üretmesi biraz daha yavaştır.
fn seed_edits(text: &str) -> Vec<Edit> {
    let stack = "let stack_ptr = core::ptr::addr_of!(per_hasher_seed) as u64;";
    if !text.contains("static GLOBAL_SEED_STORAGE: GlobalSeedStorage") || text.contains(PROOF_FEATURE) || text.matches(stack).count() != 1 {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mods: Vec<_> = ast.items.iter().filter_map(|i| if let syn::Item::Mod(m) = i { Some(m) } else { None }).filter(|m| m.ident == "global").collect();
    let Some(at) = text.find(stack) else { return vec![] };
    let mut out = vec![(at..at + stack.len(), format!("{}\n    {stack}\n    {}\n    let stack_ptr = r2r_random();", off(), on()))];
    for m in &mods {
        let at = start_of(&m.attrs, m.span());
        out.push((at..at, format!("{}\n", off())));
    }
    if mods.len() != 2 {
        return vec![];
    }
    out.push((text.len()..text.len(), SEED.replace("ON\n", &(on() + "\n"))));
    out
}

const SEED: &str = r#"
/// rust2rattle: kanıtlı hedefte rastgelelik std'nin her seferinde farklı tohumundan.
ON
fn r2r_random() -> u64 {
    use ::std::hash::{BuildHasher, Hasher};
    ::std::collections::hash_map::RandomState::new().build_hasher().finish()
}

ON
mod global {
    use super::*;

    static GLOBAL_SEED: ::std::sync::OnceLock<SharedSeed> = ::std::sync::OnceLock::new();

    /// An object representing an initialized global seed.
    #[derive(Copy, Clone, Debug)]
    pub struct GlobalSeed {
        // So we can't accidentally type GlobalSeed { } within this crate.
        _no_accidental_unsafe_init: (),
    }

    impl GlobalSeed {
        pub fn new() -> Self {
            GLOBAL_SEED.get_or_init(first);
            Self { _no_accidental_unsafe_init: () }
        }

        pub fn get(self) -> &'static SharedSeed {
            GLOBAL_SEED.get_or_init(first)
        }
    }

    fn first() -> SharedSeed {
        SharedSeed::from_u64(r2r_random())
    }
}
"#;

/// `Rc<UnsafeCell<T>>` alanı yalnız `let r = unsafe { &mut *self.x.get() };` diye açılıyorsa.
fn cell_edits(text: &str) -> Vec<Edit> {
    if !text.contains("Rc<UnsafeCell<") || text.contains("__R2rCell") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out: Vec<Edit> = vec![];
    let mut opened = 0;
    for (at, _) in text.match_indices("UnsafeCell") {
        let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let before = text[line..at].trim_start();
        if before.starts_with("//") || before.starts_with("use ") {
            continue;
        }
        let after = &text[at + "UnsafeCell".len()..];
        if !(text[..at].ends_with("Rc<") && after.starts_with('<') || after.starts_with("::new(")) {
            return vec![];
        }
        out.push((at..at + "UnsafeCell".len(), "__R2rCell".into()));
    }
    for (at, _) in text.match_indices("= unsafe { &mut *self.") {
        let Some(line) = text[..at].rfind('\n').map(|i| i + 1) else { return vec![] };
        let Some(end) = text[at..].find(";\n").map(|e| at + e + 1) else { return vec![] };
        let old = text[line..end].trim();
        let Some(name) = old.strip_prefix("let ").and_then(|t| t.split(" =").next()).filter(|n| n.chars().all(|c| c.is_alphanumeric() || c == '_')) else {
            return vec![];
        };
        let Some(field) = text[at..end].strip_prefix("= unsafe { &mut *").and_then(|t| t.strip_suffix(".get() };")) else { return vec![] };
        let indent = &text[line..line + text[line..].len() - text[line..].trim_start().len()];
        out.push((
            line..end,
            format!(
                "{indent}{}\n{indent}{old}\n{indent}{}\n{indent}let mut r2r_{name} = {field}.borrow_mut();\n{indent}{}\n{indent}let {name} = &mut *r2r_{name};",
                off(),
                on(),
                on()
            ),
        ));
        opened += 1;
    }
    // Açılmadık bir erişim kaldıysa biçim bilinmiyor.
    if opened == 0 || text.matches(".get() }").count() != opened {
        return vec![];
    }
    // İş parçacığına ait tutamak: iş parçacığı kapanırken `Rc`'nin yıkımının biteceği kanıtlanamaz. Kanıtlı hedefte tutamak
    // kalıcı bir başvurudur (iş parçacığı başına bir üreteç kadar bellek geri verilmez), kullanımı aynıdır.
    let mut handle = String::new();
    if let Some(at) = text.find("\nthread_local!(")
        && let Some(end) = text[at..].find("\n);\n").map(|e| at + e)
    {
        let code = |at: usize| !text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at].trim_start().starts_with("//");
        let made: Vec<usize> = text.match_indices("Rc::new(").map(|(i, _)| i).filter(|i| code(*i)).collect();
        // Başka yerde kurulan her tutamak bellek sızdırırdı.
        if made.len() != 1 || !(at..end).contains(&made[0]) {
            return vec![];
        }
        // Tutamak genel değil, tek somut tip: genel olsa kanıt içindekinin yıkımını da sorar.
        let mut inner = HashSet::new();
        for (i, _) in text.match_indices("Rc<UnsafeCell<").filter(|(i, _)| code(*i)) {
            let from = i + "Rc<UnsafeCell<".len();
            let mut depth = 2;
            let Some(len) = text[from..].char_indices().find_map(|(k, c)| {
                depth += i32::from(c == '<') - i32::from(c == '>');
                (depth == 0).then_some(k)
            }) else {
                return vec![];
            };
            inner.insert(text[from..from + len - 1].trim().to_string());
            out.retain(|(r, _)| r.start < i || r.end > from + len + 1);
            out.push((i..from + len + 1, "__R2rRc".into()));
        }
        let [inner] = &inner.into_iter().collect::<Vec<_>>()[..] else { return vec![] };
        out.push((made[0]..made[0] + 2, "__R2rRc".into()));
        handle = HANDLE.replace("OFF", &off()).replace("ON", &on()).replace("INNER", inner);
    }
    let Some(first) = ast.items.iter().find(|i| matches!(i, syn::Item::Use(u) if toks(u).contains("UnsafeCell"))) else { return vec![] };
    let at = first.span().byte_range().end;
    out.push((at..at, format!("\n{}\nuse ::core::cell::UnsafeCell as __R2rCell;\n{}\nuse ::core::cell::RefCell as __R2rCell;{handle}", off(), on())));
    out
}

const HANDLE: &str = r#"
OFF
type __R2rRc = Rc<__R2rCell<INNER>>;
/// rust2rattle: kanıtlı hedefte iş parçacığının paylaşılan değeri; `Rc` gibi kopyalanır, hiç bırakılmaz.
ON
struct __R2rRc(&'static __R2rCell<INNER>);
ON
impl __R2rRc {
    fn new(value: __R2rCell<INNER>) -> Self {
        __R2rRc(::std::boxed::Box::leak(::std::boxed::Box::new(value)))
    }
}
ON
impl Clone for __R2rRc {
    fn clone(&self) -> Self {
        __R2rRc(self.0)
    }
}
ON
impl ::core::ops::Deref for __R2rRc {
    type Target = __R2rCell<INNER>;
    fn deref(&self) -> &Self::Target {
        self.0
    }
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_slices_read_their_own_bytes() {
        let t = "macro_rules! impl_fill {\n    () => {};\n    (fill_slice! $t:ty, $to_le:tt) => { let size = 1;\n rng.fill_bytes(\n // SAFETY\n unsafe { slice::from_raw_parts_mut(this.as_mut_ptr()\n as *mut u8,\n size\n )\n }\n );\n for x in this { *x = impl_fill!(to_le! $to_le x); } }\n}";
        let new = apply(t, fill_edits(t));
        syn::parse_file(&new).unwrap();
        assert!(new.contains("from_ne_bytes(one)") && new.contains("r2r_from! wrapping"), "{new}");
        assert!(fill_edits(&new).is_empty());
        assert!(fill_edits(&t.replace("size\n )", "size + 1\n )")).is_empty());
    }

    #[test]
    fn a_shared_generator_is_borrowed() {
        let t = "use core::{cell::UnsafeCell, fmt};\nstruct R { rng: Rc<UnsafeCell<u8>> }\nfn n() -> R { R { rng: Rc::new(UnsafeCell::new(0)) } }\nimpl R { fn f(&mut self) {\n        let rng = unsafe { &mut *self.rng.get() };\n        *rng = 1;\n} }";
        let new = apply(t, cell_edits(t));
        syn::parse_file(&new).unwrap();
        assert!(new.contains("let mut r2r_rng = self.rng.borrow_mut();") && new.contains("Rc<__R2rCell<u8>>") && new.contains("__R2rCell::new(0)"), "{new}");
        assert!(cell_edits(&new).is_empty());
        assert!(cell_edits(&t.replace("&mut *self", "&*self")).is_empty());
    }

    #[test]
    fn a_thread_local_generator_is_not_dropped() {
        let t = "use core::cell::UnsafeCell;\nstruct R { rng: Rc<UnsafeCell<u8>> }\nimpl R { fn f(&mut self) {\n        let rng = unsafe { &mut *self.rng.get() };\n        *rng = 1;\n} }\nthread_local!(\n    // Belge\n    static K: Rc<UnsafeCell<u8>> = {\n        Rc::new(UnsafeCell::new(0))\n    }\n);\n\nfn r() -> R { let rng = K.with(|t| t.clone()); R { rng } }";
        let new = apply(t, cell_edits(t));
        syn::parse_file(&new).unwrap();
        assert!(new.contains("static K: __R2rRc = {\n        __R2rRc::new(__R2rCell::new(0))") && new.contains("struct R { rng: __R2rRc }"), "{new}");
        // İş parçacığı dışında kurulan bir tutamak daha varsa sızdırırdı: dokunulmaz.
        assert!(cell_edits(&(t.to_string() + "\nfn m() -> R { R { rng: Rc::new(UnsafeCell::new(1)) } }")).is_empty());
    }

    #[test]
    fn the_error_bound_is_weaker_when_proved() {
        let t = "pub trait TryRng {\n    type Error: core::error::Error;\n}\npub trait Rng: TryRng<Error = Infallible> {}";
        let new = apply(t, error_edits(t));
        syn::parse_file(&new).unwrap();
        assert!(new.contains("Debug + ::core::fmt::Display;") && error_edits(&new).is_empty() && error_edits(&t.replace("<Error = Infallible>", "")).is_empty());
    }

    #[test]
    fn an_aliased_nonzero_is_checked() {
        let t = "type N = core::num::NonZeroI32;\nconst fn f(c: i32) -> N { unsafe { N::new_unchecked(c) } }\nfn g() { unsafe { M::new_unchecked(1) } }";
        let new = apply(t, nonzero_edits(t));
        syn::parse_file(&new).unwrap();
        assert!(new.contains("match N::new(c) { Some(x) => x") && new.matches("cfg").count() == 2, "{new}");
        assert!(nonzero_edits(&new).is_empty());
    }
}
