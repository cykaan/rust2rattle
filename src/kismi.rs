//! Kısmi taşıma (`rust2rattle port --kismi`): uyum denetiminin engel bulduğu her öğe (fonksiyon, metot,
//! impl, sabit …) Rattle derlemesinde kapatılır: `#[cfg(not(feature = "rattle"))]`. Sonra
//! `cargo check --features rattle` çalışır; kapanan öğeyi kullanan başka öğeler hata verirse onlar da kapanır,
//! hata kalmayana kadar. Rust derlemesi değişmez. Crate Rattle'a eksik bir API ile girer: kapanan öğeyi
//! kullanan kod Rattle'da açık bir derleme hatası alır. Kapananların listesi rapora yazılır.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use syn::spanned::Spanned;

/// `--kismi` verildi mi.
pub(crate) static ON: AtomicBool = AtomicBool::new(false);

pub(crate) fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

const MARK: &str = "#[cfg(not(feature = \"rattle\"))] // rattle-tr: kısmi taşıma";

/// Döner: rapor satırları.
pub(crate) fn run(root: &Path, rattle: &Path, available: &HashSet<String>) -> Vec<String> {
    let mut report = vec![];
    let mut touched: HashSet<PathBuf> = HashSet::new();
    // 1. Engeller.
    for _ in 0..8 {
        let mut targets = vec![];
        for (_, f) in check_results(root, Some(rattle), available) {
            for (at, what) in f.blockers {
                if let Some((file, line)) = at.rsplit_once(':')
                    && let Ok(line) = line.parse::<usize>()
                {
                    targets.push((root.join(file), line, what));
                }
            }
        }
        if targets.is_empty() || gate(root, &targets, &mut report, &mut touched) == 0 {
            break;
        }
    }
    // 2. Kapananlara bağlı olanlar: Rust derleyicisinin `rattle` özelliğiyle verdiği hatalar.
    for _ in 0..12 {
        let errs = rattle_errors(root);
        if errs.is_empty() || gate(root, &errs, &mut report, &mut touched) == 0 {
            break;
        }
    }
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    for c in &crates {
        if touched.iter().any(|f| f.starts_with(&c.dir)) {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    report
}

/// `cargo check --features rattle` hataları: (dosya, satır, ileti). Kabuk/köprü dosyaları ve bulunamayan
/// modül dosyaları (köprünün `.rt`'si Rust'ta yok) sayılmaz.
fn rattle_errors(root: &Path) -> Vec<(PathBuf, usize, String)> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut out = vec![];
    let cargo = || std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()));
    for c in &crates {
        crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        let spec = crate::pkg_spec(root, &c.pkg);
        // Testler Rattle'sız derleniyorsa onlar da denetlenir (port'un son sınaması `--tests` ile).
        // `--lib --profile test`: `[lib] test = false` olsa da kütüphanenin birim testleri (Rattle'ın test hedefi
        // onları derler; itertools).
        let tests_ok = cargo()
            .args(["check", "-q", "--tests", "--lib", "--profile", "test", "-p", &spec])
            .current_dir(root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        let mut args = vec!["check", "-q", "--message-format=json", "--features", "rattle", "-p", &spec];
        if tests_ok {
            args.extend(["--tests", "--lib", "--profile", "test"]);
        }
        let Ok(o) = cargo()
            .args(&args)
            .current_dir(root)
            .stderr(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            if v["reason"] != "compiler-message" || v["message"]["level"] != "error" {
                continue;
            }
            if v["message"]["code"]["code"] == "E0583" {
                continue;
            }
            let msg = v["message"]["message"].as_str().unwrap_or("").to_string();
            let Some(spans) = v["message"]["spans"].as_array() else { continue };
            for s in spans.iter().filter(|s| s["is_primary"] == true) {
                let file = s["file_name"].as_str().unwrap_or("");
                let path = if Path::new(file).is_absolute() { PathBuf::from(file) } else { root.join(file) };
                if !path.starts_with(root) || is_shell(&path.display().to_string()) || file.contains("kopru") {
                    continue;
                }
                if let Some(l) = s["line_start"].as_u64() {
                    out.push((path, l as usize, format!("Rust: {msg}")));
                }
            }
        }
    }
    out
}

