//! Port sırasında kaynakta yapılan iki küçük düzeltme (rattle-tr'de elle yapılanların otomatiği):
//!
//! - `str::from_utf8_unchecked` / `String::from_utf8_unchecked`: Rattle'ın kanıtlayıcısı bunlar için elle kanıt
//!   ister. Çağrılar crate'e eklenen `__r2r_utf8` modülüne yönlenir: Rust'ta aynı denetimsiz çağrı, Rattle
//!   derlemesinde (`rattle` özelliği) denetimli `from_utf8`. Girdi zaten geçerli UTF-8 ise sonuç aynıdır.
//! - ASCII olmayan adlar: Rattle bunları okuyamıyor (bitflags'in `const 一`'i). Yalnız test kodundaysa o
//!   öğeler ve onları kullanan test satırları çıkarılır; testlerin geri kalanı Rattle'da çalışır.

use proc_macro2::{TokenStream, TokenTree};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;

pub(crate) const MOD: &str = "__r2r_utf8";

/// Döner: rapor satırları ("crate dosya: n çağrı").
pub(crate) fn utf8_checked(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let lib = c.dir.join("src/lib.rs");
        let Ok(lib_text) = fs::read_to_string(&lib) else { continue };
        if lib_text.contains(&format!("mod {MOD}")) {
            continue;
        }
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let (mut want_str, mut want_string) = (false, false);
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let (new, n_str, n_string) = rewrite_utf8(&text);
            if n_str + n_string == 0 {
                continue;
            }
            want_str |= n_str > 0;
            want_string |= n_string > 0;
            let _ = fs::write(f, new);
            out.push(format!("{} {}: {} denetimsiz UTF-8 dönüşümü Rattle'da denetimli", c.name, f.strip_prefix(root).unwrap_or(f).display(), n_str + n_string));
        }
        if !(want_str || want_string) {
            continue;
        }
        // Yeniden oku: lib.rs de az önce değişmiş olabilir.
        let lib_text = fs::read_to_string(&lib).unwrap_or(lib_text);
        let alloc = if lib_text.contains("extern crate alloc") { "alloc" } else { "std" };
        let _ = fs::write(&lib, format!("{}\n{}", lib_text.trim_end(), module(want_str, want_string, alloc)));
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
    }
    out
}

/// Satır satır: yorum satırlarına (belge örnekleri dahil) dokunmaz. Döner: (metin, str sayısı, String sayısı).
fn rewrite_utf8(text: &str) -> (String, usize, usize) {
    let (mut n_str, mut n_string) = (0, 0);
    let mut lines = Vec::new();
    // `const fn` içinde (utf_types) denetimli `from_utf8` çağrılamaz; asıl çağrı iki dilde de `const`, olduğu gibi kalır.
    let mut in_const = false;
    for line in text.lines() {
        if !line.trim_start().starts_with("//")
            && let Some(at) = line.find("fn ")
        {
            in_const = line[..at].split_whitespace().any(|w| w == "const");
        }
        if in_const || line.trim_start().starts_with("//") || !line.contains("from_utf8_unchecked(") {
            lines.push(line.to_string());
            continue;
        }
        let mut l = line.to_string();
        for p in ["alloc::string::String::", "std::string::String::", "String::"] {
            let pat = format!("{p}from_utf8_unchecked(");
            n_string += l.matches(&pat).count();
            l = l.replace(&pat, &format!("crate::{MOD}::string("));
        }
        for p in ["core::str::", "std::str::", "str::"] {
            let pat = format!("{p}from_utf8_unchecked(");
            n_str += l.matches(&pat).count();
            l = l.replace(&pat, &format!("crate::{MOD}::str_("));
        }
        lines.push(l);
    }
    let mut s = lines.join("\n");
    if text.ends_with('\n') {
        s.push('\n');
    }
    (s, n_str, n_string)
}

fn module(want_str: bool, want_string: bool, alloc: &str) -> String {
    let mut m = format!(
        "\n// rust2rattle: denetimsiz UTF-8 dönüşümleri. Rust'ta aynı çağrı; Rattle derlemesinde denetimli\n\
         // `from_utf8` (girdi geçerli UTF-8, sonuç aynı; denetimsiz yol Rattle'da elle kanıt istiyor).\n\
         #[doc(hidden)]\n#[allow(dead_code, unused_unsafe, unsafe_code)]\npub(crate) mod {MOD} {{\n"
    );
    if want_str {
        m.push_str(
            "    #[cfg(not(feature = \"rattle\"))]\n    #[inline]\n    pub(crate) unsafe fn str_(bytes: &[u8]) -> &str {\n        unsafe { core::str::from_utf8_unchecked(bytes) }\n    }\n\n    #[cfg(feature = \"rattle\")]\n    #[inline]\n    pub(crate) fn str_(bytes: &[u8]) -> &str {\n        match core::str::from_utf8(bytes) {\n            Ok(text) => text,\n            Err(_) => unreachable!(),\n        }\n    }\n",
        );
    }
    if want_string {
        m.push_str(&format!(
            "\n    #[cfg(not(feature = \"rattle\"))]\n    #[inline]\n    pub(crate) unsafe fn string(bytes: {alloc}::vec::Vec<u8>) -> {alloc}::string::String {{\n        unsafe {{ {alloc}::string::String::from_utf8_unchecked(bytes) }}\n    }}\n\n    #[cfg(feature = \"rattle\")]\n    #[inline]\n    pub(crate) fn string(bytes: {alloc}::vec::Vec<u8>) -> {alloc}::string::String {{\n        match {alloc}::string::String::from_utf8(bytes) {{\n            Ok(text) => text,\n            Err(_) => unreachable!(),\n        }}\n    }}\n"
        ));
    }
    m.push_str("}\n");
    m
}

