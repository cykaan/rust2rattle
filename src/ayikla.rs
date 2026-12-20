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

const MOD: &str = "__r2r_utf8";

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
            out.push(format!(
                "{} {}: {} denetimsiz UTF-8 dönüşümü Rattle'da denetimli",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                n_str + n_string
            ));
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
    for line in text.lines() {
        if line.trim_start().starts_with("//") || !line.contains("from_utf8_unchecked(") {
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
         #[doc(hidden)]\n#[allow(dead_code, unused_unsafe)]\npub(crate) mod {MOD} {{\n"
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
            out.push(format!(
                "{} {}: {} `#[repr(packed)]` Rattle derlemesinde kalktı (yalnız bellek düzeni)",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                n
            ));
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
                let Some(frag) = body
                    .split_once("($")
                    .and_then(|(_, r)| r.split_once(':'))
                    .map(|(f, _)| f.to_string())
                else {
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
                let first: String = m
                    .tokens
                    .clone()
                    .into_iter()
                    .take_while(|t| !matches!(t, TokenTree::Punct(p) if p.as_char() == ','))
                    .map(|t| t.to_string())
                    .collect();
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
            out.push(format!(
                "{} {}: {} makro çağrısı (boyutsuz tip trait argümanı) Rattle derlemesinde kapalı",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                lines.len()
            ));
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
        let attrs: Vec<String> = f
            .attrs
            .iter()
            .map(|a| quote::ToTokens::to_token_stream(a).to_string().replace(' ', ""))
            .collect();
        let is_unwind_test = attrs.iter().any(|a| a == "#[test]")
            && attrs.iter().any(|a| a.contains("panic=\"unwind\""))
            && !crate::uyum::off_in_rattle(&f.attrs);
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
        let is_clone = i
            .trait_
            .as_ref()
            .and_then(|(_, p, _)| p.segments.last())
            .is_some_and(|s| s.ident == "Clone");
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
        let lib_odd = parsed.iter().any(|(f, _, a)| {
            !test_file(&src, f) && a.items.iter().any(|i| !is_test_mod(i) && odd(&tokens(i)))
        });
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
            let kept: Vec<&str> = text
                .lines()
                .enumerate()
                .filter(|(i, _)| !drop.contains(&(i + 1)))
                .map(|(_, l)| l)
                .collect();
            let new = kept.join("\n") + "\n";
            if crate::uyum::non_ascii_ident(&new).is_some() {
                continue; // eksik kaldıysa dokunma; port testleri kurmaz
            }
            let _ = fs::write(f, new);
            out.push(format!(
                "{} {}: ASCII olmayan adlı test kodundan {} satır çıkarıldı ({})",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                drop.len(),
                {
                    let mut v: Vec<&String> = names.iter().collect();
                    v.sort();
                    v.into_iter().cloned().collect::<Vec<_>>().join(", ")
                }
            ));
        }
    }
    out
}

/// `src/tests.rs`, `src/tests/..` ya da `test.rs` gibi yalnız testlerin yaşadığı dosya.
fn test_file(src: &Path, f: &Path) -> bool {
    let rel = f.strip_prefix(src).unwrap_or(f);
    rel.components().any(|c| c.as_os_str() == "tests")
        || matches!(rel.file_stem().and_then(|s| s.to_str()), Some("tests" | "test"))
}

fn is_test_mod(item: &syn::Item) -> bool {
    let syn::Item::Mod(m) = item else { return false };
    m.attrs.iter().any(|a| {
        quote::ToTokens::to_token_stream(a).to_string().replace(' ', "").contains("cfg(test)")
    })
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
        assert!(t.contains("    #[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle'da `clone_from` final; varsayılanı aynı sonucu verir\n    #[inline]\n    fn clone_from"), "{t}");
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
        let dev = dev_only_deps(&c.dir.join("Cargo.toml"));
        if dev.is_empty() {
            continue;
        }
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        // (dosya, öznitelik satırı, modül adı, içerik)
        let mut mods: Vec<(PathBuf, usize, String, String)> = vec![];
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            let Ok(ast) = syn::parse_file(&text) else { continue };
            collect_test_mods(f, &ast.items, &mut mods);
        }
        let mut gated: Vec<usize> = vec![];
        loop {
            let names: Vec<String> = gated.iter().map(|&i| mods[i].2.clone()).collect();
            let before = gated.len();
            for (i, (_, _, _, body)) in mods.iter().enumerate() {
                if gated.contains(&i) {
                    continue;
                }
                let uses_dev = dev.iter().any(|d| mentions_crate(body, d));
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
                    *line = line.replacen(
                        "#[cfg(test)]",
                        "#[cfg(all(test, not(feature = \"rattle\")))] // rattle-tr: Rattle'da olmayan test bağımlılığı",
                        1,
                    );
                }
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
        }
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        let mut names: Vec<String> = gated
            .iter()
            .map(|&i| format!("{}", mods[i].0.strip_prefix(root).unwrap_or(&mods[i].0).display()))
            .collect();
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

fn collect_test_mods(file: &Path, items: &[syn::Item], out: &mut Vec<(PathBuf, usize, String, String)>) {
    for item in items {
        let syn::Item::Mod(m) = item else { continue };
        let test_attr = m.attrs.iter().find(|a| {
            quote::ToTokens::to_token_stream(*a).to_string().replace(' ', "") == "#[cfg(test)]"
        });
        if let Some(attr) = test_attr {
            let body = match &m.content {
                Some((_, inner)) => inner
                    .iter()
                    .map(|i| quote::ToTokens::to_token_stream(i).to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
                None => mod_file_text(file, m),
            };
            out.push((file.to_path_buf(), attr.span().start().line, m.ident.to_string(), body));
        } else if let Some((_, inner)) = &m.content {
            collect_test_mods(file, inner, out);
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
fn word_hits<'a>(text: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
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
        after.trim_start().starts_with("::")
            || b.ends_with("use")
            || b.ends_with("crate")
            || b.ends_with("#[")
            || (b.ends_with('[') && b[..b.len() - 1].trim_end().ends_with('#'))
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
            out.push(format!(
                "{} {}: `cfg_select!` Rattle'da işlemci komutsuz yedek kolu seçer",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display()
            ));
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
        let indent: String = result[open + 1..]
            .lines()
            .nth(1)
            .map(|l| l.chars().take_while(|c| c.is_whitespace()).collect())
            .unwrap_or_else(|| "    ".into());
        let arm = format!(
            "\n{indent}// rattle-tr: Rattle işlemci komutlarını (SSE2/NEON) vermiyor; yedek kol seçilir.\n{indent}feature = \"rattle\" => {fallback}"
        );
        result.insert_str(open + 1, &arm);
        changed = true;
        from = close + arm.len();
    }
    changed.then_some(result)
}