/// Hedef satırları içeren öğelerin önüne `MARK` koyar. Döner: yeni kapanan öğe sayısı.
fn gate(
    root: &Path,
    targets: &[(PathBuf, usize, String)],
    report: &mut Vec<String>,
    touched: &mut HashSet<PathBuf>,
) -> usize {
    let mut by_file: std::collections::BTreeMap<&PathBuf, Vec<(usize, &str)>> = Default::default();
    for (f, l, w) in targets {
        by_file.entry(f).or_default().push((*l, w.as_str()));
    }
    let mut total = 0;
    for (f, lines) in by_file {
        let Ok(text) = fs::read_to_string(f) else { continue };
        let Ok(ast) = syn::parse_file(&text) else { continue };
        // (öznitelik dahil ilk satır, ad, neden)
        let mut inserts: Vec<(usize, String, String)> = vec![];
        for (line, why) in lines {
            if let Some((start, name)) = enclosing(&ast.items, line)
                && !inserts.iter().any(|(s, _, _)| *s == start)
            {
                inserts.push((start, name, why.to_string()));
            }
        }
        if inserts.is_empty() {
            continue;
        }
        let mut ls: Vec<String> = text.lines().map(String::from).collect();
        inserts.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
        for (start, name, why) in &inserts {
            let indent: String = ls[start - 1].chars().take_while(|c| c.is_whitespace()).collect();
            ls.insert(start - 1, format!("{indent}{MARK}"));
            report.push(format!(
                "kısmi: {}:{start} `{name}` Rattle'da kapalı ({why})",
                f.strip_prefix(root).unwrap_or(f).display()
            ));
        }
        total += inserts.len();
        let _ = fs::write(f, ls.join("\n") + "\n");
        touched.insert(f.clone());
    }
    total
}

fn attrs_of(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Const(i) => &i.attrs,
        syn::Item::Enum(i) => &i.attrs,
        syn::Item::Fn(i) => &i.attrs,
        syn::Item::Impl(i) => &i.attrs,
        syn::Item::Macro(i) => &i.attrs,
        syn::Item::Mod(i) => &i.attrs,
        syn::Item::Static(i) => &i.attrs,
        syn::Item::Struct(i) => &i.attrs,
        syn::Item::Trait(i) => &i.attrs,
        syn::Item::Type(i) => &i.attrs,
        syn::Item::Union(i) => &i.attrs,
        syn::Item::Use(i) => &i.attrs,
        _ => &[],
    }
}

fn first_line(attrs: &[syn::Attribute], span: proc_macro2::Span) -> usize {
    attrs.first().map_or(span.start().line, |a| a.span().start().line).min(span.start().line)
}

fn off(attrs: &[syn::Attribute]) -> bool {
    crate::uyum::off_in_rattle(attrs)
}

/// `line`'ı içeren en uygun öğe: satır içi modülün içine inilir; kendi (trait'siz) impl'inin metodu tek başına,
/// trait impl'i bütün olarak kapanır. Zaten kapalıysa `None`.
fn enclosing(items: &[syn::Item], line: usize) -> Option<(usize, String)> {
    for item in items {
        let span = item.span();
        let attrs = attrs_of(item);
        let start = first_line(attrs, span);
        if line < start || line > span.end().line {
            continue;
        }
        if off(attrs) {
            return None;
        }
        match item {
            syn::Item::Mod(m) if m.content.is_some() => {
                let (_, inner) = m.content.as_ref()?;
                return enclosing(inner, line);
            }
            syn::Item::Impl(i) if i.trait_.is_none() => {
                for ii in &i.items {
                    let (a, sp, name) = match ii {
                        syn::ImplItem::Fn(f) => (&f.attrs, f.span(), f.sig.ident.to_string()),
                        syn::ImplItem::Const(c) => (&c.attrs, c.span(), c.ident.to_string()),
                        syn::ImplItem::Type(t) => (&t.attrs, t.span(), t.ident.to_string()),
                        _ => continue,
                    };
                    let s = first_line(a, sp);
                    if line >= s && line <= sp.end().line {
                        if off(a) {
                            return None;
                        }
                        let ty = quote::ToTokens::to_token_stream(&i.self_ty).to_string().replace(' ', "");
                        return Some((s, format!("{ty}::{name}")));
                    }
                }
                return Some((start, describe(item)));
            }
            // `Drop` tek başına kapanırsa derleme bozulmaz ama değerler temizlenmeden kalır: sessiz bir davranış
            // değişikliği. Onun yerine tipin kendisi kapanır; tipi kullananlar derleme hatasıyla zincirde kapanır.
            syn::Item::Impl(i) if is_drop(i) => {
                // Tip zaten kapalıysa `Drop` da kapanır (artık temizleyeceği bir şey yok).
                return drop_owner(items, i).or_else(|| owner_off(items, i).then(|| (start, describe(item))));
            }
            // Trait'te varsayılan gövdeli metot tek başına kapanır (itertools'un `next_array`'i); gövdesiz metot
            // kapanırsa impl'ler bozulur, o yüzden onda trait'in tamamı kapanır.
            syn::Item::Trait(t) => {
                for ti in &t.items {
                    let syn::TraitItem::Fn(f) = ti else { continue };
                    let s = first_line(&f.attrs, f.span());
                    if line >= s && line <= f.span().end().line {
                        if off(&f.attrs) {
                            return None;
                        }
                        if f.default.is_some() {
                            return Some((s, format!("{}::{}", t.ident, f.sig.ident)));
                        }
                    }
                }
                return Some((start, describe(item)));
            }
            _ => return Some((start, describe(item))),
        }
    }
    None
}