/// Yalnız `#[repr(packed)]` (C düzeni değil) taşıyan yapılarda paketleme Rattle derlemesinde kalkar: Rattle
/// `repr(packed)`'i desteklemiyor, bu da yalnız bellekte yer kazancı (Rust zaten paketli alanlara referansı
/// yasakladığı için kod onlara referans almıyor; anlam aynı). `repr(C, packed)` ya da FFI yapılarına dokunulmaz.
pub(crate) fn gate_packed(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("#[repr(packed)]") {
                continue;
            }
            let mut n = 0;
            let new: Vec<String> = text
                .lines()
                .map(|l| {
                    if l.trim() == "#[repr(packed)]" {
                        n += 1;
                        l.replace("#[repr(packed)]", "#[cfg_attr(not(feature = \"rattle\"), repr(packed))] // rattle-tr: Rattle'da paketleme yok; yalnız bellek düzeni")
                    } else {
                        l.to_string()
                    }
                })
                .collect();
            if n == 0 {
                continue;
            }
            let _ = fs::write(f, new.join("\n") + "\n");
            touched = true;
            out.push(format!("{} {}: {} `#[repr(packed)]` Rattle derlemesinde kalktı (yalnız bellek düzeni)", c.name, f.strip_prefix(root).unwrap_or(f).display(), n));
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Crate'in kendi makrosuna ilk argüman olarak `str`/`Path`/`OsStr`/`CStr` verilen ve makronun bunu bir trait'in
/// argümanı yaptığı (`AsRef<$t>`) öğe çağrıları Rattle derlemesinde kapanır: Rattle boyutsuz tipi trait argümanı
/// olarak henüz almıyor (either'ın `impl_specific_ref_and_mut!(str,)`). Döner: rapor satırları.
pub(crate) fn gate_unsized_trait_arg_macros(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let parsed: Vec<(PathBuf, String, syn::File)> = files
            .into_iter()
            .filter(|f| !crate::is_shell(&f.display().to_string()))
            .filter_map(|f| {
                let t = fs::read_to_string(&f).ok()?;
                let a = syn::parse_file(&t).ok()?;
                Some((f, t, a))
            })
            .collect();
        // Makro adı → ilk parçasını trait argümanı yapıyor mu.
        let mut wraps: HashSet<String> = HashSet::new();
        for (_, _, a) in &parsed {
            for item in &a.items {
                let syn::Item::Macro(m) = item else { continue };
                if !m.mac.path.is_ident("macro_rules") {
                    continue;
                }
                let Some(name) = &m.ident else { continue };
                let body = m.mac.tokens.to_string().replace(' ', "");
                // İlk kuralın ilk parçası: `($t:ty` → `t`.
                let Some(frag) = body.split_once("($").and_then(|(_, r)| r.split_once(':')).map(|(f, _)| f.to_string()) else {
                    continue;
                };
                if body.contains(&format!("<${frag}>")) {
                    wraps.insert(name.to_string());
                }
            }
        }
        if wraps.is_empty() {
            continue;
        }
        let mut touched = false;
        for (f, text, a) in &parsed {
            let mut calls = MacroCalls(vec![]);
            syn::visit::Visit::visit_file(&mut calls, a);
            let mut lines = vec![];
            for (m, attrs, line) in calls.0 {
                let Some(name) = m.path.get_ident() else { continue };
                if !wraps.contains(&name.to_string()) || crate::uyum::off_in_rattle(&attrs) {
                    continue;
                }
                let first: String = m.tokens.clone().into_iter().take_while(|t| !matches!(t, TokenTree::Punct(p) if p.as_char() == ',')).map(|t| t.to_string()).collect();
                let last = first.rsplit("::").next().unwrap_or("").trim();
                if matches!(last, "str" | "Path" | "OsStr" | "CStr") {
                    lines.push(line);
                }
            }
            lines.sort_unstable();
            lines.dedup();
            if lines.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            for &line in lines.iter().rev() {
                let indent: String = ls[line - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(line - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle boyutsuz tipi trait argümanı olarak henüz almıyor"));
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
            out.push(format!("{} {}: {} makro çağrısı (boyutsuz tip trait argümanı) Rattle derlemesinde kapalı", c.name, f.strip_prefix(root).unwrap_or(f).display(), lines.len()));
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Yalnız `debug_assert*!` içinde kullanılan, boyutsuz tipe ham işaretçi yerelleri (`let p: *const [u8] = ..;`)
/// ve onları kullanan `debug_assert`'ler Rattle derlemesinde kapanır: Rattle'da boyutsuz tipe ham işaretçi yok,
/// bunlar yalnız hata ayıklama denetimi (percent-encoding, form_urlencoded). Döner: rapor satırları.
pub(crate) fn gate_debug_raw_ptrs(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("*const [") && !text.contains("*const str") && !text.contains("*mut [") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut v = DebugPtrs(vec![]);
            syn::visit::Visit::visit_file(&mut v, &ast);
            if v.0.is_empty() {
                continue;
            }
            let mut lines: Vec<usize> = v.0.iter().flatten().copied().collect();
            lines.sort_unstable();
            lines.dedup();
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            for &line in lines.iter().rev() {
                let indent: String = ls[line - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(line - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: yalnız hata ayıklama denetimi; Rattle'da boyutsuz tipe ham işaretçi yok"));
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
            out.push(format!(
                "{} {}: {} hata ayıklama denetimi (boyutsuz tipe ham işaretçi) Rattle derlemesinde kapalı",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                v.0.len()
            ));
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Öğe ya da deyim olarak yazılmış makro çağrıları: (makro, öznitelikler, ilk satır).
struct MacroCalls(Vec<(syn::Macro, Vec<syn::Attribute>, usize)>);

impl<'ast> syn::visit::Visit<'ast> for MacroCalls {
    fn visit_item_macro(&mut self, m: &'ast syn::ItemMacro) {
        let line = m.attrs.first().map_or(m.span().start().line, |x| x.span().start().line);
        self.0.push((m.mac.clone(), m.attrs.clone(), line));
    }
    fn visit_stmt_macro(&mut self, m: &'ast syn::StmtMacro) {
        let line = m.attrs.first().map_or(m.span().start().line, |x| x.span().start().line);
        self.0.push((m.mac.clone(), m.attrs.clone(), line));
    }
}

/// Her biri: [işaretçi yerelinin satırı, onu kullanan debug_assert satırları..].
struct DebugPtrs(Vec<Vec<usize>>);

impl<'ast> syn::visit::Visit<'ast> for DebugPtrs {
    fn visit_block(&mut self, b: &'ast syn::Block) {
        for (i, st) in b.stmts.iter().enumerate() {
            let syn::Stmt::Local(l) = st else { continue };
            if crate::uyum::off_in_rattle(&l.attrs) {
                continue;
            }
            let syn::Pat::Type(pt) = &l.pat else { continue };
            let syn::Type::Ptr(ptr) = &*pt.ty else { continue };
            let unsized_elem = match &*ptr.elem {
                syn::Type::Slice(_) | syn::Type::TraitObject(_) => true,
                syn::Type::Path(tp) => tp.path.is_ident("str"),
                _ => false,
            };
            let syn::Pat::Ident(id) = &*pt.pat else { continue };
            if !unsized_elem {
                continue;
            }
            let name: HashSet<String> = [id.ident.to_string()].into();
            let mut uses = vec![];
            let mut only_debug = true;
            for later in &b.stmts[i + 1..] {
                let ts = quote::ToTokens::to_token_stream(later);
                if !mentions(&ts, &name) {
                    continue;
                }
                let is_debug = matches!(later, syn::Stmt::Macro(m)
                    if m.mac.path.segments.last().is_some_and(|s| s.ident.to_string().starts_with("debug_assert")));
                if is_debug {
                    uses.push(later.span().start().line);
                } else {
                    only_debug = false;
                }
            }
            if only_debug && !uses.is_empty() {
                let mut g = vec![l.span().start().line];
                g.extend(uses);
                self.0.push(g);
            }
        }
        syn::visit::visit_block(self, b);
    }
}

/// Kendi yazılmış `clone_from`'lar Rattle derlemesinde kapanır: Rattle'da `Clone::clone_from` `final`
/// (yeniden yazılamaz); varsayılanı `*self = source.clone()` ile aynı sonucu verir. Döner: rapor satırları.
pub(crate) fn gate_clone_from(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("fn clone_from") {
                continue;
            }
            let text = crate::cikar::clone_by_clone_from(&text).unwrap_or(text);
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut at = CloneFroms(vec![]);
            syn::visit::Visit::visit_file(&mut at, &ast);
            // `clone_from`'u panikle sınayan testler (`#[cfg(panic = "unwind")]`): Rattle'da panik programı
            // durdurur, varsayılan `clone_from` panikte tabloyu olduğu gibi bırakır (hashbrown).
            let mut tests = UnwindCloneTests(vec![]);
            syn::visit::Visit::visit_file(&mut tests, &ast);
            at.0.extend(tests.0);
            if at.0.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            at.0.sort_unstable();
            at.0.dedup();
            for &line in at.0.iter().rev() {
                let indent: String = ls[line - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(line - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da `clone_from` final; varsayılanı aynı sonucu verir"));
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
            out.push(format!(
                "{} {}: {} yazılmış `clone_from` Rattle derlemesinde kapalı (varsayılanı kullanılır)",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                at.0.len()
            ));
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// `#[cfg(panic = "unwind")]` ile işaretli ve `clone_from` çağıran test fonksiyonlarının ilk satırları.
struct UnwindCloneTests(Vec<usize>);

impl<'ast> syn::visit::Visit<'ast> for UnwindCloneTests {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let attrs: Vec<String> = f.attrs.iter().map(|a| quote::ToTokens::to_token_stream(a).to_string().replace(' ', "")).collect();
        let is_unwind_test = attrs.iter().any(|a| a == "#[test]") && attrs.iter().any(|a| a.contains("panic=\"unwind\"")) && !crate::uyum::off_in_rattle(&f.attrs);
        if is_unwind_test && quote::ToTokens::to_token_stream(&f.block).to_string().contains("clone_from") {
            let start = f.attrs.first().map_or(f.span().start().line, |a| a.span().start().line);
            self.0.push(start.min(f.sig.span().start().line));
        }
        syn::visit::visit_item_fn(self, f);
    }
}

/// `impl .. Clone for ..` içindeki `fn clone_from`'ların (öznitelikleri dahil) ilk satırları.
struct CloneFroms(Vec<usize>);

impl<'ast> syn::visit::Visit<'ast> for CloneFroms {
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        let is_clone = i.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).is_some_and(|s| s.ident == "Clone");
        if is_clone {
            for item in &i.items {
                if let syn::ImplItem::Fn(f) = item
                    && f.sig.ident == "clone_from"
                    && !crate::uyum::off_in_rattle(&f.attrs)
                {
                    let start = f.attrs.first().map_or(f.span().start().line, |a| a.span().start().line);
                    self.0.push(start.min(f.sig.span().start().line));
                }
            }
        }
        syn::visit::visit_item_impl(self, i);
    }
}

/// Test kodundaki ASCII olmayan adlı öğeleri ve onları kullanan satırları çıkarır. Kütüphane kodunda
/// böyle ad varsa dokunmaz (uyum denetimi onu engel olarak raporlar). Döner: rapor satırları.
pub(crate) fn strip_non_ascii_tests(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let src = c.dir.join("src");
        let mut files = Vec::new();
        crate::rust_files(&src, &crate_dirs, &mut files);
        let parsed: Vec<(PathBuf, String, syn::File)> = files
            .into_iter()
            .filter_map(|f| {
                let t = fs::read_to_string(&f).ok()?;
                if crate::uyum::non_ascii_ident(&t).is_none() && !t.contains("#[cfg(test)]") && !test_file(&src, &f) {
                    return None;
                }
                let a = syn::parse_file(&t).ok()?;
                Some((f, t, a))
            })
            .collect();
        // Kütüphane kodunda ASCII olmayan ad varsa bu crate'e dokunulmaz.
        let lib_odd = parsed.iter().any(|(f, _, a)| !test_file(&src, f) && a.items.iter().any(|i| !is_test_mod(i) && odd(&tokens(i))));
        if lib_odd {
            continue;
        }
        // 1. tur: ASCII olmayan adlı test öğelerinin tanımladığı adlar.
        let mut names: HashSet<String> = HashSet::new();
        for (f, _, a) in &parsed {
            for item in test_items(&a.items, test_file(&src, f)) {
                let ts = tokens(item);
                if !odd(&ts) {
                    continue;
                }
                match odd_segments(item) {
                    Some(segs) => segs.iter().for_each(|(seg, _)| defined(seg, &mut names)),
                    None => defined(&ts, &mut names),
                }
            }
        }
        // 2. tur: çıkarılacak satır aralıkları.
        for (f, text, a) in &parsed {
            let mut ranges: Vec<(usize, usize)> = vec![];
            for item in test_items(&a.items, test_file(&src, f)) {
                // İşlevlerde satır satır; imzasında ASCII olmayan ad varsa bütünüyle.
                if let syn::Item::Fn(func) = item
                    && !odd(&quote::ToTokens::to_token_stream(&func.sig))
                {
                    for st in &func.block.stmts {
                        let ts = quote::ToTokens::to_token_stream(st);
                        if odd(&ts) || mentions(&ts, &names) {
                            ranges.push((st.span().start().line, st.span().end().line));
                        }
                    }
                    continue;
                }
                let ts = tokens(item);
                if odd(&ts) {
                    match odd_segments(item) {
                        // Makronun içinde yalnız ASCII olmayan ad taşıyan tanım çıkar (bitflags! { .. }).
                        Some(segs) => ranges.extend(segs.into_iter().map(|(_, r)| r)),
                        None => ranges.push(lines_of(item)),
                    }
                } else if mentions(&ts, &names) {
                    ranges.push(lines_of(item));
                }
            }
            if ranges.is_empty() {
                continue;
            }
            let drop: HashSet<usize> = ranges.iter().flat_map(|&(a, b)| a..=b).collect();
            let kept: Vec<&str> = text.lines().enumerate().filter(|(i, _)| !drop.contains(&(i + 1))).map(|(_, l)| l).collect();
            let new = kept.join("\n") + "\n";
            if crate::uyum::non_ascii_ident(&new).is_some() {
                continue; // eksik kaldıysa dokunma; port testleri kurmaz
            }
            let _ = fs::write(f, new);
            out.push(format!("{} {}: ASCII olmayan adlı test kodundan {} satır çıkarıldı ({})", c.name, f.strip_prefix(root).unwrap_or(f).display(), drop.len(), {
                let mut v: Vec<&String> = names.iter().collect();
                v.sort();
                v.into_iter().cloned().collect::<Vec<_>>().join(", ")
            }));
        }
    }
    out
}

/// `src/tests.rs`, `src/tests/..` ya da `test.rs` gibi yalnız testlerin yaşadığı dosya.
pub(crate) fn test_file(src: &Path, f: &Path) -> bool {
    let rel = f.strip_prefix(src).unwrap_or(f);
    rel.components().any(|c| c.as_os_str() == "tests") || matches!(rel.file_stem().and_then(|s| s.to_str()), Some("tests" | "test"))
}

fn is_test_mod(item: &syn::Item) -> bool {
    let syn::Item::Mod(m) = item else { return false };
    m.attrs.iter().any(|a| quote::ToTokens::to_token_stream(a).to_string().replace(' ', "").contains("cfg(test)"))
}

/// Test bölgesindeki öğeler: test dosyasının bütün öğeleri ya da `#[cfg(test)] mod {..}` içindekiler.
fn test_items(items: &[syn::Item], in_test: bool) -> Vec<&syn::Item> {
    let mut v = vec![];
    for i in items {
        if in_test {
            v.push(i);
        }
        if let syn::Item::Mod(m) = i
            && let Some((_, inner)) = &m.content
        {
            v.extend(test_items(inner, in_test || is_test_mod(i)));
        }
    }
    v
}

fn tokens(item: &syn::Item) -> TokenStream {
    // İç modüllerin içi ayrıca dolaşılır; modülün kendisi bir bütün olarak sayılmaz.
    if let syn::Item::Mod(m) = item
        && m.content.is_some()
    {
        return TokenStream::new();
    }
    quote::ToTokens::to_token_stream(item)
}

fn odd(ts: &TokenStream) -> bool {
    ts.clone().into_iter().any(|t| match t {
        TokenTree::Ident(i) => !i.to_string().is_ascii(),
        TokenTree::Group(g) => odd(&g.stream()),
        _ => false,
    })
}

fn mentions(ts: &TokenStream, names: &HashSet<String>) -> bool {
    !names.is_empty()
        && ts.clone().into_iter().any(|t| match t {
            TokenTree::Ident(i) => names.contains(&i.to_string()),
            TokenTree::Group(g) => mentions(&g.stream(), names),
            _ => false,
        })
}

/// `struct X`, `enum X`, `fn X`, `const X`, `type X`, `static X` ardından gelen ASCII adlar.
fn defined(ts: &TokenStream, out: &mut HashSet<String>) {
    let toks: Vec<TokenTree> = ts.clone().into_iter().collect();
    for w in toks.windows(2) {
        if let (TokenTree::Ident(k), TokenTree::Ident(n)) = (&w[0], &w[1])
            && matches!(k.to_string().as_str(), "struct" | "enum" | "fn" | "const" | "type" | "static" | "union" | "trait")
            && n.to_string().is_ascii()
        {
            out.insert(n.to_string());
        }
    }
    for t in toks {
        if let TokenTree::Group(g) = t {
            defined(&g.stream(), out);
        }
    }
}

/// Makro çağrısının gövdesi tanımlara bölünür (her biri `;` ya da `{..}` ile biter); ASCII olmayan ad taşıyanlar
/// ve satır aralıkları döner. Makro değilse ya da bölünemiyorsa `None`.
fn odd_segments(item: &syn::Item) -> Option<Vec<(TokenStream, (usize, usize))>> {
    let syn::Item::Macro(m) = item else { return None };
    let mut segs = vec![];
    let mut cur: Vec<TokenTree> = vec![];
    for t in m.mac.tokens.clone() {
        let end = match &t {
            TokenTree::Group(g) => g.delimiter() == proc_macro2::Delimiter::Brace,
            TokenTree::Punct(p) => p.as_char() == ';',
            _ => false,
        };
        cur.push(t);
        if end {
            segs.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        segs.push(cur);
    }
    if segs.len() < 2 {
        return None;
    }
    let out: Vec<_> = segs
        .into_iter()
        .filter_map(|seg| {
            let ts: TokenStream = seg.iter().cloned().collect();
            if !odd(&ts) {
                return None;
            }
            let (a, b) = (seg.first()?.span().start().line, seg.last()?.span().end().line);
            Some((ts, (a, b)))
        })
        .collect();
    Some(out)
}

/// Öğenin (öznitelikleri ve belge yorumları dahil) satır aralığı.
fn lines_of(item: &syn::Item) -> (usize, usize) {
    let span = item.span();
    let attrs: &[syn::Attribute] = match item {
        syn::Item::Struct(i) => &i.attrs,
        syn::Item::Enum(i) => &i.attrs,
        syn::Item::Fn(i) => &i.attrs,
        syn::Item::Const(i) => &i.attrs,
        syn::Item::Static(i) => &i.attrs,
        syn::Item::Impl(i) => &i.attrs,
        syn::Item::Macro(i) => &i.attrs,
        syn::Item::Type(i) => &i.attrs,
        syn::Item::Trait(i) => &i.attrs,
        syn::Item::Use(i) => &i.attrs,
        _ => &[],
    };
    let start = attrs.first().map_or(span.start().line, |a| a.span().start().line);
    (start.min(span.start().line), span.end().line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boyutsuz_trait_argumani_makrosu_kapanir() {
        let dir = std::env::temp_dir().join(format!("r2r_unsz_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"orn\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            "pub struct W(String);\nmacro_rules! r {\n    ($t:ty, $($a:meta),*) => { impl AsRef<$t> for W { fn as_ref(&self) -> &$t { self.0.as_ref() } } };\n}\nr!(str,);\nr!([u8],);\nmacro_rules! c { ($t:ty) => {{ fn k<T: AsRef<$t>>() {} k::<W>() }}; }\nfn _f() {\n    c!(::std::path::Path);\n}\n",
        )
        .unwrap();
        let rep = gate_unsized_trait_arg_macros(&dir);
        let t = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert_eq!(rep.len(), 1, "{rep:?}");
        assert_eq!(t.matches("#[cfg(not(feature = \"rattle\"))]").count(), 2, "{t}");
        assert!(t.contains("\nr!([u8],);"), "{t}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn debug_isaretci_kapanir() {
        let dir = std::env::temp_dir().join(format!("r2r_dbg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"orn\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            "pub fn f(b: Vec<u8>, s: &str) -> usize {\n    let raw: *const [u8] = s.as_bytes();\n    debug_assert!(core::ptr::eq(raw, &*b));\n    b.len()\n}\npub fn g(s: &str) -> *const str {\n    let p: *const str = s;\n    p\n}\n",
        )
        .unwrap();
        let rep = gate_debug_raw_ptrs(&dir);
        let t = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert_eq!(rep.len(), 1, "{rep:?}");
        assert_eq!(t.matches("#[cfg(not(feature = \"rattle\"))]").count(), 2, "{t}");
        assert!(t.contains("    let p: *const str = s;\n"), "{t}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clone_from_kapanir() {
        let dir = std::env::temp_dir().join(format!("r2r_clone_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"orn\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        fs::write(
            dir.join("src/lib.rs"),
            "pub struct A(Vec<u8>);\nimpl Clone for A {\n    fn clone(&self) -> A { A(self.0.clone()) }\n    #[inline]\n    fn clone_from(&mut self, o: &A) { self.0.clone_from(&o.0) }\n}\n",
        )
        .unwrap();
        let rep = gate_clone_from(&dir);
        let t = fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert_eq!(rep.len(), 1);
        assert!(
            t.contains("    #[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da `clone_from` final; varsayılanı aynı sonucu verir\n    #[inline]\n    fn clone_from"),
            "{t}"
        );
        assert!(fs::read_to_string(dir.join("Cargo.toml")).unwrap().contains("rattle = []"));
        assert!(gate_clone_from(&dir).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn utf8_cagrilari_yonlenir() {
        let src = "fn f(b: &[u8]) -> &str {\n    // str::from_utf8_unchecked(b) yorum\n    unsafe { core::str::from_utf8_unchecked(b) }\n}\nfn g(v: Vec<u8>) -> String { unsafe { String::from_utf8_unchecked(v) } }\n";
        let (out, a, b) = rewrite_utf8(src);
        assert_eq!((a, b), (1, 1));
        assert!(out.contains("unsafe { crate::__r2r_utf8::str_(b) }"));
        assert!(out.contains("crate::__r2r_utf8::string(v)"));
        assert!(out.contains("// str::from_utf8_unchecked(b) yorum"));
    }

    #[test]
    fn ascii_olmayan_test_kodu_cikar() {
        let dir = std::env::temp_dir().join(format!("r2r_ayikla_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("Cargo.toml"), "[package]\nname = \"orn\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        fs::write(dir.join("src/lib.rs"), "pub fn bir() -> u8 { 1 }\n\n#[cfg(test)]\nmod tests;\n").unwrap();
        fs::write(
            dir.join("src/tests.rs"),
            "struct Ascii;\n\n/// belge\nstruct Turkce { 一: u8 }\n\n#[test]\nfn t() {\n    assert_eq!(crate::bir(), 1);\n    let _ = Turkce { 一: 1 };\n    let x = 2;\n    assert_eq!(x, 2);\n}\n",
        )
        .unwrap();
        let rep = strip_non_ascii_tests(&dir);
        let t = fs::read_to_string(dir.join("src/tests.rs")).unwrap();
        assert_eq!(rep.len(), 1, "{rep:?}");
        assert!(!t.contains("Turkce") && !t.contains("belge"), "{t}");
        assert!(t.contains("struct Ascii;") && t.contains("assert_eq!(crate::bir(), 1);") && t.contains("assert_eq!(x, 2);"), "{t}");
        let _ = fs::remove_dir_all(&dir);
    }
}

/// `use pretty_assertions::assert_eq;`: yalnız hata çıktısını renklendirir, std'nin makrosuyla aynı adı ve anlamı taşır.
/// Rattle'da satır kapanır, test std'ninkiyle açık kalır (quick-xml'in 10 test modülü).
pub(crate) fn drop_pretty_assertions(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut n = 0;
        for f in files {
            let Ok(text) = fs::read_to_string(&f) else { continue };
            let mut new = String::with_capacity(text.len());
            let mut closed = false;
            for line in text.split_inclusive('\n') {
                if line.trim_start().starts_with("use pretty_assertions::") && !line.contains("assert_str_eq") && line.contains(';') && !closed {
                    let indent = &line[..line.len() - line.trim_start().len()];
                    new.push_str(&format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: std'nin makrosu yeter\n"));
                    n += 1;
                }
                closed = line.contains(NOT_RATTLE);
                new.push_str(line);
            }
            if new != text {
                fs::write(&f, new).ok();
            }
        }
        if n > 0 {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            out.push(format!("{}: {n} `use pretty_assertions::..` Rattle'da kapalı, testler std makrosuyla açık", c.name));
        }
    }
    out
}
const NOT_RATTLE: &str = "#[cfg(not(feature = \"rattle\"))]";

/// Rattle'da bulunmayan bir test bağımlılığını (`rand`, `rstest` gibi yalnız `dev-dependencies`'te olan) kullanan
/// `#[cfg(test)]` modülleri Rattle derlemesinde kapatır: öznitelik `#[cfg(all(test, not(feature = "rattle")))]`
/// olur. Rust'taki testler aynen çalışır; Rattle'ın test hedefi bu modüller olmadan derlenir. Kapanan bir test
/// modülünü yoluyla (`tests::random_config`) kullanan başka test modülü de kapanır (base64). Döner: rapor satırları.
pub(crate) fn gate_external_tests(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut dev = dev_only_deps(&c.dir.join("Cargo.toml"));
        if dev.is_empty() {
            continue;
        }
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let (enabled, _, _) = crate::port::default_features(&c.dir);
        // `use` satırları `drop_pretty_assertions`'ta kapandı; yolla çağrılmıyorsa modülü kapatmaya gerek yok.
        let by_path = |f: &PathBuf| {
            fs::read_to_string(f)
                .is_ok_and(|t| t.lines().any(|l| !l.trim_start().starts_with("//") && l.contains("pretty_assertions::") && (l.contains('!') || l.contains("assert_str_eq"))))
        };
        if !files.iter().any(by_path) {
            dev.remove("pretty_assertions");
        }
        let single = files.iter().filter(|f| !crate::is_shell(&f.display().to_string())).map(|f| gate_single_tests(f, &dev)).sum::<usize>();
        if single > 0 {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            out.push(format!("{}: {single} test Rattle derlemesinde kapalı (Rattle'da olmayan test bağımlılığı); modülün kalanı açık", c.name));
        }
        // (dosya, öznitelik satırı, modül adı, içerik)
        let mut mods: Vec<(PathBuf, usize, String, String)> = vec![];
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let Ok(ast) = syn::parse_file(&text) else { continue };
            collect_test_mods(f, &ast.items, &enabled, &mut mods);
        }
        let mut gated: Vec<usize> = vec![];
        loop {
            let names: Vec<String> = gated.iter().map(|&i| mods[i].2.clone()).collect();
            let before = gated.len();
            for (i, (_, _, _, body)) in mods.iter().enumerate() {
                if gated.contains(&i) {
                    continue;
                }
                let open = without_closed_tests(body);
                let uses_dev = dev.iter().any(|d| mentions_crate(&open, d));
                let uses_gated = names.iter().any(|n| path_use(body, n));
                if uses_dev || uses_gated {
                    gated.push(i);
                }
            }
            if gated.len() == before {
                break;
            }
        }
        if gated.is_empty() {
            continue;
        }
        let mut by_file: std::collections::BTreeMap<PathBuf, Vec<usize>> = Default::default();
        for &i in &gated {
            by_file.entry(mods[i].0.clone()).or_default().push(mods[i].1);
        }
        for (f, lines) in &by_file {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            for &l in lines {
                if let Some(line) = ls.get_mut(l - 1) {
                    if line.contains("#[cfg(test)]") {
                        *line = line.replacen("#[cfg(test)]", "#[cfg(all(test, not(feature = \"rattle\")))] // rattle-tr: Rattle'da olmayan test bağımlılığı", 1);
                    } else if let Some(a) = line.find("#[cfg(")
                        && let Some(b) = line.rfind(")]")
                        && b > a + 6
                    {
                        // `#[cfg(all(test, feature = "ascii"))]` gibi bileşik koşul (winnow).
                        let cond = line[a + 6..b].to_string();
                        line.replace_range(a..b + 2, &format!("#[cfg(all({cond}, not(feature = \"rattle\")))] // rattle-tr: Rattle'da olmayan test bağımlılığı"));
                    }
                }
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
        }
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        let mut names: Vec<String> = gated.iter().map(|&i| format!("{}", mods[i].0.strip_prefix(root).unwrap_or(&mods[i].0).display())).collect();
        names.sort();
        names.dedup();
        out.push(format!(
            "{}: {} test modülü Rattle derlemesinde kapalı (Rattle'da olmayan test bağımlılığı: {}) — {}",
            c.name,
            gated.len(),
            {
                let mut d: Vec<&String> = dev.iter().collect();
                d.sort();
                d.into_iter().cloned().collect::<Vec<_>>().join(", ")
            },
            names.join(", ")
        ));
    }
    out
}

fn external_tests(text: &str, which: &dyn Fn(&syn::ItemFn) -> bool) -> Vec<std::ops::Range<usize>> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    crate::dilim::items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        if let syn::Item::Fn(f) = i
            // `#[cfg(test)]` yardımcısı da (flate2'nin `random_bytes`'ı): açık kalırsa test hedefi derlenmez.
            && f.attrs.iter().any(|a| a.path().is_ident("test") || a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test")))
            && which(f)
        {
            out.push(syn::spanned::Spanned::span(f).byte_range());
        }
    }
    out
}

fn blanked(text: &str, ranges: &[std::ops::Range<usize>]) -> String {
    let mut t = text.to_string();
    for r in ranges.iter().rev() {
        t.replace_range(r.clone(), "");
    }
    t
}

/// Bağımlılığı yalnız birkaç `#[test]` anıyorsa (smallvec'in `test_serde`'si) onlar kapanır, modülün kalanı çalışır.
fn gate_single_tests(file: &Path, dev: &HashSet<String>) -> usize {
    let Ok(text) = fs::read_to_string(file) else { return 0 };
    let found = external_tests(&text, &|f| !crate::uyum::off_in_rattle(&f.attrs) && dev.iter().any(|d| mentions_crate(&text[syn::spanned::Spanned::span(f).byte_range()], d)));
    // Belgedeki örnek (`//! use futures::..`) kullanım değildir.
    let rest = code_only(&blanked(&text, &found));
    if found.is_empty() || dev.iter().any(|d| mentions_crate(&rest, d)) {
        return 0;
    }
    let edits = found.iter().map(|r| (r.start..r.start, format!("{NOT_RATTLE} // rattle-tr: Rattle'da olmayan test bağımlılığı\n"))).collect();
    fs::write(file, crate::soyut::apply(&text, edits)).ok();
    found.len()
}

fn without_closed_tests(body: &str) -> String {
    blanked(body, &external_tests(body, &|f| crate::uyum::off_in_rattle(&f.attrs)))
}

/// Yalnız `dev-dependencies`'te olan bağımlılıkların koddaki adları.
fn dev_only_deps(manifest: &Path) -> HashSet<String> {
    let Some(doc) = fs::read_to_string(manifest).ok().and_then(|m| m.parse::<toml::Table>().ok()) else {
        return HashSet::new();
    };
    fn keys(t: &toml::Table, section: &str, out: &mut HashSet<String>) {
        if let Some(d) = t.get(section).and_then(|v| v.as_table()) {
            out.extend(d.keys().map(|k| k.replace('-', "_")));
        }
        if let Some(targets) = t.get("target").and_then(|v| v.as_table()) {
            for cfg in targets.values().filter_map(|v| v.as_table()) {
                if let Some(d) = cfg.get(section).and_then(|v| v.as_table()) {
                    out.extend(d.keys().map(|k| k.replace('-', "_")));
                }
            }
        }
    }
    let (mut dev, mut normal) = (HashSet::new(), HashSet::new());
    keys(&doc, "dev-dependencies", &mut dev);
    keys(&doc, "dependencies", &mut normal);
    &dev - &normal
}

/// Rattle derlemesinde kapalı öğe (kapalı özellik ya da hedef): içeriği sayılmaz (smallvec'in `serde` testi).
fn item_off(item: &syn::Item, enabled: &[String]) -> bool {
    let attrs: &[syn::Attribute] = match item {
        syn::Item::Fn(i) => &i.attrs,
        syn::Item::Mod(i) => &i.attrs,
        syn::Item::Impl(i) => &i.attrs,
        syn::Item::Use(i) => &i.attrs,
        syn::Item::Struct(i) => &i.attrs,
        syn::Item::Enum(i) => &i.attrs,
        syn::Item::Const(i) => &i.attrs,
        syn::Item::Static(i) => &i.attrs,
        syn::Item::Macro(i) => &i.attrs,
        syn::Item::Trait(i) => &i.attrs,
        syn::Item::Type(i) => &i.attrs,
        _ => &[],
    };
    attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().ok().and_then(|m| crate::cfg_value(&m, enabled)) == Some(false))
}

fn live_text(items: &[syn::Item], enabled: &[String]) -> String {
    items.iter().filter(|i| !item_off(i, enabled)).map(|i| quote::ToTokens::to_token_stream(i).to_string()).collect::<Vec<_>>().join("\n")
}

fn collect_test_mods(file: &Path, items: &[syn::Item], enabled: &[String], out: &mut Vec<(PathBuf, usize, String, String)>) {
    for item in items {
        let syn::Item::Mod(m) = item else { continue };
        // Rattle'da kendi yerine koyduğumuz yardımcı.
        if m.ident == crate::esanli::NAME {
            continue;
        }
        let test_attr = m.attrs.iter().find(|a| {
            let t = quote::ToTokens::to_token_stream(*a).to_string().replace(' ', "");
            // `#[cfg(test)]` ya da `#[cfg(all(test, ..))]` (winnow'un `all(test, feature = "ascii")`'i).
            t == "#[cfg(test)]" || t.starts_with("#[cfg(all(test,")
        });
        if let Some(attr) = test_attr {
            let body = match &m.content {
                Some((_, inner)) => live_text(inner, enabled),
                None => {
                    let t = mod_file_text(file, m);
                    match syn::parse_file(&t) {
                        Ok(f) => live_text(&f.items, enabled),
                        Err(_) => t,
                    }
                }
            };
            out.push((file.to_path_buf(), attr.span().start().line, m.ident.to_string(), body));
        } else if let Some((_, inner)) = &m.content {
            collect_test_mods(file, inner, enabled, out);
        }
    }
}

fn mod_file_text(file: &Path, m: &syn::ItemMod) -> String {
    let here = file.parent().unwrap_or(Path::new("."));
    let path_attr = m.attrs.iter().find_map(|a| match &a.meta {
        syn::Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(here.join(s.value())),
            _ => None,
        },
        _ => None,
    });
    let stem = file.file_stem().and_then(|x| x.to_str()).unwrap_or("");
    let base = if matches!(stem, "lib" | "main" | "mod") { here.to_path_buf() } else { here.join(stem) };
    let name = m.ident.to_string();
    let candidates = match path_attr {
        Some(p) => vec![p],
        None => vec![base.join(format!("{name}.rs")), base.join(&name).join("mod.rs")],
    };
    candidates.iter().find_map(|c| fs::read_to_string(c).ok()).unwrap_or_default()
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `name` tek başına bir ad olarak geçiyor mu; geçtiği her yerin hemen sonrasındaki metinle.
pub(crate) fn word_hits<'a>(text: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
    let mut v = vec![];
    let mut from = 0;
    while let Some(i) = text[from..].find(name) {
        let s = from + i;
        let e = s + name.len();
        let before_ok = text[..s].chars().next_back().is_none_or(|c| !is_ident_char(c));
        let after_ok = text[e..].chars().next().is_none_or(|c| !is_ident_char(c));
        if before_ok && after_ok {
            v.push((&text[..s], &text[e..]));
        }
        from = e;
    }
    v
}

/// Kod bir crate'i kullanıyor mu: `rand::..`, `use rand`, `#[rstest]`, `extern crate rand`.
fn mentions_crate(text: &str, name: &str) -> bool {
    word_hits(text, name).into_iter().any(|(before, after)| {
        let b = before.trim_end();
        after.trim_start().starts_with("::") || b.ends_with("use") || b.ends_with("crate") || b.ends_with("#[") || (b.ends_with('[') && b[..b.len() - 1].trim_end().ends_with('#'))
    })
}

/// Bir modülün yolla kullanılması: `tests::random_config`, `crate::tests::x`.
fn path_use(text: &str, name: &str) -> bool {
    word_hits(text, name).into_iter().any(|(_, after)| after.trim_start().starts_with("::"))
}

#[cfg(test)]
mod dis_test_testleri {
    #[test]
    fn crate_kullanimi_bulunur() {
        assert!(super::mentions_crate("use rand::Rng;", "rand"));
        assert!(super::mentions_crate("let r = rand :: rng();", "rand"));
        assert!(super::mentions_crate("#[rstest]\nfn f() {}", "rstest"));
        assert!(super::mentions_crate("# [rstest] fn f () { }", "rstest"));
        assert!(!super::mentions_crate("let random = 1; fn rand_like() {}", "rand"));
        assert!(super::path_use("use crate::tests::random_config;", "tests"));
        assert!(super::path_use("tests::x()", "tests"));
        assert!(!super::path_use("fn tests() {}", "tests"));
    }
}

/// `cfg_select! { .. }` işlemci komutu kullanan bir modülü (`mod sse2;`, içinde `::arch::`) seçebiliyorsa,
/// başına `feature = "rattle" => { <yedek kolun içeriği> }` kolu eklenir: Rattle bu komutları vermiyor, yedek
/// (`_ =>`) kol komutsuz genel uygulamadır (hashbrown'ın `control/group`'u). Rust'ta seçim değişmez.
pub(crate) fn gate_arch_select(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let Some(new) = add_rattle_arm(f, &text) else { continue };
            let _ = fs::write(f, new);
            touched = true;
            out.push(format!("{} {}: `cfg_select!` Rattle'da işlemci komutsuz yedek kolu seçer", c.name, f.strip_prefix(root).unwrap_or(f).display()));
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Eşleşen kapanan süslü parantezin konumu (`open` bir `{`'nin konumu).
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, ch) in text[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn add_rattle_arm(file: &Path, text: &str) -> Option<String> {
    let here = file.parent().unwrap_or(Path::new("."));
    let stem = file.file_stem().and_then(|x| x.to_str()).unwrap_or("");
    let base = if matches!(stem, "lib" | "main" | "mod") { here.to_path_buf() } else { here.join(stem) };
    let mut result = text.to_string();
    let mut changed = false;
    let mut from = 0;
    while let Some(i) = result[from..].find("cfg_select! {") {
        let start = from + i;
        // Satır başında (öğe olarak) çağrılan makro; `macro_rules! cfg_select` tanımı değil.
        let line_start = result[..start].rfind('\n').map_or(0, |p| p + 1);
        let open = start + "cfg_select! ".len();
        let Some(close) = matching_brace(&result, open) else { break };
        from = close;
        if !result[line_start..start].trim().is_empty() {
            continue;
        }
        let body = &result[open + 1..close];
        if body.contains("feature = \"rattle\"") {
            continue;
        }
        // Kollardaki `mod ad;` bildirimleri işlemci komutu kullanıyor mu?
        let arch_mod = body.split("mod ").skip(1).any(|rest| {
            let name: String = rest.chars().take_while(|ch| is_ident_char(*ch)).collect();
            !name.is_empty()
                && rest[name.len()..].trim_start().starts_with(';')
                && [base.join(format!("{name}.rs")), base.join(&name).join("mod.rs")]
                    .iter()
                    .find_map(|p| fs::read_to_string(p).ok())
                    .is_some_and(|t| t.contains("::arch::") || t.contains("core::arch") || t.contains("std::arch"))
        });
        if !arch_mod {
            continue;
        }
        // Yedek kol: `_ => { .. }`.
        let Some(fb) = body.find("_ =>") else { continue };
        let Some(fb_open_rel) = body[fb..].find('{') else { continue };
        let fb_open = open + 1 + fb + fb_open_rel;
        let Some(fb_close) = matching_brace(&result, fb_open) else { continue };
        let fallback = result[fb_open..=fb_close].to_string();
        let indent: String = result[open + 1..].lines().nth(1).map(|l| l.chars().take_while(|c| c.is_whitespace()).collect()).unwrap_or_else(|| "    ".into());
        let arm = format!("\n{indent}// rattle-tr: Rattle işlemci komutlarını (SSE2/NEON) vermiyor; yedek kol seçilir.\n{indent}feature = \"rattle\" => {fallback}");
        result.insert_str(open + 1, &arm);
        changed = true;
        from = close + arm.len();
    }
    changed.then_some(result)
}

/// Öğe düzeyindeki `cfg_select! { koşul => { öğeler } .. _ => { .. } }` düz `#[cfg(..)]` öğelerine açılır: Rattle
/// bu makroyu tanımıyor (Rust 1.95'in makrosu; parking_lot_core). Kol i'nin öğeleri
/// `#[cfg(all(koşul_i, not(any(önceki koşullar))))]` alır, `_` kolu `#[cfg(not(any(hepsi)))]`; Rust'ta seçim aynı.
/// Kollar satır satır yazılmış olmalı (`koşul => {` satır sonunda, `}` kendi satırında); değilse dokunulmaz.
pub(crate) fn expand_cfg_select(root: &Path) -> Vec<String> {
    // `cfg_if!` (cfg-if crate) da aynı biçimde açılır; iç içe olanlar dıştakinin koşuluyla birleşir.
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(mut text) = fs::read_to_string(f) else { continue };
            if !text.contains("cfg_select!") && !text.contains("cfg_if!") {
                continue;
            }
            let mut n = 0;
            // Her turda ilk açılabilen makro açılır; dosya yeniden ayrıştırılır.
            loop {
                let Ok(ast) = syn::parse_file(&text) else { break };
                let Some(new) = ast.items.iter().find_map(|it| expand_one(&text, it)) else { break };
                text = new;
                n += 1;
            }
            if n > 0 {
                let _ = fs::write(f, &text);
                out.push(format!("{} {}: {n} `cfg_select!`/`cfg_if!` düz `cfg` öğelerine açıldı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
    }
    out
}

fn expand_one(text: &str, item: &syn::Item) -> Option<String> {
    let syn::Item::Macro(m) = item else { return None };
    let kind = m.mac.path.segments.last()?.ident.to_string();
    if !(kind == "cfg_select" || kind == "cfg_if") || m.ident.is_some() {
        return None;
    }
    // Dıştaki `#[cfg(..)]`'ler (iç içe `cfg_if!` açılınca gelir) her kola eklenir; başka öznitelik varsa dokunulmaz.
    let mut outer: Vec<String> = vec![];
    for a in &m.attrs {
        if !a.path().is_ident("cfg") {
            return None;
        }
        outer.push(quote::ToTokens::to_token_stream(&a.parse_args::<syn::Meta>().ok()?).to_string());
    }
    let lines: Vec<&str> = text.lines().collect();
    let head = m.mac.path.span().start().line; // `cfg_if! {` satırı
    let first = m.attrs.first().map_or(head, |a| a.span().start().line);
    let close = m.mac.delimiter.span().close().start().line;
    // `cfg_if! {` ya da `cfg_if!(` .. `}` / `);` (getrandom'ın `error.rs`'i).
    let head_ok = lines.get(head - 1)?.trim_end().ends_with('{') || lines.get(head - 1)?.trim_end().ends_with('(');
    let close_line = lines.get(close - 1)?.trim();
    if !head_ok || !(close_line == "}" || close_line == ");" || close_line == ")") {
        return None;
    }
    let arms: Vec<(Option<syn::Meta>, Vec<syn::Item>, proc_macro2::Group)> = if kind == "cfg_select" {
        let parsed = crate::select_arms(&m.mac.tokens)?;
        let groups: Vec<proc_macro2::Group> = m
            .mac
            .tokens
            .clone()
            .into_iter()
            .filter_map(|t| match t {
                proc_macro2::TokenTree::Group(g) if g.delimiter() == proc_macro2::Delimiter::Brace => Some(g),
                _ => None,
            })
            .collect();
        if groups.len() != parsed.len() {
            return None;
        }
        parsed.into_iter().zip(groups).map(|((c, i), g)| (c, i, g)).collect()
    } else {
        if_arms(&m.mac.tokens)?
    };
    let cond_str = |c: &syn::Meta| quote::ToTokens::to_token_stream(c).to_string();
    let mut prev: Vec<String> = vec![];
    let mut out: Vec<String> = lines[..first - 1].iter().map(|l| l.to_string()).collect();
    let mut cursor = head; // işlenmiş son satır (1 tabanlı)
    for (cond, items, g) in &arms {
        let open = g.span_open().start().line;
        let end = g.span_close().start().line;
        if !lines.get(open - 1)?.trim_end().ends_with('{') || !lines.get(end - 1)?.trim_start().starts_with('}') || open < cursor {
            return None;
        }
        // Kol başlığı bölgesi (`koşul => {`, `} else if #[cfg(..)] {`): yalnız yorumlar kalır.
        if cursor + 1 < open {
            for l in &lines[cursor..open - 1] {
                if l.trim_start().starts_with("//") {
                    out.push(l.to_string());
                }
            }
        }
        let own = match cond {
            Some(c) => {
                let me = cond_str(c);
                let s = if prev.is_empty() { me.clone() } else { format!("all({me}, not(any({})))", prev.join(", ")) };
                prev.push(me);
                s
            }
            None if prev.is_empty() => String::new(),
            None => format!("not(any({}))", prev.join(", ")),
        };
        let mut parts = outer.clone();
        if !own.is_empty() {
            parts.push(own);
        }
        let cfg = match parts.len() {
            0 => None,
            1 => Some(parts[0].clone()),
            _ => Some(format!("all({})", parts.join(", "))),
        };
        // Gövde: her öğenin ilk satırının (öznitelikleri dahil) önüne `#[cfg(..)]`.
        let starts: HashSet<usize> = items.iter().map(|i| lines_of(i).0).collect();
        for ln in open + 1..end {
            if starts.contains(&ln)
                && let Some(cfg) = &cfg
            {
                let l = lines[ln - 1];
                let indent: String = l.chars().take_while(|c| c.is_whitespace()).collect();
                out.push(format!("{indent}#[cfg({cfg})]"));
            }
            out.push(lines[ln - 1].to_string());
        }
        cursor = end;
    }
    if cursor + 1 < close {
        for l in &lines[cursor..close - 1] {
            if l.trim_start().starts_with("//") {
                out.push(l.to_string());
            }
        }
    }
    out.extend(lines[close..].iter().map(|l| l.to_string()));
    Some(out.join("\n") + "\n")
}

/// `cfg_if! { if #[cfg(a)] { .. } else if #[cfg(b)] { .. } else { .. } }` kolları.
fn if_arms(tokens: &TokenStream) -> Option<Vec<(Option<syn::Meta>, Vec<syn::Item>, proc_macro2::Group)>> {
    let toks: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut arms = vec![];
    let mut i = 0;
    let is_ident = |t: Option<&TokenTree>, w: &str| matches!(t, Some(TokenTree::Ident(id)) if id == w);
    loop {
        // `if #[cfg(..)] { .. }`
        if !is_ident(toks.get(i), "if") {
            return None;
        }
        let Some(TokenTree::Punct(p)) = toks.get(i + 1) else { return None };
        if p.as_char() != '#' {
            return None;
        }
        let Some(TokenTree::Group(attr)) = toks.get(i + 2) else { return None };
        let cfg: syn::Meta = syn::parse2(attr.stream()).ok()?;
        let syn::Meta::List(list) = cfg else { return None };
        if !list.path.is_ident("cfg") {
            return None;
        }
        let cond: syn::Meta = syn::parse2(list.tokens).ok()?;
        let Some(TokenTree::Group(body)) = toks.get(i + 3) else { return None };
        arms.push((Some(cond), syn::parse2::<syn::File>(body.stream()).ok()?.items, body.clone()));
        i += 4;
        if i >= toks.len() {
            return Some(arms);
        }
        if !is_ident(toks.get(i), "else") {
            return None;
        }
        i += 1;
        if let Some(TokenTree::Group(body)) = toks.get(i) {
            arms.push((None, syn::parse2::<syn::File>(body.stream()).ok()?.items, body.clone()));
            return (i + 1 == toks.len()).then_some(arms);
        }
    }
}

#[cfg(test)]
mod cfg_select_testleri {
    #[test]
    fn kollar_cfg_ogelerine_acilir() {
        let dir = std::env::temp_dir().join(format!("r2r_cs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"cs\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        let src = "// baş\ncfg_select! {\n    // linux kolu\n    any(target_os = \"linux\", target_os = \"android\") => {\n        #[path = \"linux.rs\"]\n        mod imp;\n    }\n    all(\n        windows,\n        feature = \"a\",\n    ) => {\n        #[path = \"win.rs\"]\n        mod imp;\n        pub fn ek() {}\n    }\n    _ => {\n        #[path = \"gen.rs\"]\n        mod imp;\n    }\n}\n\npub use imp::f;\n";
        std::fs::write(dir.join("src/lib.rs"), src).unwrap();
        for n in ["linux", "win", "gen"] {
            std::fs::write(dir.join(format!("src/{n}.rs")), "pub fn f() {}\n").unwrap();
        }
        let r = super::expand_cfg_select(&dir);
        assert_eq!(r.len(), 1, "{r:?}");
        let got = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert!(!got.contains("cfg_select!"), "{got}");
        assert!(got.contains("// linux kolu"));
        assert!(got.contains("#[cfg(any (target_os = \"linux\" , target_os = \"android\"))]\n        #[path = \"linux.rs\"]"), "{got}");
        assert_eq!(got.matches("not (any").count() + got.matches("not(any").count(), 3, "{got}");
        assert!(got.contains("pub use imp::f;"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `impl Trait for OsStr` (ya da `Path`, `CStr`): Rattle'da bunlar tip değil, yalnız `&` biçimleri var. Rattle
/// derlemesinde impl, aynı gövdeyle `&'r2r OsStr` için yazılır; Rust'taki impl aynen kalır (clap_lex'in
/// `OsStrExt`'i, thiserror'ın `AsDisplay`'i). Gövde `Self`'i değer tipi olarak (`&Self`, `-> Self`) kullanıyorsa
/// anlam değişeceği için dokunulmaz; `Self::Unit` gibi ilişkili adlar sorun değil.
pub(crate) fn rewrite_unsized_impls(root: &Path) -> Vec<String> {
    let mut out = checked_unsized(root, false);
    out.extend(checked_unsized(root, true));
    out
}

/// Crate crate yazar ve Rust'ta dener. Derlenmezse (ikiz Rust'ta genel `impl<T: ?Sized> .. for &T` ile çakışıyor:
/// thiserror'ın `AsDisplay`'i; ya da mühürlü trait onu bulamıyor) ikizler yalnız Rattle'da kalır
/// (`not(r2r_rustc)`; Rattle'da `&Path` ayrı tip, çakışma yok). O da olmazsa geri alınır.
fn checked_unsized(root: &Path, dyn_mode: bool) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let before: Vec<(PathBuf, String)> = files.iter().filter_map(|f| fs::read_to_string(f).ok().map(|t| (f.clone(), t))).collect();
        let manifest = fs::read_to_string(c.dir.join("Cargo.toml")).ok();
        let got = unsized_impls_in(&c.dir, root, dyn_mode);
        if got.is_empty() {
            continue;
        }
        if crate::sabit::checks_ok(root, &c.pkg) {
            out.extend(got);
            continue;
        }
        for (f, old) in &before {
            if let Ok(t) = fs::read_to_string(f)
                && t != *old
            {
                fs::write(f, rattle_only_twins(&t)).ok();
            }
        }
        crate::sistem::ensure_check_cfg(&c.dir.join("Cargo.toml"));
        if crate::sabit::checks_ok(root, &c.pkg) {
            out.extend(got.into_iter().map(|g| format!("{g} (yalnız Rattle'da: Rust'ta genel impl'le çakışıyor)")));
            continue;
        }
        for (f, t) in &before {
            fs::write(f, t).ok();
        }
        if let Some(m) = &manifest {
            fs::write(c.dir.join("Cargo.toml"), m).ok();
        }
        out.push(format!("{}: boyutsuz tip/`dyn` impl'inin referans ikizi derlenmedi, dokunulmadı", c.name));
    }
    out
}

/// Ikizleri yalnız Rattle'a alır: ikizin `#[cfg(feature = "rattle")]`'ı `not(r2r_rustc)` ile, asıl impl'in
/// `#[cfg(not(feature = "rattle"))]`'ı `r2r_rustc` ile genişler.
fn rattle_only_twins(text: &str) -> String {
    let mut ls: Vec<String> = text.lines().map(String::from).collect();
    let marks: Vec<usize> = ls
        .iter()
        .enumerate()
        .filter(|(_, l)| l.contains("rattle-tr: Rattle'da `") && l.contains("yalnız referans biçimiyle var") || l.contains("rattle-tr: Rattle `dyn` tipi için impl istemiyor"))
        .map(|(i, _)| i)
        .collect();
    for k in marks {
        if ls.get(k + 1).is_some_and(|l| l.trim() == "#[cfg(feature = \"rattle\")]") {
            ls[k + 1] = ls[k + 1].replace("#[cfg(feature = \"rattle\")]", "#[cfg(all(feature = \"rattle\", not(r2r_rustc)))]");
        }
        if let Some(j) = (0..k).rev().find(|&j| ls[j].trim() == "#[cfg(not(feature = \"rattle\"))]") {
            ls[j] = ls[j].replace("#[cfg(not(feature = \"rattle\"))]", "#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]");
        }
    }
    ls.join("\n") + "\n"
}

/// Yorumsuz metin (belgedeki `struct Path` sayılmasın).
fn code_only(text: &str) -> String {
    text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// Tek crate (`dir`) için; `dyn_mode`: yalnız `dyn` impl'leri, değilse yalnız `OsStr/Path/CStr`.
fn unsized_impls_in(dir: &Path, root: &Path, dyn_mode: bool) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter().filter(|c| c.dir == dir) {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        let own: HashSet<String> = files.iter().filter_map(|f| fs::read_to_string(f).ok()).flat_map(|t| crate::uyum::own_unsized_names(&code_only(&t))).collect();
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !["OsStr", "Path", "CStr", "dyn"].iter().any(|t| text.contains(&format!("for {t}")) || text.contains(&format!("::{t} "))) {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut found = UnsizedImpls(vec![]);
            syn::visit::Visit::visit_file(&mut found, &ast);
            found.0.retain(|(_, _, ty)| (ty == "dyn") == dyn_mode);
            // Crate'in kendi `Path`'i (syn): std'ninki değil, boyutu var, impl'i olduğu gibi kalır.
            if !crate::uyum::names_std_unsized(&text) {
                found.0.retain(|(_, _, ty)| !own.contains(ty.rsplit("::").next().unwrap_or(ty)));
            }
            if found.0.is_empty() {
                continue;
            }
            // Aynı trait'in her tipe uygulanan impl'i (`impl<'a, T: Error + 'a> AsDynError<'a> for T`): Rattle'da
            // `&dyn Error` de `Error` olduğundan `&dyn` ikizi onunla çakışır (thiserror) — ikiz yazılmaz, `dyn` impl'i
            // Rattle'da yalnız kapanır (işini genel impl görür).
            let blanket: HashSet<String> = ast
                .items
                .iter()
                .filter_map(|it| {
                    let syn::Item::Impl(im) = it else { return None };
                    let (_, path, _) = im.trait_.as_ref()?;
                    let syn::Type::Path(tp) = &*im.self_ty else { return None };
                    let id = tp.path.get_ident()?;
                    im.generics.type_params().any(|g| g.ident == *id).then(|| path.segments.last().map(|s| s.ident.to_string())).flatten()
                })
                .collect();
            let by_ref: HashSet<String> = ast
                .items
                .iter()
                .filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None })
                .filter(|i| matches!(*i.self_ty, syn::Type::Reference(_)))
                .map(|i| impl_key(i, true))
                .collect();
            let lines: Vec<&str> = text.lines().collect();
            let mut ls: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            let mut n = 0;
            // Sondan başa: satır numaraları kaymasın.
            found.0.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
            for (start, end, ty) in found.0 {
                let block: Vec<String> = lines[start - 1..end].iter().map(|l| l.to_string()).collect();
                if ty == "dyn" {
                    let head = block.join("\n");
                    let head = &head[..head.find('{').unwrap_or(head.len())];
                    let tr_name = head
                        .rfind(" for dyn")
                        .and_then(|p| head[..p].split(|c: char| !(c.is_alphanumeric() || c == '_')).rfind(|w| !w.is_empty() && w.chars().next().is_some_and(|c| c.is_uppercase())));
                    if let Some(name) = tr_name
                        && blanket.contains(name)
                    {
                        let indent: String = lines[start - 1].chars().take_while(|c| c.is_whitespace()).collect();
                        let mut new = vec![
                            format!("{indent}// rattle-tr: Rattle'da `&dyn` ikizi genel impl'le çakışır; işini genel impl görür (rust2rattle)."),
                            format!("{indent}#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]"),
                        ];
                        new.extend(block);
                        ls.splice(start - 1..end, new);
                        n += 1;
                        continue;
                    }
                }
                // `impl PartialEq<Str> for &'_ OsStr` zaten yazılmışsa ikiz onunla aynı olur (clap_builder): yalnız kapanır.
                if ty != "dyn" && syn::parse_str::<syn::ItemImpl>(&block.join("\n")).is_ok_and(|i| by_ref.contains(&impl_key(&i, false))) {
                    let indent: String = lines[start - 1].chars().take_while(|c| c.is_whitespace()).collect();
                    let mut new = vec![format!("{indent}#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]")];
                    new.extend(block);
                    ls.splice(start - 1..end, new);
                    n += 1;
                    continue;
                }
                let Some(copy) = ref_impl(&block, &ty) else { continue };
                let indent: String = lines[start - 1].chars().take_while(|c| c.is_whitespace()).collect();
                let mut new = vec![format!("{indent}#[cfg(not(feature = \"rattle\"))]")];
                new.extend(block);
                new.push(if ty == "dyn" {
                    format!("{indent}// rattle-tr: Rattle `dyn` tipi için impl istemiyor, referansı için istiyor; impl onun için.")
                } else {
                    format!("{indent}// rattle-tr: Rattle'da `{ty}` yalnız referans biçimiyle var; impl onun için.")
                });
                new.push(format!("{indent}#[cfg(feature = \"rattle\")]"));
                new.extend(copy);
                ls.splice(start - 1..end, new);
                n += 1;
            }
            if n > 0 {
                let _ = fs::write(f, ls.join("\n") + "\n");
                touched = true;
                out.push(format!("{} {}: {n} `impl .. for OsStr/Path/CStr/dyn ..` Rattle'da referans biçimi için yazıldı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Trait ve tip; `inner`: başvurunun gösterdiği tip.
fn impl_key(i: &syn::ItemImpl, inner: bool) -> String {
    let ty = match &*i.self_ty {
        syn::Type::Reference(r) if inner => quote::ToTokens::to_token_stream(&r.elem),
        t => quote::ToTokens::to_token_stream(t),
    };
    let tr = i.trait_.as_ref().map(|t| quote::ToTokens::to_token_stream(&t.1).to_string()).unwrap_or_default();
    format!("{tr} for {ty}")
}

/// (ilk satır öznitelikler dahil, son satır, tipin adı) — yalnız öğe düzeyindeki impl'ler.
struct UnsizedImpls(Vec<(usize, usize, String)>);

impl<'ast> syn::visit::Visit<'ast> for UnsizedImpls {
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        // `impl Tr for dyn X + '_`: Rattle `dyn` için impl istemiyor, referansı için istiyor (serde'nin
        // `impl Display for dyn Expected`); ikizi `&'r2r (dyn X + '_)` için.
        if i.trait_.is_some()
            && !crate::uyum::off_in_rattle(&i.attrs)
            && matches!(&*i.self_ty, syn::Type::TraitObject(_))
            // Yalnız ömür parametreleri (thiserror'ın `impl<'a> AsDynError<'a> for dyn Error + 'a`'sı).
            && i.generics.params.iter().all(|p| matches!(p, syn::GenericParam::Lifetime(_)))
        {
            let start = i.attrs.first().map_or(i.span().start().line, |a| a.span().start().line);
            let start = start.min(i.impl_token.span.start().line);
            self.0.push((start, i.span().end().line, "dyn".to_string()));
            return;
        }
        if i.trait_.is_some()
            && !crate::uyum::off_in_rattle(&i.attrs)
            && let syn::Type::Path(tp) = &*i.self_ty
            && tp.qself.is_none()
            && let Some(last) = tp.path.segments.last()
            && ["OsStr", "Path", "CStr"].contains(&last.ident.to_string().as_str())
            && last.arguments.is_empty()
        {
            let body: String = i.items.iter().map(|it| quote::ToTokens::to_token_stream(it).to_string()).collect();
            // `Self ::` dışında `Self` geçmesin.
            let value_self = crate::ayikla::word_hits(&body, "Self").into_iter().any(|(_, after)| !after.trim_start().starts_with("::"));
            if !value_self {
                let start = i.attrs.first().map_or(i.span().start().line, |a| a.span().start().line);
                let start = start.min(i.impl_token.span.start().line);
                self.0.push((start, i.span().end().line, quote::ToTokens::to_token_stream(&tp.path).to_string().replace(' ', "")));
            }
        }
    }
}

/// Impl bloğunun `&'r2r T` için kopyası: başlıkta `impl` → `impl<'r2r, ..>`, `for T` → `for &'r2r T`.
fn ref_impl(block: &[String], ty: &str) -> Option<Vec<String>> {
    if ty == "dyn" {
        return dyn_ref_impl(block);
    }
    let text = block.join("\n");
    let brace = text.find('{')?;
    let (head, body) = text.split_at(brace);
    let at = head.find("impl")?;
    let mut h = head.to_string();
    let after = &h[at + 4..];
    if after.starts_with('<') {
        h.replace_range(at..at + 5, "impl<'r2r, ");
    } else {
        h.replace_range(at..at + 4, "impl<'r2r>");
    }
    let pat = format!("for {ty}");
    let pos = h.rfind(&pat)?;
    h.replace_range(pos..pos + pat.len(), &format!("for &'r2r {ty}"));
    Some(format!("{h}{body}").lines().map(String::from).collect())
}

/// `impl Tr for dyn X + '_ {..}` → `impl<'r2r> Tr for &'r2r (dyn X + '_) {..}`; gövdede değer olarak geçen
/// `self` (`X::m(self, ..)`) `*self` olur (yöntem çağrısı `self.m()` kendiliğinden açılır).
fn dyn_ref_impl(block: &[String]) -> Option<Vec<String>> {
    let text = block.join("\n");
    let brace = text.find('{')?;
    let (head, body) = text.split_at(brace);
    let at = head.find("impl")?;
    let pos = head.rfind("for dyn")?;
    let end = head.find(" where").filter(|w| *w > pos).unwrap_or(head.trim_end().len());
    let obj = head[pos + 4..end].trim();
    let generics = &head[at + 4..pos];
    let generics = match generics.strip_prefix('<') {
        Some(rest) => format!("<'r2r, {rest}"),
        None => format!("<'r2r>{generics}"),
    };
    let h = format!("{}impl{generics} for &'r2r ({obj}){}", &head[..at], &head[end..]);
    let body = body.replace("(self,", "(*self,").replace("(self)", "(*self)");
    // Gövdesi yalnız `self` olan yöntem (`fn as_dyn_error(&self) -> &dyn Error { self }`): değer `*self`.
    let body: String = body.lines().map(|l| if l.trim() == "self" { l.replace("self", "*self") } else { l.to_string() }).collect::<Vec<_>>().join("\n");
    Some(format!("{h}{body}").lines().map(String::from).collect())
}

/// `self as *mut _` / `self as *const _`: Rattle hedef tipi çıkaramıyor (smallvec'in `drain`'i); `self` bir
/// `&mut Self`/`&Self` olduğundan hedef `Self`'tir. Rust'ta aynı tip, aynı kod.
pub(crate) fn type_self_casts(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let mut t = text.clone();
            let mut n = 0;
            for (from, to) in [("self as *mut _", "self as *mut Self"), ("self as *const _", "self as *const Self")] {
                let hits = word_hits(&t, "self").into_iter().filter(|(_, after)| after.starts_with(&from[4..])).count();
                if hits > 0 {
                    // Yalnız tam `self` sözcüğü (`myself as *mut _` değil).
                    let mut res = String::with_capacity(t.len());
                    let mut rest = t.as_str();
                    while let Some(i) = rest.find(from) {
                        let ok = rest[..i].chars().next_back().is_none_or(|ch| !is_ident_char(ch)) && rest[i + from.len()..].chars().next().is_none_or(|ch| !is_ident_char(ch));
                        res.push_str(&rest[..i]);
                        res.push_str(if ok { to } else { from });
                        n += ok as usize;
                        rest = &rest[i + from.len()..];
                    }
                    res.push_str(rest);
                    t = res;
                }
            }
            if n > 0 {
                let _ = fs::write(f, t);
                out.push(format!("{} {}: {n} `self as *mut _` hedefi `Self` yazıldı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
    }
    out
}

/// İşlemci komutlu kollar yerine yazılımla yazılmış yolu seçtiren derleme ayarları (normalde `RUSTFLAGS`'e
/// `--cfg` ile verilir): `<ad>_backend = "soft"` (chacha20, sha2 …), `<ad>_force_soft` (aes, polyval …). Rattle
/// derlemesinde bunlar açık sayılır: koşul `any(<o>, feature = "rattle")` olur. Rust derlemesi değişmez.
pub(crate) fn force_soft_backends(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        // Önce adayları topla: `x_backend = "soft"`/`"portable"`, `x_force_soft`.
        let mut cfgs: Vec<String> = vec![];
        for f in &files {
            let Ok(t) = fs::read_to_string(f) else { continue };
            for (i, _) in t.match_indices("_backend") {
                let start = t[..i].rfind(|ch: char| !is_ident_char(ch)).map_or(0, |p| p + 1);
                let name = &t[start..i + "_backend".len()];
                let rest = t[i + "_backend".len()..].trim_start();
                for v in ["soft", "portable"] {
                    if rest.strip_prefix('=').is_some_and(|r| r.trim_start().starts_with(&format!("\"{v}\""))) {
                        let cfg = format!("{name} = \"{v}\"");
                        if !cfgs.contains(&cfg) {
                            cfgs.push(cfg);
                        }
                    }
                }
            }
            for (i, _) in t.match_indices("_force_soft") {
                let start = t[..i].rfind(|ch: char| !is_ident_char(ch)).map_or(0, |p| p + 1);
                let end = i + "_force_soft".len();
                if t[end..].chars().next().is_some_and(is_ident_char) {
                    continue;
                }
                let name = t[start..end].to_string();
                if !cfgs.contains(&name) {
                    cfgs.push(name);
                }
            }
        }
        if cfgs.is_empty() {
            continue;
        }
        let mut places = 0;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let mut t = text.clone();
            for cfg in &cfgs {
                let (nt, n) = crate::betik::rewrite(&t, cfg);
                t = nt;
                places += n;
            }
            if t != text {
                let _ = fs::write(f, t);
            }
        }
        if places > 0 {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            out.push(format!("{}: Rattle'da yazılım yolu seçili ({}; {places} yer)", c.name, cfgs.join(", ")));
        }
    }
    out
}

const READ_MOD: &str = "__r2r_oku";
const INTS: [(&str, usize); 10] = [("u16", 2), ("u32", 4), ("u64", 8), ("u128", 16), ("usize", 8), ("i16", 2), ("i32", 4), ("i64", 8), ("i128", 16), ("isize", 8)];

/// Bayt diliminden ham işaretçiyle hizasız tamsayı okuma (`b.as_ptr().add(o).cast::<u64>().read_unaligned()`,
/// `ptr::read_unaligned(b.as_ptr().add(o) as *const u64)`): Rattle ham işaretçiyi kanıtsız bırakıyor ve kanıtlı
/// derlemede elle kanıt istiyor. Çağrılar crate'e eklenen `__r2r_oku` modülüne yönlenir: Rust'ta aynı ham okuma,
/// Rattle derlemesinde sınırı denetlenen dilim okuması (`from_ne_bytes`); değer aynı (foldhash'in `load`'ı).
pub(crate) fn safe_unaligned_reads(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let lib = c.dir.join("src/lib.rs");
        let Ok(lib_text) = fs::read_to_string(&lib) else { continue };
        if lib_text.contains(&format!("mod {READ_MOD}")) {
            continue;
        }
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut used: Vec<&str> = vec![];
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("read_unaligned") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut v = UnalignedReads(vec![]);
            syn::visit::Visit::visit_file(&mut v, &ast);
            if v.0.is_empty() {
                continue;
            }
            let starts = line_starts(&text);
            let mut edits: Vec<(usize, usize, String)> =
                v.0.iter()
                    .filter_map(|(s, e, ty, base, off)| {
                        let a = byte_at(&text, &starts, *s)?;
                        let b = byte_at(&text, &starts, *e)?;
                        Some((a, b, format!("crate::{READ_MOD}::{ty}_ne(&({base})[..], {off})")))
                    })
                    .collect();
            edits.sort_by_key(|(a, _, _)| std::cmp::Reverse(*a));
            let mut t = text.clone();
            for (a, b, new) in &edits {
                t.replace_range(*a..*b, new);
            }
            for (_, _, ty, _, _) in &v.0 {
                if let Some((name, _)) = INTS.iter().find(|(n, _)| n == ty)
                    && !used.contains(name)
                {
                    used.push(name);
                }
            }
            let _ = fs::write(f, t);
            out.push(format!("{} {}: {} ham hizasız okuma Rattle'da denetimli dilim okuması", c.name, f.strip_prefix(root).unwrap_or(f).display(), edits.len()));
        }
        if used.is_empty() {
            continue;
        }
        let lib_text = fs::read_to_string(&lib).unwrap_or(lib_text);
        let mut m = format!(
            "\n// rust2rattle: ham işaretçiyle hizasız okumalar. Rust'ta aynı okuma; Rattle derlemesinde sınırı denetlenen\n\
             // dilim okuması (aynı baytlar, aynı değer).\n#[doc(hidden)]\n#[allow(dead_code, unused_unsafe, clippy::all)]\npub(crate) mod {READ_MOD} {{\n"
        );
        for ty in used {
            let n = INTS.iter().find(|(t, _)| *t == ty).map_or(8, |(_, n)| *n);
            m.push_str(&format!(
                "    #[cfg(not(feature = \"rattle\"))]\n    #[inline(always)]\n    pub(crate) unsafe fn {ty}_ne(bytes: &[u8], at: usize) -> {ty} {{\n        unsafe {{ bytes.as_ptr().add(at).cast::<{ty}>().read_unaligned() }}\n    }}\n\n    #[cfg(feature = \"rattle\")]\n    #[inline(always)]\n    pub(crate) unsafe fn {ty}_ne(bytes: &[u8], at: usize) -> {ty} {{\n        let mut word = [0u8; {n}];\n        word.copy_from_slice(&bytes[at..at + {n}]);\n        {ty}::from_ne_bytes(word)\n    }}\n\n"
            ));
        }
        m.push_str("}\n");
        let _ = fs::write(&lib, format!("{}\n{}", lib_text.trim_end(), m));
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
    }
    out
}

/// (başlangıç, bitiş, tip, taban ifadesi, kayma) — satır/sütun olarak.
struct UnalignedReads(Vec<(proc_macro2::LineColumn, proc_macro2::LineColumn, String, String, String)>);

fn int_ty(t: &syn::Type) -> Option<String> {
    let syn::Type::Path(p) = t else { return None };
    let id = p.path.get_ident()?.to_string();
    INTS.iter().any(|(n, _)| *n == id).then_some(id)
}

/// `X.as_ptr()` ya da `X.as_ptr().add(O)` → (X, O).
fn base_offset(e: &syn::Expr) -> Option<(String, String)> {
    let tok = |x: &dyn quote::ToTokens| quote::ToTokens::to_token_stream(x).to_string();
    let syn::Expr::MethodCall(m) = e else { return None };
    if m.method == "as_ptr" && m.args.is_empty() {
        return Some((tok(&*m.receiver), "0".into()));
    }
    if m.method == "add"
        && m.args.len() == 1
        && let syn::Expr::MethodCall(inner) = &*m.receiver
        && inner.method == "as_ptr"
        && inner.args.is_empty()
    {
        return Some((tok(&*inner.receiver), tok(&m.args[0])));
    }
    None
}

impl<'ast> syn::visit::Visit<'ast> for UnalignedReads {
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        let found = match e {
            // `p.cast::<T>().read_unaligned()` ya da `(p as *const T).read_unaligned()`
            syn::Expr::MethodCall(m) if m.method == "read_unaligned" && m.args.is_empty() => {
                let mut r = &*m.receiver;
                while let syn::Expr::Paren(p) = r {
                    r = &p.expr;
                }
                match r {
                    syn::Expr::MethodCall(c) if c.method == "cast" && c.args.is_empty() => c
                        .turbofish
                        .as_ref()
                        .and_then(|tf| match tf.args.first() {
                            Some(syn::GenericArgument::Type(t)) => int_ty(t),
                            _ => None,
                        })
                        .zip(base_offset(&c.receiver)),
                    syn::Expr::Cast(c) => match &*c.ty {
                        syn::Type::Ptr(p) => int_ty(&p.elem).zip(base_offset(&c.expr)),
                        _ => None,
                    },
                    _ => None,
                }
            }
            // `ptr::read_unaligned(p as *const T)`
            syn::Expr::Call(c) if c.args.len() == 1 && matches!(&*c.func, syn::Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "read_unaligned")) => {
                match &c.args[0] {
                    syn::Expr::Cast(cast) => match &*cast.ty {
                        syn::Type::Ptr(p) => int_ty(&p.elem).zip(base_offset(&cast.expr)),
                        _ => None,
                    },
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some((ty, (base, off))) = found {
            let sp = e.span();
            self.0.push((sp.start(), sp.end(), ty, base, off));
            return;
        }
        syn::visit::visit_expr(self, e);
    }
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect()
}

/// Satır/sütun (sütun karakter sayısı) → bayt konumu.
fn byte_at(text: &str, starts: &[usize], lc: proc_macro2::LineColumn) -> Option<usize> {
    let ls = *starts.get(lc.line.checked_sub(1)?)?;
    let line = &text[ls..];
    let off = line.char_indices().nth(lc.column).map_or(line.len(), |(i, _)| i);
    Some(ls + off)
}

#[cfg(test)]
mod oku_testleri {
    #[test]
    fn hizasiz_okumalar_yonlenir() {
        let dir = std::env::temp_dir().join(format!("r2r_oku_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"ok\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        let src = "pub fn f(v: &[u8], o: usize) -> u64 {\n    unsafe { v.as_ptr().add(o).cast::<u64>().read_unaligned() }\n}\npub fn g(v: &[u8]) -> u32 {\n    unsafe { core::ptr::read_unaligned(v.as_ptr() as *const u32) }\n}\n";
        std::fs::write(dir.join("src/lib.rs"), src).unwrap();
        let r = super::safe_unaligned_reads(&dir);
        assert_eq!(r.len(), 1, "{r:?}");
        let got = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap();
        assert!(got.contains("crate::__r2r_oku::u64_ne(&(v)[..], o)"), "{got}");
        assert!(got.contains("crate::__r2r_oku::u32_ne(&(v)[..], 0)"), "{got}");
        assert!(got.contains("pub(crate) mod __r2r_oku"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub(crate) fn line_starts_pub(text: &str) -> Vec<usize> {
    line_starts(text)
}

pub(crate) fn byte_at_pub(text: &str, starts: &[usize], lc: proc_macro2::LineColumn) -> Option<usize> {
    byte_at(text, starts, lc)
}

/// `&e as *const _` / `&mut e as *mut _`: Rattle hedef tipi çıkaramıyor (foldhash'in adresle tohum üretimi).
/// Aynı işi yapan `core::ptr::from_ref(&e)` / `core::ptr::from_mut(&mut e)` yazılır: genel fonksiyon olduğundan tip
/// çıkarılır. Rust'ta anlam aynı.
pub(crate) fn ref_casts(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("as *const _") && !text.contains("as *mut _") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut v = RefCasts(vec![]);
            syn::visit::Visit::visit_file(&mut v, &ast);
            if v.0.is_empty() {
                continue;
            }
            let starts = line_starts(&text);
            let mut edits: Vec<(usize, usize, String)> =
                v.0.iter().filter_map(|(s, e, new)| Some((byte_at(&text, &starts, *s)?, byte_at(&text, &starts, *e)?, new.clone()))).collect();
            edits.sort_by_key(|(a, _, _)| std::cmp::Reverse(*a));
            let mut t = text.clone();
            for (a, b, new) in &edits {
                t.replace_range(*a..*b, new);
            }
            let _ = fs::write(f, t);
            out.push(format!("{} {}: {} `&x as *const _` → `ptr::from_ref(&x)`", c.name, f.strip_prefix(root).unwrap_or(f).display(), edits.len()));
        }
    }
    out
}

struct RefCasts(Vec<(proc_macro2::LineColumn, proc_macro2::LineColumn, String)>);

impl<'ast> syn::visit::Visit<'ast> for RefCasts {
    fn visit_expr_cast(&mut self, c: &'ast syn::ExprCast) {
        if let syn::Type::Ptr(p) = &*c.ty
            && matches!(&*p.elem, syn::Type::Infer(_))
            && let syn::Expr::Reference(r) = &*c.expr
        {
            let inner = quote::ToTokens::to_token_stream(&*c.expr).to_string();
            let mutable = p.mutability.is_some();
            let func = if mutable {
                if r.mutability.is_none() {
                    // `&e as *mut _`: paylaşılan referanstan değiştirilebilir işaretçi; dokunma.
                    return syn::visit::visit_expr_cast(self, c);
                }
                "from_mut"
            } else {
                "from_ref"
            };
            let sp = c.span();
            self.0.push((sp.start(), sp.end(), format!("core::ptr::{func}({inner})")));
            return;
        }
        syn::visit::visit_expr_cast(self, c);
    }
}

/// Panikten sonra devam etmeyi sınayan testler (`catch_unwind` kullanan ya da `#[should_panic]`): Rattle'da panik
/// programı durdurur, bu testler orada anlamsız; Rattle derlemesinde kapanır (scopeguard). Rust'ta aynen çalışır.
pub(crate) fn gate_unwind_tests(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("catch_unwind") && !text.contains("should_panic") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut v = UnwindTests(vec![], unwinding_helpers(&ast));
            syn::visit::Visit::visit_file(&mut v, &ast);
            if v.0.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            v.0.sort_unstable();
            v.0.dedup();
            for &line in v.0.iter().rev() {
                let indent: String = ls[line - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(line - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da panik programı durdurur; bu test panikten sonrasını sınıyor"));
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
            out.push(format!("{} {}: {} panik sonrasını sınayan test Rattle'da kapalı", c.name, f.strip_prefix(root).unwrap_or(f).display(), v.0.len()));
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Testlerin çağırdığı, içinde `catch_unwind` olan yardımcı fonksiyonlar (smallvec'in `check_panicking_drain`'i).
fn unwinding_helpers(ast: &syn::File) -> Vec<String> {
    let mut items = vec![];
    crate::dilim::items_deep(&ast.items, &mut items);
    items
        .into_iter()
        .filter_map(|i| if let syn::Item::Fn(f) = i { Some(f) } else { None })
        .filter(|f| !f.attrs.iter().any(|a| a.path().is_ident("test")) && quote::ToTokens::to_token_stream(&f.block).to_string().contains("catch_unwind"))
        .map(|f| f.sig.ident.to_string())
        .collect()
}

struct UnwindTests(Vec<usize>, Vec<String>);

impl<'ast> syn::visit::Visit<'ast> for UnwindTests {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        let is_test = f.attrs.iter().any(|a| a.path().is_ident("test"));
        let should_panic = f.attrs.iter().any(|a| a.path().is_ident("should_panic"));
        if is_test
            && !crate::uyum::off_in_rattle(&f.attrs)
            && (should_panic || {
                let body = quote::ToTokens::to_token_stream(&f.block).to_string();
                body.contains("catch_unwind") || self.1.iter().any(|h| !word_hits(&body, h).is_empty())
            })
        {
            let start = f.attrs.first().map_or(f.span().start().line, |a| a.span().start().line);
            self.0.push(start.min(f.sig.span().start().line));
        }
        syn::visit::visit_item_fn(self, f);
    }
}

/// Dilim işaretçisi dönüşümü (`let p = ptr::from_mut(s) as *mut [U]; .. &mut *p`, `&*(s as *const [T] as *const [U])`):
/// Rattle boyutsuz tipe ham işaretçiyi reddediyor. Aynı dilim `slice::from_raw_parts(_mut)(s.as_(mut_)ptr().cast::<U>(),
/// s.len())` ile yapılır: yalnız boyutlu işaretçi (getrandom'ın `MaybeUninit<u8>` görünümleri). Rust'ta anlam aynı.
pub(crate) fn slice_ptr_casts(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("as *mut [") && !text.contains("as *const [") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut v = SliceCasts { lets: Default::default(), blocks: vec![], edits: vec![] };
            syn::visit::Visit::visit_file(&mut v, &ast);
            if v.edits.is_empty() {
                continue;
            }
            let starts = line_starts(&text);
            let mut edits: Vec<(usize, usize, String)> =
                v.edits.iter().filter_map(|(s, e, new)| Some((byte_at(&text, &starts, *s)?, byte_at(&text, &starts, *e)?, new.clone()))).collect();
            edits.sort_by_key(|(a, _, _)| std::cmp::Reverse(*a));
            let mut t = text.clone();
            for (a, b, new) in &edits {
                t.replace_range(*a..*b, new);
            }
            let _ = fs::write(f, t);
            out.push(format!(
                "{} {}: {} dilim işaretçisi dönüşümü `slice::from_raw_parts` ile (boyutsuz işaretçi yok)",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                edits.len()
            ));
        }
    }
    out
}

struct SliceCasts {
    /// `let p = <dilim> as *mut [U];` → p → (dilim ifadesi, U, değiştirilebilir mi, `let`'in yeri)
    lets: std::collections::HashMap<String, (String, String, bool)>,
    /// İçinde olunan blokların metni.
    blocks: Vec<String>,
    edits: Vec<(proc_macro2::LineColumn, proc_macro2::LineColumn, String)>,
}

/// `ptr::from_mut(s)` / `ptr::from_ref(s)` / `s as *mut [T]` / `s` → `s` (dilim ifadesi).
fn slice_source(e: &syn::Expr) -> Option<String> {
    let tok = |x: &dyn quote::ToTokens| quote::ToTokens::to_token_stream(x).to_string();
    match e {
        syn::Expr::Call(c)
            if c.args.len() == 1 && matches!(&*c.func, syn::Expr::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "from_mut" || s.ident == "from_ref")) =>
        {
            Some(tok(&c.args[0]))
        }
        syn::Expr::Cast(c) if matches!(&*c.ty, syn::Type::Ptr(p) if matches!(&*p.elem, syn::Type::Slice(_))) => slice_source(&c.expr),
        syn::Expr::Paren(p) => slice_source(&p.expr),
        // `addr_of!(self.raw[..n]) as *const [u8]` (hyper): yer bir dilim.
        syn::Expr::Macro(m) if m.mac.path.segments.last().is_some_and(|s| s.ident == "addr_of") => Some(format!("&{}", m.mac.tokens)),
        syn::Expr::Path(_) | syn::Expr::Field(_) => Some(tok(e)),
        // `&slices[..n] as *const [MaybeUninit<T>]` (anstyle-parse).
        syn::Expr::Reference(r) if matches!(&*r.expr, syn::Expr::Index(i) if matches!(&*i.index, syn::Expr::Range(_))) => Some(tok(e)),
        _ => None,
    }
}

/// `v as *const [u8] as *const u8` (unicode-bidi) → `(v).as_ptr()`: dilimin ilk öğesi, iki dilde aynı.
fn slice_start(e: &syn::Expr) -> Option<String> {
    let syn::Expr::Cast(outer) = e else { return None };
    let syn::Type::Ptr(to) = &*outer.ty else { return None };
    if matches!(&*to.elem, syn::Type::Slice(_)) {
        return None;
    }
    let (src, elem, mutable) = slice_cast(&outer.expr)?;
    // Yalnız öğe tipinin kendisine: `*mut UninitSlice` (bytes) boyutsuz bir yapıdır, ilk öğesi değildir.
    if quote::ToTokens::to_token_stream(&*to.elem).to_string() != elem {
        return None;
    }
    Some(format!("({src}).{}()", if mutable { "as_mut_ptr" } else { "as_ptr" }))
}

/// `x as *mut [U]` → (kaynak dilim, U, mut).
fn slice_cast(e: &syn::Expr) -> Option<(String, String, bool)> {
    let syn::Expr::Cast(c) = e else { return None };
    let syn::Type::Ptr(p) = &*c.ty else { return None };
    let syn::Type::Slice(sl) = &*p.elem else { return None };
    let src = slice_source(&c.expr)?;
    Some((src, quote::ToTokens::to_token_stream(&*sl.elem).to_string(), p.mutability.is_some()))
}

fn from_raw(src: &str, elem: &str, mutable: bool) -> String {
    if mutable {
        format!("core::slice::from_raw_parts_mut(({src}).as_mut_ptr().cast::<{elem}>(), ({src}).len())")
    } else {
        format!("core::slice::from_raw_parts(({src}).as_ptr().cast::<{elem}>(), ({src}).len())")
    }
}

impl SliceCasts {
    /// Bloktaki her kullanımı `*p` mi: değilse (`entries` alana konuyor, http) `let` silinemez.
    fn only_read_back(&self, name: &str) -> bool {
        let Some(block) = self.blocks.last() else { return true };
        // `let ptr = ptr::from_mut(..)` (getrandom): modülün adı kullanım değil.
        let all = word_hits(block, name).len() - block.matches(&format!("{name} ::")).count();
        all == 1 + block.matches(&format!("* {name} ")).count() + block.matches(&format!("* {name})")).count() + block.matches(&format!("* {name};")).count()
    }
}

impl<'ast> syn::visit::Visit<'ast> for SliceCasts {
    fn visit_block(&mut self, b: &'ast syn::Block) {
        self.blocks.push(quote::ToTokens::to_token_stream(b).to_string());
        syn::visit::visit_block(self, b);
        self.blocks.pop();
    }
    fn visit_local(&mut self, l: &'ast syn::Local) {
        if let syn::Pat::Ident(pi) = &l.pat
            && let Some(init) = &l.init
            && let Some(cast) = slice_cast(&init.expr)
            && self.only_read_back(&pi.ident.to_string())
        {
            // `let p = ..;` silinir; `&mut *p` yerine dilim yazılır.
            self.lets.insert(pi.ident.to_string(), cast);
            let sp = l.span();
            self.edits.push((sp.start(), sp.end(), String::new()));
            return;
        }
        syn::visit::visit_local(self, l);
    }
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        if let Some(new) = slice_start(e) {
            let sp = e.span();
            self.edits.push((sp.start(), sp.end(), new));
            return;
        }
        // `&mut *p` / `&*p` (p yukarıdaki `let`) ya da `&*(s as *const [T] as *const [U])`.
        if let syn::Expr::Reference(r) = e
            && let syn::Expr::Unary(u) = &*r.expr
            && matches!(u.op, syn::UnOp::Deref(_))
        {
            let mut inner = &*u.expr;
            while let syn::Expr::Paren(p) = inner {
                inner = &p.expr;
            }
            let found = match inner {
                syn::Expr::Path(p) => p.path.get_ident().and_then(|id| self.lets.get(&id.to_string()).cloned()),
                other => slice_cast(other),
            };
            if let Some((src, elem, mutable)) = found
                && mutable == r.mutability.is_some()
            {
                let sp = e.span();
                self.edits.push((sp.start(), sp.end(), from_raw(&src, &elem, mutable)));
                return;
            }
        }
        syn::visit::visit_expr(self, e);
    }
}

/// `target_env` Rattle'a sabitlenir: Rattle'da `target_env = ""`, Rust'ın denetim yaptığı makinede (`gnu`) değil.
/// Ayrım yapılmazsa Rust başka arka ucu (çoğu zaman libc'li olanı) derler, Rattle başkasını; denetim Rattle'ın
/// derleyeceği yolu hiç görmez. `target_env = ""` → `any(.., feature = "rattle")` (doğru), başka değerler →
/// `all(.., not(feature = "rattle"))` (yanlış): `--features rattle` denetimi Rattle'ın kodunu seçer, düz Rust değişmez.
pub(crate) fn pin_target_env(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in crates.iter() {
        let mut files = Vec::new();
        // Kapalı özelliğin modülü de: `--varsayilansiz`'da bile denetimlerin biri varsayılan özelliklerle koşar.
        crate::rust_files_all(&c.dir.join("src"), &crate_dirs, &mut files);
        files.retain(|f| !crate::is_shell(&f.display().to_string()));
        let old: Vec<(PathBuf, String)> = files.into_iter().filter_map(|f| fs::read_to_string(&f).ok().map(|t| (f, t))).collect();
        let vector = old.iter().any(|(_, t)| writes_vectors(t));
        let pin = |whole: bool| -> Vec<(&PathBuf, String, usize)> {
            old.iter()
                .map(|(f, t)| {
                    let (new, n) = pin_env_text(t, whole);
                    (f, new, n)
                })
                .filter(|x| x.2 > 0)
                .collect()
        };
        let write = |v: &[(&PathBuf, String, usize)]| v.iter().for_each(|(f, t, _)| drop(fs::write(f, t)));
        let mut done = pin(false);
        if done.is_empty() {
            continue;
        }
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        write(&done);
        // İşlemci koşulu öteki dosyalarda da geçiyorsa (zune-jpeg: `pub use avx::..`) yarım kapanma derlenmez: hepsi kapanır.
        if vector && !crate::port::cargo_ok(root, &c.pkg, &["--features", "rattle"]) {
            let whole = pin(true);
            write(&whole);
            if crate::port::cargo_ok(root, &c.pkg, &["--features", "rattle"]) {
                done = whole;
            } else {
                old.iter().for_each(|(f, t)| drop(fs::write(f, t)));
                write(&done);
            }
        }
        for (f, _, n) in &done {
            out.push(format!("{} {}: {n} `target_env`/`target_feature` koşulu Rattle'da sabitlendi (Rust'ta değişmedi)", c.name, f.strip_prefix(root).unwrap_or(f).display()));
        }
    }
    out
}

/// Vektörlü komut yazan ya da işlemciye soran dosya.
fn writes_vectors(text: &str) -> bool {
    text.contains("#[target_feature(") || text.contains("_feature_detected!(")
}

/// `target_env = "x"` → `all()` / `any()`; değişen yer sayısıyla.
fn pin_env_text(text: &str, whole: bool) -> (String, usize) {
    // `target_feature = "x"`: Rattle'da hepsi yanlış (Rust'ın makinesinde `sse2` doğru; zmij'in SIMD yolu).
    let (t, a) = pin_key(text, "target_env", |v| v.is_empty());
    let (t, b) = pin_key(&t, "target_feature", |_| false);
    // Vektörlü komut yazan dosyada işlemci koşulu da yanlış: `#[target_feature(enable = ..)]` Rattle'da yok, crate'in
    // kendi yazdığı yedek yol (`not(all(.., target_arch = ..))` → `None`) seçilir (simd-adler32).
    let (t, c) = if whole || writes_vectors(text) { pin_key(&t, "target_arch", |_| false) } else { (t, 0) };
    (t, a + b + c)
}

const PIN_OFF: &str = ", not(feature = \"rattle\"))";
const PIN_ON: &str = ", feature = \"rattle\")";

fn pin_key(text: &str, key: &str, truth: fn(&str) -> bool) -> (String, usize) {
    let (mut out, mut rest, mut n) = (String::new(), text, 0);
    while let Some(i) = rest.find(key) {
        out.push_str(&rest[..i]);
        let after = &rest[i + key.len()..];
        let t = after.trim_start();
        let parsed = t.strip_prefix('=').map(str::trim_start).and_then(|t| t.strip_prefix('"')).and_then(|t| {
            let e = t.find('"')?;
            Some((&t[..e], &t[e + 1..]))
        });
        let word_ok = !rest[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_');
        match parsed {
            // Yalnız Rattle'da sabitlenir: Rust'ta koşul olduğu gibi kalmalı, yoksa SIMD yolu orada da kapanır
            // (aho-corasick'in 10 testi düşüyordu).
            Some((_, tail)) if word_ok && (tail.starts_with(PIN_OFF) || tail.starts_with(PIN_ON)) => {
                out.push_str(&rest[i..rest.len() - tail.len()]);
                rest = tail;
            }
            Some((val, tail)) if word_ok => {
                let own = &rest[i..rest.len() - tail.len()];
                out.push_str(&if truth(val) { format!("any({own}{PIN_ON}") } else { format!("all({own}{PIN_OFF}") });
                rest = tail;
                n += 1;
            }
            _ => {
                out.push_str(key);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    (out, n)
}

/// `#![doc = include_str!("../README.md")]` gibi belge öznitelikleri: Rattle `include_str!`'i bilmiyor ve dosyayı
/// okumaya çalışıyor (winnow'un `examples/` dosyası pakette yok). Yalnız belge; iki derlemede de kaldırılır.
pub(crate) fn drop_doc_includes(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in &files {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("include_str!") {
                continue;
            }
            let mut n = 0;
            let kept: Vec<&str> = text
                .lines()
                .filter(|l| {
                    let t = l.trim().replace(' ', "");
                    let doc =
                        (t.starts_with("#![doc=include_str!(") || t.starts_with("#[doc=include_str!(") || (t.starts_with("#![cfg_attr(") && t.contains(",doc=include_str!(")))
                            && t.ends_with(")]");
                    if doc {
                        n += 1;
                    }
                    !doc
                })
                .collect();
            if n > 0 {
                fs::write(f, kept.join("\n") + "\n").ok();
                out.push(format!("{} {}: {n} `include_str!` belge özniteliği kaldırıldı (Rattle'da `include_str!` yok)", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
    }
    out
}

/// `#![cfg_attr(test, deny(warnings))]` (flate2, http-body): Rattle derlemesinde kapanan testler geride "kullanılmıyor"
/// uyarıları bırakır, bu satır onları hataya çevirir ve sonraki kuralların hepsi reddedilir. Yalnız orada kapanır.
pub(crate) fn warnings_stay_warnings(root: &Path) -> Vec<String> {
    const LINE: &str = "#![cfg_attr(test, deny(warnings))]";
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let mut out = vec![];
    for c in &crates {
        let lib = c.dir.join("src/lib.rs");
        let Ok(text) = fs::read_to_string(&lib) else { continue };
        if !text.contains(LINE) {
            continue;
        }
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        fs::write(&lib, text.replace(LINE, "#![cfg_attr(all(test, not(feature = \"rattle\")), deny(warnings))]")).ok();
        out.push(format!("{}: testlerde uyarıyı hata sayan `deny(warnings)` Rattle derlemesinde kapalı", c.name));
    }
    out
}

/// Fonksiyon içindeki `thread_local!`, aynı bloktaki `use std::cell::Cell;` gibi yerel içe aktarmayı göremiyor
/// (Rattle makroyu modül düzeyinde açıyor; foldhash: "nothing named `Cell` is in scope"). Makronun içinde bu
/// adlar tam yoluyla yazılır (`::std::cell::Cell`); Rust'ta anlam aynı.
pub(crate) fn qualify_thread_locals(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("thread_local!") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut v = TlBlocks(vec![]);
            syn::visit::Visit::visit_file(&mut v, &ast);
            if v.0.is_empty() {
                continue;
            }
            // (bayt başı, bayt sonu, yeni metin), sondan başa
            let t = crate::kabukla::Text::new(&text);
            let mut edits: Vec<(usize, usize, String)> = vec![];
            for (span_start, span_end, names) in v.0 {
                let a = t.at(span_start);
                let b = t.at(span_end);
                let mut body = text[a..b].to_string();
                for (name, full) in &names {
                    body = replace_word(&body, name, full);
                }
                if body != text[a..b] {
                    edits.push((a, b, body));
                }
            }
            if edits.is_empty() {
                continue;
            }
            let n = edits.len();
            edits.sort_by_key(|e| std::cmp::Reverse(e.0));
            let mut nt = text.clone();
            for (a, b, body) in edits {
                nt.replace_range(a..b, &body);
            }
            fs::write(f, nt).ok();
            out.push(format!("{} {}: {n} fonksiyon içi `thread_local!` yerel içe aktarmaları tam yolla yazıldı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
        }
    }
    out
}

/// Fonksiyon gövdelerindeki `thread_local!` çağrıları: (gövde başı, gövde sonu, [(ad, tam yol)]).
struct TlBlocks(Vec<(proc_macro2::LineColumn, proc_macro2::LineColumn, Vec<(String, String)>)>);

impl<'ast> syn::visit::Visit<'ast> for TlBlocks {
    fn visit_block(&mut self, b: &'ast syn::Block) {
        let mut names: Vec<(String, String)> = vec![];
        for st in &b.stmts {
            if let syn::Stmt::Item(syn::Item::Use(u)) = st {
                use_leaves(&u.tree, String::new(), &mut names);
            }
        }
        if !names.is_empty() {
            for st in &b.stmts {
                let mac = match st {
                    syn::Stmt::Macro(m) => Some(&m.mac),
                    syn::Stmt::Item(syn::Item::Macro(m)) => Some(&m.mac),
                    _ => None,
                };
                if let Some(m) = mac
                    && m.path.segments.last().is_some_and(|s| s.ident == "thread_local")
                {
                    let span = m.delimiter.span().join();
                    self.0.push((span.start(), span.end(), names.clone()));
                }
            }
        }
        syn::visit::visit_block(self, b);
    }
}

fn use_leaves(t: &syn::UseTree, prefix: String, out: &mut Vec<(String, String)>) {
    match t {
        syn::UseTree::Path(p) => use_leaves(&p.tree, format!("{prefix}{}::", p.ident), out),
        syn::UseTree::Name(n) if n.ident != "self" => {
            let root = if prefix.starts_with("crate::") || prefix.starts_with("self::") || prefix.starts_with("super::") { "" } else { "::" };
            out.push((n.ident.to_string(), format!("{root}{prefix}{}", n.ident)));
        }
        syn::UseTree::Rename(r) => {
            let root = if prefix.starts_with("crate::") || prefix.starts_with("self::") || prefix.starts_with("super::") { "" } else { "::" };
            out.push((r.rename.to_string(), format!("{root}{prefix}{}", r.ident)));
        }
        syn::UseTree::Group(g) => {
            for it in &g.items {
                use_leaves(it, prefix.clone(), out);
            }
        }
        _ => {}
    }
}

/// `name`'i tam sözcük olarak (önünde `::` ya da tanımlayıcı karakteri yoksa) `full` ile değiştirir.
fn replace_word(s: &str, name: &str, full: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(name) {
        let before = &rest[..i];
        let after = &rest[i + name.len()..];
        let ok_before = !before.ends_with(|c: char| c.is_alphanumeric() || c == '_') && !before.ends_with("::");
        let ok_after = !after.starts_with(|c: char| c.is_alphanumeric() || c == '_');
        out.push_str(before);
        out.push_str(if ok_before && ok_after { full } else { name });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Proc makro crate'inin yeniden ihracı (`pub use thiserror_impl::*;`): Rattle'da proc makro yok, o crate Rattle
/// derlemesine girmiyor ("nothing named `thiserror_impl` is in scope", ikinci ölçüm 21 Ara). Türetmeleri kullanan
/// crate'ler onları port sırasında düz koda açtığı için Rattle tarafında bu ihraca ihtiyaç yok; satır yalnız
/// Rattle'da kapanır.
pub(crate) fn gate_proc_macro_reexports(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let names = proc_macro_deps(&c.dir);
        if names.is_empty() {
            continue;
        }
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            let mut n = 0;
            let mut i = 0;
            while i < ls.len() {
                let t = ls[i].trim_start();
                let body = t.strip_prefix("pub ").unwrap_or(t);
                let body = body.strip_prefix("pub(crate) ").unwrap_or(body);
                let hit = body.strip_prefix("use ").is_some_and(|r| {
                    let r = r.trim_start_matches("::");
                    names.iter().any(|nm| r.starts_with(&format!("{nm}::")) || r.starts_with(&format!("{nm};")))
                });
                let prev = if i > 0 { ls[i - 1].trim() } else { "" };
                if hit && !prev.contains("not(feature = \"rattle\")") {
                    // Rust'taki denetimler (`r2r_rustc`) ihracı görmeye devam eder: crate'in kendi testleri türetmeyi kullanır.
                    let indent: String = ls[i].chars().take_while(|ch| ch.is_whitespace()).collect();
                    ls.insert(i, format!("{indent}#[cfg(any(not(feature = \"rattle\"), r2r_rustc))] // rattle-tr: proc makro crate'i Rattle'da yok"));
                    n += 1;
                    i += 1;
                }
                i += 1;
            }
            if n > 0 {
                fs::write(f, ls.join("\n") + "\n").ok();
                touched = true;
                out.push(format!("{} {}: {n} proc makro yeniden ihracı Rattle derlemesinde kapalı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            crate::sistem::ensure_check_cfg(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Crate'in doğrudan bağımlılıklarından proc makro olanların kütüphane adları (`cargo metadata`).
pub(crate) fn proc_macro_deps(dir: &Path) -> Vec<String> {
    let Ok(o) = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["metadata", "--format-version", "1", "--filter-platform", "x86_64-unknown-linux-gnu", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return vec![];
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) else { return vec![] };
    let Some(pkgs) = v.get("packages").and_then(|p| p.as_array()) else { return vec![] };
    let own = pkgs.iter().find(|p| p.get("manifest_path").and_then(|m| m.as_str()).is_some_and(|m| Path::new(m) == dir.join("Cargo.toml")));
    let Some(own) = own else { return vec![] };
    let dep_names: HashSet<String> =
        own.get("dependencies").and_then(|d| d.as_array()).map(|a| a.iter().filter_map(|d| d.get("name").and_then(|n| n.as_str()).map(String::from)).collect()).unwrap_or_default();
    let mut out = vec![];
    for p in pkgs {
        let Some(name) = p.get("name").and_then(|n| n.as_str()) else { continue };
        if !dep_names.contains(name) {
            continue;
        }
        let is_pm = p
            .get("targets")
            .and_then(|t| t.as_array())
            .is_some_and(|ts| ts.iter().any(|t| t.get("kind").and_then(|k| k.as_array()).is_some_and(|k| k.iter().any(|x| x == "proc-macro"))));
        if is_pm {
            out.push(name.replace('-', "_"));
        }
    }
    out
}

/// Fonksiyonun adresini sayıya çevirme (`let f = generate_global_seed; .. f as usize`): Rattle'da fonksiyon
/// değeri bir kapanış, sayıya çevrilemez ("expected `usize`, found `{closure}`", foldhash). Rattle derlemesinde
/// o değişken, fonksiyonun yolundan türeyen sabit bir sayı olur. Yalnız bu kalıp: değişken başka hiçbir yerde
/// fonksiyon olarak kullanılmıyorsa (çağrılmıyorsa). Anlam: adres yalnız sayı olarak kullanılıyor (foldhash'te tohum).
pub(crate) fn fn_addr_casts(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut fns: HashSet<String> = HashSet::new();
        let texts: Vec<(PathBuf, String)> =
            files.iter().filter(|f| !crate::is_shell(&f.display().to_string())).filter_map(|f| fs::read_to_string(f).ok().map(|t| (f.clone(), t))).collect();
        for (_, t) in &texts {
            for l in t.lines() {
                let l = l.trim_start();
                let l = l.strip_prefix("pub(crate) ").or_else(|| l.strip_prefix("pub ")).unwrap_or(l);
                let l = l.strip_prefix("const ").unwrap_or(l);
                if let Some(r) = l.strip_prefix("fn ") {
                    let name: String = r.chars().take_while(|ch| ch.is_alphanumeric() || *ch == '_').collect();
                    fns.insert(name);
                }
            }
        }
        let mut touched = false;
        for (f, text) in &texts {
            let lines: Vec<&str> = text.lines().collect();
            let mut new: Vec<String> = vec![];
            let mut n = 0;
            for (i, l) in lines.iter().enumerate() {
                let t = l.trim();
                // `let NAME = FN;`
                let hit = t.strip_prefix("let ").and_then(|r| r.strip_suffix(';')).and_then(|r| r.split_once(" = ")).filter(|(name, val)| {
                    let name = name.trim();
                    fns.contains(val.trim())
                        && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
                        && text.contains(&format!("{name} as usize"))
                        && !text.contains(&format!("{name}("))
                });
                if let Some((name, val)) = hit {
                    let indent: String = l.chars().take_while(|ch| ch.is_whitespace()).collect();
                    let h = val.trim().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
                    new.push(format!("{indent}#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]"));
                    new.push(l.to_string());
                    new.push(format!("{indent}// rattle-tr: Rattle'da fonksiyon sayıya çevrilemez; adres yerine yoldan türeyen sabit (yalnız sayı olarak kullanılıyor)."));
                    new.push(format!("{indent}#[cfg(all(feature = \"rattle\", not(r2r_rustc)))]"));
                    new.push(format!("{indent}let {}: usize = {:#x}u64 as usize;", name.trim(), h));
                    n += 1;
                    let _ = i;
                    continue;
                }
                new.push(l.to_string());
            }
            if n > 0 {
                fs::write(f, new.join("\n") + "\n").ok();
                touched = true;
                out.push(format!("{} {}: {n} fonksiyon adresinin sayıya çevrilmesi Rattle'da sabit sayı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            crate::sistem::ensure_check_cfg(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// `NonNull<[u8]>` (ayırıcının döndürdüğü işaretçi + uzunluk): Rattle'da boyutsuz tipe işaretçi yok (hashbrown'un
/// `Allocator`'ı, ikinci ölçüm 21 Ara). Crate'e `__r2r_bytes::Bytes` eklenir: Rust'ta aynen `NonNull<[u8]>`, Rattle'da
/// `(NonNull<u8>, usize)` tutan küçük yapı; ikisinde de `len()` ve `cast()` var. `NonNull::new_unchecked(
/// slice_from_raw_parts_mut(p, n))` → `Bytes::new(p, n)`. Derlenmezse geri alınır.
pub(crate) fn byte_slice_ptrs(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let before: Vec<(PathBuf, String)> =
            files.iter().filter(|f| !crate::is_shell(&f.display().to_string())).filter_map(|f| fs::read_to_string(f).ok().map(|t| (f.clone(), t))).collect();
        if !before.iter().any(|(_, t)| t.contains("NonNull<[u8]>")) || before.iter().any(|(_, t)| crate::karma::done(t)) {
            continue;
        }
        let lib = c.dir.join("src/lib.rs");
        let lib_before = fs::read_to_string(&lib).ok();
        let manifest_before = fs::read_to_string(c.dir.join("Cargo.toml")).ok();
        let mut n = 0;
        for (f, t) in &before {
            let mut nt = t.replace("NonNull<[u8]>", "crate::__r2r_bytes::Bytes");
            for head in ["NonNull::new_unchecked(core::ptr::slice_from_raw_parts_mut(", "NonNull::new_unchecked(ptr::slice_from_raw_parts_mut("] {
                while let Some(i) = nt.find(head) {
                    let args_start = i + head.len();
                    // iç çağrının kapanışı, sonra dıştakinin
                    let mut depth = 1;
                    let mut end = None;
                    for (k, ch) in nt[args_start..].char_indices() {
                        match ch {
                            '(' => depth += 1,
                            ')' => {
                                depth -= 1;
                                if depth == 0 {
                                    end = Some(args_start + k);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    let Some(e) = end else { break };
                    let rest = nt[e + 1..].trim_start();
                    if !rest.starts_with(')') {
                        break;
                    }
                    let close = e + 1 + nt[e + 1..].find(')').unwrap();
                    let args = nt[args_start..e].to_string();
                    nt.replace_range(i..close + 1, &format!("<crate::__r2r_bytes::Bytes as crate::__r2r_bytes::New>::from_raw_len({args})"));
                    n += 1;
                }
            }
            if nt != *t {
                fs::write(f, nt).ok();
            }
        }
        if let Some(lt) = &lib_before {
            let at = crate::kuresel::header_end(lt);
            let mut nl = lt.clone();
            nl.insert_str(at, BYTES_MOD);
            fs::write(&lib, nl).ok();
        }
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        crate::sistem::ensure_check_cfg(&c.dir.join("Cargo.toml"));
        if !crate::sabit::checks_ok(root, &c.pkg) {
            for (f, t) in &before {
                fs::write(f, t).ok();
            }
            if let Some(l) = &lib_before {
                fs::write(&lib, l).ok();
            }
            if let Some(m) = &manifest_before {
                fs::write(c.dir.join("Cargo.toml"), m).ok();
            }
            out.push(format!("{}: `NonNull<[u8]>` Rattle biçimine çevrilemedi (derlenmedi), dokunulmadı", c.name));
            continue;
        }
        out.push(format!("{}: `NonNull<[u8]>` Rattle'da işaretçi + uzunluk yapısı ({n} oluşturma yeri)", c.name));
    }
    out
}

const BYTES_MOD: &str = r#"// rust2rattle: `NonNull<[u8]>` Rattle'da yok (boyutsuz tipe işaretçi); Rattle'da işaretçi + uzunluk.
#[doc(hidden)]
#[allow(dead_code, unused_imports)]
pub(crate) mod __r2r_bytes {
    use core::ptr::NonNull;
    #[cfg(any(not(feature = "rattle"), r2r_rustc))]
    pub(crate) type Bytes = NonNull<[u8]>;
    pub(crate) trait New { unsafe fn from_raw_len(p: *mut u8, n: usize) -> Self; }
    #[cfg(any(not(feature = "rattle"), r2r_rustc))]
    impl New for NonNull<[u8]> {
        #[inline]
        unsafe fn from_raw_len(p: *mut u8, n: usize) -> Self {
            unsafe { NonNull::new_unchecked(core::ptr::slice_from_raw_parts_mut(p, n)) }
        }
    }
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    #[derive(Clone, Copy)]
    pub(crate) struct Bytes { ptr: NonNull<u8>, len: usize }
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    impl New for Bytes {
        #[inline]
        unsafe fn from_raw_len(p: *mut u8, n: usize) -> Self { Bytes { ptr: unsafe { NonNull::new_unchecked(p) }, len: n } }
    }
    #[cfg(all(feature = "rattle", not(r2r_rustc)))]
    impl Bytes {
        #[inline]
        pub(crate) fn len(self) -> usize { self.len }
        #[inline]
        pub(crate) fn cast<T>(self) -> NonNull<T> { self.ptr.cast() }
    }
}
"#;

/// `use core::arch::x86_64::{__m128i, __m256i};` (rand'in `distr/integer.rs`'i): Rattle'da `core::arch` yok. Rattle
/// derlemesinde bu `use` ve adlarını kullanan öğeler (`impl Distribution<__m128i> for ..`, testler) kapalı; Rust'ta
/// (`r2r_rustc` ile) dokunulmaz. Yalnız öğe düzeyi (iç içe satır içi modüller dahil); fonksiyon gövdesinde kalan
/// bir kullanım varsa derleme bozulur, uyum denetimi yine engel der.
pub(crate) fn gate_arch_uses(root: &Path) -> Vec<String> {
    use syn::spanned::Spanned;
    fn leaves(t: &syn::UseTree, out: &mut Vec<String>) {
        match t {
            syn::UseTree::Path(p) => leaves(&p.tree, out),
            syn::UseTree::Name(n) => out.push(n.ident.to_string()),
            syn::UseTree::Rename(r) => out.push(r.rename.to_string()),
            syn::UseTree::Group(g) => g.items.iter().for_each(|i| leaves(i, out)),
            syn::UseTree::Glob(_) => out.push("*".into()),
        }
    }
    fn is_arch(t: &syn::UseTree) -> bool {
        let syn::UseTree::Path(p) = t else { return false };
        let root = p.ident.to_string();
        (root == "core" || root == "std") && matches!(&*p.tree, syn::UseTree::Path(q) if q.ident == "arch")
    }
    fn start(attrs: &[syn::Attribute], span: proc_macro2::Span) -> usize {
        attrs.first().map_or(span.start().line, |a| a.span().start().line).min(span.start().line)
    }
    fn attrs_of(item: &syn::Item) -> &[syn::Attribute] {
        match item {
            syn::Item::Use(i) => &i.attrs,
            syn::Item::Impl(i) => &i.attrs,
            syn::Item::Fn(i) => &i.attrs,
            syn::Item::Struct(i) => &i.attrs,
            syn::Item::Enum(i) => &i.attrs,
            syn::Item::Const(i) => &i.attrs,
            syn::Item::Static(i) => &i.attrs,
            syn::Item::Type(i) => &i.attrs,
            syn::Item::Trait(i) => &i.attrs,
            syn::Item::Mod(i) => &i.attrs,
            _ => &[],
        }
    }
    fn walk(items: &[syn::Item], lines: &mut Vec<usize>, names: &mut Vec<String>) {
        // önce bu düzeydeki arch `use`'ları, sonra adları kullanan öğeler
        let mut local: Vec<String> = vec![];
        let mut use_lines = vec![];
        for it in items {
            if let syn::Item::Use(u) = it
                && is_arch(&u.tree)
                && !crate::uyum::off_in_rattle(&u.attrs)
            {
                leaves(&u.tree, &mut local);
                use_lines.push(start(&u.attrs, u.span()));
            }
        }
        // `use core::arch::x86_64::*;`: hangi adların kullanıldığı bilinmez — bu düzeye dokunulmaz.
        if local.iter().any(|n| n == "*") {
            return;
        }
        lines.extend(use_lines);
        names.extend(local.iter().cloned());
        let all: Vec<String> = names.clone();
        for it in items {
            if matches!(it, syn::Item::Use(_)) || crate::uyum::off_in_rattle(attrs_of(it)) {
                continue;
            }
            if let syn::Item::Mod(m) = it
                && let Some((_, inner)) = &m.content
            {
                walk(inner, lines, &mut all.clone());
                continue;
            }
            if all.is_empty() {
                continue;
            }
            let toks = quote::ToTokens::to_token_stream(it).to_string();
            if all.iter().any(|n| !crate::ayikla::word_hits(&toks, n).is_empty()) {
                lines.push(start(attrs_of(it), it.span()));
            }
        }
    }
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut before: Vec<(PathBuf, String)> = vec![];
        let mut n = 0;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("::arch::") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut lines = vec![];
            walk(&ast.items, &mut lines, &mut vec![]);
            if lines.is_empty() {
                continue;
            }
            lines.sort_unstable();
            lines.dedup();
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            for &l in lines.iter().rev() {
                let indent: String = ls[l - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(l - 1, format!("{indent}#[cfg(any(not(feature = \"rattle\"), r2r_rustc))] // rattle-tr: Rattle'da `core::arch` yok (rust2rattle)"));
            }
            n += lines.len();
            before.push((f.clone(), text));
            fs::write(f, ls.join("\n") + "\n").ok();
        }
        if before.is_empty() {
            continue;
        }
        let manifest = fs::read_to_string(c.dir.join("Cargo.toml")).ok();
        crate::sistem::ensure_check_cfg(&c.dir.join("Cargo.toml"));
        if std::env::var("R2R_GERI_ALMA").is_ok() || crate::sabit::checks_ok(root, &c.pkg) {
            out.push(format!("{}: `core::arch` kullanan {n} öğe Rattle'da kapalı", c.name));
        } else {
            for (f, t) in &before {
                fs::write(f, t).ok();
            }
            if let Some(m) = manifest {
                fs::write(c.dir.join("Cargo.toml"), m).ok();
            }
            out.push(format!("{}: `core::arch` kullanan öğeler kapatılamadı (derlenmedi), dokunulmadı", c.name));
        }
    }
    out
}

/// `compile_error!("... with \
///     `chacha20_backend = "avx512"` configuration option");` (chacha20): tırnaklar kaçışsız, Rust bunu üç
/// belirteç olarak okur (dize, ad, dize) ve koşul kapalıyken sorun etmez; Rattle'ın sözcük çözümleyicisi okuyamıyor.
/// Aynı ileti tek bir düzgün dizeye yazılır (iç tırnaklar kaçışlı, satır devamı kaldırılmış). İki derlemede aynı.
#[cfg(test)]
fn fix_compile_error_strings_inner_for_test(args: &str) -> Option<String> {
    fixed_ce(args)
}

fn fixed_ce(args: &str) -> Option<String> {
    let a = args.trim();
    if syn::parse_str::<syn::LitStr>(a).is_ok() || !a.starts_with('"') || !a.ends_with('"') || a.len() < 2 {
        return None;
    }
    let inner = &a[1..a.len() - 1];
    let mut s = String::new();
    let mut chars = inner.chars().peekable();
    let mut prev_bs = false;
    while let Some(ch) = chars.next() {
        if ch == '\\' && !prev_bs && chars.peek() == Some(&'\n') {
            chars.next();
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            continue;
        }
        if ch == '"' && !prev_bs {
            s.push('\\');
        }
        prev_bs = ch == '\\' && !prev_bs;
        s.push(ch);
    }
    let lit = format!("\"{s}\"");
    syn::parse_str::<syn::LitStr>(&lit).ok().map(|_| lit)
}

pub(crate) fn fix_compile_error_strings(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in &files {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("compile_error!(") {
                continue;
            }
            let mut res = String::with_capacity(text.len());
            let mut rest = text.as_str();
            let mut n = 0;
            while let Some(i) = rest.find("compile_error!(") {
                let open = i + "compile_error!(".len();
                res.push_str(&rest[..open]);
                let after = &rest[open..];
                // kapanış: `);` (dize içindeki `)` ileti metninde olabilir; ilk `");` aranır)
                let Some(j) = after.find("\");").map(|j| j + 1) else {
                    rest = after;
                    continue;
                };
                match fixed_ce(&after[..j]) {
                    Some(lit) => {
                        res.push_str(&lit);
                        n += 1;
                    }
                    None => res.push_str(&after[..j]),
                }
                rest = &after[j..];
            }
            res.push_str(rest);
            if n > 0 {
                fs::write(f, res).ok();
                out.push(format!("{} {}: {n} `compile_error!` iletisi tek dizeye yazıldı (Rattle okuyamıyordu)", c.name, f.strip_prefix(&c.dir).unwrap_or(f).display()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests_ce {
    #[test]
    fn joins_unescaped() {
        let a = "\"enable with \\\n    `x = \"avx\"` option\"";
        let f = super::fix_compile_error_strings_inner_for_test(a);
        assert_eq!(f.as_deref(), Some("\"enable with `x = \\\"avx\\\"` option\""));
    }
}

/// Rattle kütüphanesindeki trait'lerin `final` (yeniden yazılamaz) yöntemleri: trait adı → yöntem adları.
fn rattle_final_methods(rattle: &Path) -> std::collections::HashMap<String, HashSet<String>> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rt") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    walk(&rattle.join("rattle/library"), &mut files);
    let mut m: std::collections::HashMap<String, HashSet<String>> = std::collections::HashMap::new();
    for f in files {
        let Ok(t) = fs::read_to_string(&f) else { continue };
        let mut current: Option<String> = None;
        for l in t.lines() {
            let s = l.trim_start();
            if !l.is_empty() && !l.starts_with(' ') && !l.starts_with('/') && !l.starts_with('#') {
                current = None;
            }
            let decl = s.strip_prefix("pub ").unwrap_or(s);
            let decl = decl.strip_prefix("unsafe ").unwrap_or(decl);
            if let Some(rest) = decl.strip_prefix("trait ") {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                current = Some(name);
                continue;
            }
            if let Some(tr) = &current
                && let Some(rest) = s.strip_prefix("final ").map(|r| r.strip_prefix("unsafe ").unwrap_or(r))
                && let Some(rest) = rest.strip_prefix("fn ")
            {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                m.entry(tr.clone()).or_default().insert(name);
            }
        }
    }
    m
}

/// `macro_rules!` gövdesindeki `impl .. Iterator for .. { fn fold .. }` (itertools'un demet toplayıcıları): satırı ve adı.
fn final_in_macros(ast: &syn::File, finals: &std::collections::HashMap<String, HashSet<String>>) -> Vec<(usize, String)> {
    use proc_macro2::{Delimiter, TokenStream, TokenTree};
    fn walk(ts: TokenStream, finals: &std::collections::HashMap<String, HashSet<String>>, out: &mut Vec<(usize, String)>) {
        let v: Vec<TokenTree> = ts.into_iter().collect();
        let mut tr: Option<String> = None;
        let mut last = String::new();
        for t in &v {
            match t {
                TokenTree::Ident(i) if i == "impl" => tr = None,
                TokenTree::Ident(i) if i == "for" => tr = tr.or_else(|| finals.contains_key(&last).then(|| last.clone())),
                TokenTree::Ident(i) => last = i.to_string(),
                TokenTree::Group(g) => {
                    if let (Some(n), Delimiter::Brace) = (&tr, g.delimiter()) {
                        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                        for w in inner.windows(2) {
                            if let [TokenTree::Ident(f), TokenTree::Ident(m)] = w
                                && f == "fn"
                                && m != "clone_from"
                                && finals[n].contains(&m.to_string())
                            {
                                out.push((f.span().start().line, format!("{n}::{m}")));
                            }
                        }
                        tr = None;
                    } else {
                        walk(g.stream(), finals, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut items = vec![];
    crate::dilim::items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        if let syn::Item::Macro(m) = i {
            walk(m.mac.tokens.clone(), finals, &mut out);
        }
    }
    out
}

/// `impl Iterator for X { iterator_methods!(..); }` (indexmap): makro adı → içinde çağrıldığı trait'ler.
fn macros_in_impls(ast: &syn::File, out: &mut std::collections::HashMap<String, HashSet<String>>) {
    let mut items = vec![];
    crate::dilim::items_deep(&ast.items, &mut items);
    for i in items {
        let syn::Item::Impl(im) = i else { continue };
        let Some(tr) = im.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()) else { continue };
        for x in &im.items {
            if let syn::ImplItem::Macro(m) = x
                && let Some(name) = m.mac.path.segments.last()
            {
                out.entry(name.ident.to_string()).or_default().insert(tr.ident.to_string());
            }
        }
    }
}

/// O makroların kollarındaki `final` yöntemler: satırı ve adı.
fn final_in_method_macros(
    ast: &syn::File,
    used: &std::collections::HashMap<String, HashSet<String>>,
    finals: &std::collections::HashMap<String, HashSet<String>>,
) -> Vec<(usize, String)> {
    use proc_macro2::{Delimiter, TokenTree};
    let mut items = vec![];
    crate::dilim::items_deep(&ast.items, &mut items);
    let mut out = vec![];
    for i in items {
        let syn::Item::Macro(m) = i else { continue };
        let Some(traits) = m.ident.as_ref().and_then(|n| used.get(&n.to_string())) else { continue };
        for arm in m.mac.tokens.clone() {
            let TokenTree::Group(g) = arm else { continue };
            if g.delimiter() != Delimiter::Brace {
                continue;
            }
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            for w in inner.windows(2) {
                let [TokenTree::Ident(f), TokenTree::Ident(name)] = w else { continue };
                let tr = traits.iter().find(|t| finals.get(*t).is_some_and(|n| n.contains(&name.to_string())));
                if f == "fn"
                    && name != "clone_from"
                    && let Some(tr) = tr
                {
                    out.push((f.span().start().line, format!("{tr}::{name}")));
                }
            }
        }
    }
    out
}

/// Rattle'da `final` olan trait yöntemlerinin kendi yazılmış sürümleri (hashbrown'ın `Iterator::fold`'u) Rattle
/// derlemesinde kapanır; trait'in sağladığı aynı sonucu verir (yalnız hız farkı). `clone_from` ayrı kuralda.
pub(crate) fn gate_final_overrides(root: &Path, rattle: &Path) -> Vec<String> {
    let finals = rattle_final_methods(rattle);
    if finals.is_empty() {
        return vec![];
    }
    struct Hits<'a>(&'a std::collections::HashMap<String, HashSet<String>>, Vec<(usize, String)>);
    impl<'ast> syn::visit::Visit<'ast> for Hits<'_> {
        fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
            use syn::spanned::Spanned;
            if crate::uyum::off_in_rattle(&i.attrs) {
                return;
            }
            let Some(tr) = i.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()).map(|s| s.ident.to_string()) else {
                return syn::visit::visit_item_impl(self, i);
            };
            if let Some(names) = self.0.get(&tr) {
                for it in &i.items {
                    let syn::ImplItem::Fn(f) = it else { continue };
                    let n = f.sig.ident.to_string();
                    if n == "clone_from" || !names.contains(&n) || crate::uyum::off_in_rattle(&f.attrs) {
                        continue;
                    }
                    let start = f.attrs.first().map_or(f.span().start().line, |a| a.span().start().line);
                    self.1.push((start.min(f.sig.span().start().line), format!("{tr}::{n}")));
                }
            }
            syn::visit::visit_item_impl(self, i);
        }
    }
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut used = std::collections::HashMap::new();
        for ast in files.iter().filter_map(|f| syn::parse_file(&fs::read_to_string(f).ok()?).ok()) {
            macros_in_impls(&ast, &mut used);
        }
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut h = Hits(&finals, vec![]);
            syn::visit::Visit::visit_file(&mut h, &ast);
            h.1.extend(final_in_macros(&ast, &finals));
            h.1.extend(final_in_method_macros(&ast, &used, &finals));
            if h.1.is_empty() {
                continue;
            }
            h.1.sort();
            h.1.dedup_by_key(|x| x.0);
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            for (line, what) in h.1.iter().rev() {
                let indent: String = ls[line - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(line - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da `{what}` final; trait'inki aynı sonucu verir"));
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
            let mut kinds: Vec<&str> = h.1.iter().map(|(_, w)| w.as_str()).collect();
            kinds.sort();
            kinds.dedup();
            out.push(format!("{} {}: {} final yöntem yazımı Rattle derlemesinde kapalı ({})", c.name, f.strip_prefix(root).unwrap_or(f).display(), h.1.len(), kinds.join(", ")));
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

#[cfg(test)]
mod tek_test_testleri {
    #[test]
    fn yalniz_anan_test_kapanir() {
        let dir = std::env::temp_dir().join(format!("r2r_tek_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("lib.rs");
        let dev = ["rand".to_string(), "futures".to_string()].into();
        std::fs::write(&f, "//! use futures::Stream;\n#[cfg(test)]\nfn bytes() { rand::rng() }\n#[test]\nfn a() { rand::x() }\n#[test]\nfn b() {}\n").unwrap();
        assert_eq!(super::gate_single_tests(&f, &dev), 2);
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(!t.contains("rattle-tr: Rattle'da olmayan test bağımlılığı\n#[test]\nfn b"), "{t}");
        // İkinci geçişte iş kalmaz; bağımlılığı başka kod da anıyorsa modül kuralına bırakılır.
        assert_eq!(super::gate_single_tests(&f, &dev), 0);
        std::fs::write(&f, "use rand::Rng;\n#[test]\nfn a() { rand::x() }\n").unwrap();
        assert_eq!(super::gate_single_tests(&f, &dev), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn yontem_makrosundaki_final() {
        let ast = syn::parse_file("macro_rules! methods {\n    ($e:expr) => {\n        fn next(&mut self) {}\n        fn collect<C>(self) -> C { $e }\n    };\n}\nimpl Iterator for X {\n    methods!(f);\n}").unwrap();
        let mut used = std::collections::HashMap::new();
        super::macros_in_impls(&ast, &mut used);
        let finals = [("Iterator".to_string(), std::collections::HashSet::from(["collect".to_string()]))].into();
        assert_eq!(super::final_in_method_macros(&ast, &used, &finals), [(4, "Iterator::collect".to_string())]);
    }
}