fn is_drop(i: &syn::ItemImpl) -> bool {
    i.trait_
        .as_ref()
        .and_then(|(_, p, _)| p.segments.last())
        .is_some_and(|s| s.ident == "Drop")
}

/// `impl Drop for X`'in X'i aynı öğe listesinde tanımlıysa onun yeri; değilse impl'in kendisi kapanmaz (`None`).
fn drop_owner(items: &[syn::Item], i: &syn::ItemImpl) -> Option<(usize, String)> {
    let syn::Type::Path(tp) = &*i.self_ty else { return None };
    let name = tp.path.segments.last()?.ident.to_string();
    for it in items {
        let (ident, attrs) = match it {
            syn::Item::Struct(s) => (&s.ident, &s.attrs),
            syn::Item::Enum(e) => (&e.ident, &e.attrs),
            syn::Item::Union(u) => (&u.ident, &u.attrs),
            _ => continue,
        };
        if *ident == name {
            if off(attrs) {
                return None;
            }
            return Some((first_line(attrs, it.span()), format!("{name} (`Drop`'u kapanacağına tip kapandı)")));
        }
    }
    None
}

fn describe(item: &syn::Item) -> String {
    match item {
        syn::Item::Fn(f) => f.sig.ident.to_string(),
        syn::Item::Const(c) => c.ident.to_string(),
        syn::Item::Static(s) => s.ident.to_string(),
        syn::Item::Struct(s) => s.ident.to_string(),
        syn::Item::Enum(e) => e.ident.to_string(),
        syn::Item::Trait(t) => t.ident.to_string(),
        syn::Item::Type(t) => t.ident.to_string(),
        syn::Item::Mod(m) => format!("mod {}", m.ident),
        syn::Item::Use(_) => "use …".into(),
        syn::Item::Macro(m) => format!(
            "{}!",
            m.mac.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default()
        ),
        syn::Item::Impl(i) => {
            let ty = quote::ToTokens::to_token_stream(&i.self_ty).to_string().replace(' ', "");
            match &i.trait_ {
                Some((_, p, _)) => format!(
                    "impl {} for {ty}",
                    p.segments.last().map(|s| s.ident.to_string()).unwrap_or_default()
                ),
                None => format!("impl {ty}"),
            }
        }
        _ => "öğe".into(),
    }
}

/// `impl Drop for X`'in X'i aynı listede tanımlı ve Rattle'da kapalı mı.
fn owner_off(items: &[syn::Item], i: &syn::ItemImpl) -> bool {
    let syn::Type::Path(tp) = &*i.self_ty else { return false };
    let Some(name) = tp.path.segments.last().map(|s| s.ident.to_string()) else { return false };
    items.iter().any(|it| match it {
        syn::Item::Struct(s) => s.ident == name && off(&s.attrs),
        syn::Item::Enum(e) => e.ident == name && off(&e.attrs),
        syn::Item::Union(u) => u.ident == name && off(&u.attrs),
        _ => false,
    })
}

/// Rattle'ın özellik listesiyle (`extra`) kütüphanenin testleri derlenmiyorsa, hatası yalnız test amaçlı bir öğede
/// (`#[test]`, `#[cfg(test)]` ya da test modülünün içi) olanlar Rattle derlemesinde kapanır (hashbrown'ın
/// `#[cfg(test)] use ..AllocError`'ı). Kütüphanenin kendisine dokunulmaz. Döner: rapor satırları.
pub(crate) fn gate_test_errors(root: &Path, pkg: &str, extra: &[&str]) -> Vec<String> {
    let spec = pkg_spec(root, pkg);
    let mut report = vec![];
    for _ in 0..8 {
        let Ok(o) = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["check", "-q", "--message-format=json", "--lib", "--profile", "test", "-p", &spec])
            .args(extra)
            .current_dir(root)
            .stderr(std::process::Stdio::null())
            .output()
        else {
            break;
        };
        let mut targets: Vec<(PathBuf, usize, String)> = vec![];
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            if v["reason"] != "compiler-message" || v["message"]["level"] != "error" {
                continue;
            }
            let msg = v["message"]["message"].as_str().unwrap_or("").to_string();
            for s in v["message"]["spans"].as_array().into_iter().flatten().filter(|s| s["is_primary"] == true) {
                let file = s["file_name"].as_str().unwrap_or("");
                let path = if Path::new(file).is_absolute() { PathBuf::from(file) } else { root.join(file) };
                if path.starts_with(root) && !is_shell(&path.display().to_string())
                    && let Some(l) = s["line_start"].as_u64()
                {
                    targets.push((path, l as usize, format!("Rust (Rattle özellikleriyle): {msg}")));
                }
            }
        }
        if targets.is_empty() {
            break;
        }
        let mut n = 0;
        let mut by_file: std::collections::BTreeMap<PathBuf, Vec<(usize, String)>> = Default::default();
        for (f, l, w) in targets {
            by_file.entry(f).or_default().push((l, w));
        }
        for (f, lines) in by_file {
            let Ok(text) = fs::read_to_string(&f) else { continue };
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut inserts: Vec<(usize, String, String)> = vec![];
            for (line, why) in lines {
                // `src/tests.rs` gibi yalnız testlerin yaşadığı dosyada her öğe test amaçlıdır.
                let whole_test = f.ancestors().find(|a| a.ends_with("src")).is_some_and(|src| crate::ayikla::test_file(src, &f));
                if let Some((start, name)) = enclosing_test(&ast.items, line, whole_test)
                    && !inserts.iter().any(|(s, _, _)| *s == start)
                {
                    inserts.push((start, name, why));
                }
            }
            if inserts.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            inserts.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
            for (start, name, why) in &inserts {
                let indent: String = ls[start - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(start - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: test öğesi Rattle'ın özellikleriyle derlenmiyor"));
                report.push(format!("test: {}:{start} `{name}` Rattle'da kapalı ({why})", f.strip_prefix(root).unwrap_or(&f).display()));
            }
            n += inserts.len();
            let _ = fs::write(&f, ls.join("\n") + "\n");
        }
        if n == 0 {
            break;
        }
    }
    report
}

fn is_test_attrs(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg")
                && a.parse_args::<syn::Meta>().is_ok_and(|m| quote::ToTokens::to_token_stream(&m).to_string().split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| w == "test")))
    })
}

/// `line`'ı içeren, yalnız test amaçlı en dar öğe (test modülünün içindeyse modülün öğesi).
fn enclosing_test(items: &[syn::Item], line: usize, in_test: bool) -> Option<(usize, String)> {
    for item in items {
        let span = item.span();
        let attrs = attrs_of(item);
        let start = first_line(attrs, span);
        if line < start || line > span.end().line {
            continue;
        }
        if off(attrs) {
            return None;
        }
        let test = in_test || is_test_attrs(attrs);
        if let syn::Item::Mod(m) = item
            && let Some((_, inner)) = &m.content
        {
            // Test modülünün içinde en dar öğe; içte bulunamazsa (başlıkta) modülün kendisi.
            return enclosing_test(inner, line, test).or_else(|| test.then(|| (start, describe(item))));
        }
        return test.then(|| (start, describe(item)));
    }
    None
}
