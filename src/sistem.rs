//! `asm!` sistem çağrısı → Rattle std sarmalayıcısı (`rust2rattle port`): Rattle'da `asm!` yok, ama Linux sistem
//! çağrılarının sarmalayıcıları std'de hazır (`std::os::linux::<ad>`, ~290 çağrı). x86-64'te `syscall`
//! komutuyla çağrı yapan bir fonksiyonun (`__NR_<ad>` sabiti, `in("rdi") a, in("rsi") b, ..` yazmaçları, sonucu
//! `rax`'tan döndüren) Rattle ikizi o sarmalayıcıyı aynı argümanlarla çağırır (getrandom'ın `linux_raw`'ı).
//!
//! İkiz yalnız Rattle'da derlenir: `#[cfg(all(feature = "rattle", not(r2r_rustc)))]`. Port Rust'taki denetimleri
//! `--cfg r2r_rustc` ile yapar (Rust'ta bu sarmalayıcılar yok); o işaret açıkken asıl `asm` yolu derlenir. Rattle
//! tanımadığı `r2r_rustc`'yi kapalı sayar.

use super::*;
use syn::spanned::Spanned;

/// x86-64 Linux sistem çağrısı argüman yazmaçları, sırayla.
const ARGS: [&str; 6] = ["rdi", "rsi", "rdx", "r10", "r8", "r9"];

pub(crate) fn run(root: &Path, rattle: &Path) -> Vec<String> {
    let wrappers = raw_wrappers(rattle);
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("asm!") || !text.contains("\"syscall\"") {
                continue;
            }
            let Ok(ast) = syn::parse_file(&text) else { continue };
            let mut found: Vec<(usize, usize, String)> = vec![]; // (ilk satır, son satır, ikiz)
            for item in &ast.items {
                let syn::Item::Fn(func) = item else { continue };
                if crate::uyum::off_in_rattle(&func.attrs) {
                    continue;
                }
                let Some(twin) = twin(func, &wrappers) else { continue };
                let start = func.attrs.first().map_or(func.span().start().line, |a| a.span().start().line).min(func.sig.span().start().line);
                found.push((start, func.span().end().line, twin));
            }
            if found.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            found.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
            for (start, end, twin) in &found {
                ls.splice(*end..*end, twin.lines().map(String::from).collect::<Vec<_>>());
                ls.insert(start - 1, "#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]".to_string());
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
            out.push(format!(
                "{} {}: {} `asm!` sistem çağrısı Rattle'da std sarmalayıcısıyla",
                c.name,
                f.strip_prefix(root).unwrap_or(f).display(),
                found.len()
            ));
        }
        if touched {
            crate::kuresel::ensure_std_for_rattle(&c.dir.join("src/lib.rs"));
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            ensure_check_cfg(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

/// Rattle std'nin açık sistem çağrısı sarmalayıcısı (`std::os::linux::<ad>`): parametre tipleri, sırayla.
/// Dilim parametresi (`&mut [u8]`, `&[u8]`) çağrıda iki yazmaca (işaretçi, uzunluk) karşılık gelir.
struct Wrapper {
    params: Vec<String>,
    /// `requires .. 0 < length ..`: boş dilim verilemez (boşsa çağrı yapılmaz, sonuç 0).
    nonempty: bool,
}

fn raw_wrappers(rattle: &Path) -> HashMap<String, Wrapper> {
    let mut m = HashMap::new();
    let Ok(t) = fs::read_to_string(rattle.join("rattle/library/std/src/os/linux.rt")) else { return m };
    let lines: Vec<&str> = t.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("pub fn ") else { continue };
        if !line.trim_end().ends_with("-> isize") {
            continue;
        }
        let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        let Some(params) = rest.split_once('(').and_then(|(_, r)| r.rsplit_once(')')).map(|(p, _)| p) else { continue };
        let params: Vec<String> = if params.trim().is_empty() {
            vec![]
        } else {
            params.split(',').filter_map(|p| p.split_once(':').map(|(_, ty)| ty.trim().to_string())).collect()
        };
        if params.iter().any(|p| !(p == "&mut [u8]" || p == "&[u8]" || ["u32", "u64", "usize", "i32", "i64", "isize"].contains(&p.as_str()))) {
            continue; // yalnız düz sayılar ve bayt dilimleri
        }
        let nonempty = lines.get(i + 1).is_some_and(|l| l.trim_start().starts_with("requires") && l.contains("0 < length"));
        m.insert(name, Wrapper { params, nonempty });
    }
    m
}

/// Fonksiyonun Rattle ikizi: aynı imza, gövde sarmalayıcı çağrısı.
fn twin(func: &syn::ItemFn, wrappers: &HashMap<String, Wrapper>) -> Option<String> {
    let body = quote::ToTokens::to_token_stream(&func.block).to_string();
    // `__NR_<ad>` sabiti.
    let at = body.find("__NR_")?;
    let name: String = body[at + 5..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    let w = wrappers.get(&name)?;
    let arity: usize = w.params.iter().map(|p| if p.starts_with('&') { 2 } else { 1 }).sum();
    // x86-64 kolundaki `asm!`: "syscall" ve `in ("rax")`.
    let mut v = Asms(vec![]);
    syn::visit::Visit::visit_block(&mut v, &func.block);
    let tokens = v.0.into_iter().find(|t| t.contains("\"syscall\"") && t.contains("in (\"rax\")"))?;
    let mut regs: HashMap<String, String> = HashMap::new();
    let mut output = None;
    for part in split_top(&tokens) {
        let p = part.trim();
        for (kw, is_in) in [("inlateout", true), ("inout", true), ("in", true), ("lateout", false), ("out", false)] {
            if let Some(rest) = p.strip_prefix(kw).map(str::trim_start).and_then(|r| r.strip_prefix('('))
                && let Some((reg, expr)) = rest.split_once(')')
            {
                let reg = reg.trim().trim_matches('"').to_string();
                let expr = expr.trim();
                if reg == "rax" && !is_in {
                    output = Some(expr.to_string());
                } else if is_in && reg != "rax" {
                    let (input, out) = match expr.split_once("=>") {
                        Some((i, o)) => (i.trim(), Some(o.trim())),
                        None => (expr, None),
                    };
                    regs.insert(reg.clone(), input.to_string());
                    if reg == "rax" || out.is_some() && reg == "rax" {
                        output = out.map(String::from);
                    }
                }
                break;
            }
        }
    }
    let _ = output?;
    let args: Vec<String> = ARGS.iter().take(arity).map(|r| regs.get(*r).cloned()).collect::<Option<_>>()?;
    let sig = quote::ToTokens::to_token_stream(&func.sig).to_string();
    let vis = quote::ToTokens::to_token_stream(&func.vis).to_string();
    let attrs: String = func
        .attrs
        .iter()
        .filter(|a| !a.path().is_ident("doc"))
        .map(|a| quote::ToTokens::to_token_stream(a).to_string() + "\n")
        .collect();
    // Yazmaç argümanlarını sarmalayıcının parametrelerine dağıt.
    let (mut call, mut guards, mut k) = (vec![], vec![], 0);
    for p in &w.params {
        if p.starts_with('&') {
            let (ptr, len) = (&args[k], &args[k + 1]);
            k += 2;
            let (f, cast) = if p.starts_with("&mut") { ("from_raw_parts_mut", "*mut u8") } else { ("from_raw_parts", "*const u8") };
            call.push(format!("::core::slice::{f}(({ptr}) as {cast}, ({len}) as usize)"));
            if w.nonempty {
                guards.push(format!("({len}) as usize == 0"));
            }
        } else {
            call.push(format!("({}) as {p}", args[k]));
            k += 1;
        }
    }
    let call = format!("::__r2r_std::os::linux::{name}({})", call.join(", "));
    let body = if guards.is_empty() {
        format!("unsafe {{ {call} as _ }}")
    } else {
        format!("if {} {{ 0 as _ }} else {{ unsafe {{ {call} as _ }} }}", guards.join(" || "))
    };
    Some(format!(
        "// rattle-tr: Rattle'da `asm!` yok; aynı sistem çağrısı std'nin sarmalayıcısıyla (rust2rattle).\n\
         #[cfg(all(feature = \"rattle\", not(r2r_rustc)))]\n{attrs}{vis} {sig} {{\n    {body}\n}}"
    ))
}

/// Gövdedeki `asm!` makrolarının belirteçleri.
struct Asms(Vec<String>);

impl<'ast> syn::visit::Visit<'ast> for Asms {
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        if m.path.segments.last().is_some_and(|s| s.ident == "asm") {
            self.0.push(m.tokens.to_string());
        } else if m.path.segments.last().is_some_and(|s| s.ident == "cfg_if" || s.ident == "cfg_select") {
            // Kolların içindeki `asm!`'ler.
            let t = m.tokens.to_string();
            let mut rest = t.as_str();
            while let Some(i) = rest.find("asm !") {
                let after = &rest[i + 5..];
                let Some(open) = after.find('(') else { break };
                let mut depth = 0;
                let mut end = None;
                for (k, ch) in after[open..].char_indices() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                end = Some(open + k);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let Some(e) = end else { break };
                self.0.push(after[open + 1..e].to_string());
                rest = &after[e..];
            }
        }
        syn::visit::visit_macro(self, m);
    }
}

/// Üst düzey virgüllerden böler (parantez içindekiler hariç).
fn split_top(t: &str) -> Vec<String> {
    let (mut parts, mut cur, mut depth) = (vec![], String::new(), 0i32);
    for ch in t.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    parts.push(cur);
    parts
}

/// `r2r_rustc`'yi Rust'ın bilinmeyen `cfg` uyarısına bildirir.
pub(crate) fn ensure_check_cfg(manifest: &Path) {
    let Ok(t) = fs::read_to_string(manifest) else { return };
    if t.contains("r2r_rustc") {
        return;
    }
    let add = "\n# rust2rattle: `r2r_rustc`, Rust'taki denetimlerde açılan işaret (Rattle'da kapalı); bkz. rust2rattle `sistem`.\n";
    // `[lints] workspace = true` yanında `[lints.rust]` yazılamaz (manifest bozulur); işaret orada yalnız uyarı verir.
    let shared = t
        .parse::<toml::Table>()
        .ok()
        .and_then(|d| d.get("lints")?.get("workspace")?.as_bool())
        .unwrap_or(false);
    let nt = if shared || t.contains("[lints.rust]") || t.contains("check-cfg") {
        format!("{t}{add}")
    } else {
        format!("{t}{add}[lints.rust]\nunexpected_cfgs = {{ level = \"warn\", check-cfg = ['cfg(r2r_rustc)'] }}\n")
    };
    let _ = fs::write(manifest, nt);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ortak_uyari_ayari_bozulmaz() {
        let f = std::env::temp_dir().join("r2r-lints.toml");
        for (ayar, eklenir) in [("[lints]\nworkspace = true\n", false), ("", true)] {
            fs::write(&f, format!("[package]\nname = \"x\"\n\n{ayar}")).unwrap();
            ensure_check_cfg(&f);
            let t = fs::read_to_string(&f).unwrap();
            assert_eq!(t.contains("[lints.rust]"), eklenir);
            assert!(t.contains("r2r_rustc"));
        }
        fs::remove_file(f).ok();
    }

    #[test]
    fn getrandom_linux_raw() {
        let src = r#"
unsafe fn getrandom_syscall(buf: *mut u8, buflen: usize, flags: u32) -> isize {
    let r0;
    cfg_if! {
        if #[cfg(target_arch = "x86")] {
            const __NR_getrandom: u32 = 355;
            unsafe { core::arch::asm!("int $$0x80", in("eax") __NR_getrandom, in("ebx") buf, lateout("eax") r0); }
        } else if #[cfg(target_arch = "x86_64")] {
            const __NR_getrandom: u32 = 318;
            unsafe {
                core::arch::asm!("syscall", in("rax") __NR_getrandom, in("rdi") buf, in("rsi") buflen, in("rdx") flags,
                    lateout("rax") r0, lateout("rcx") _, lateout("r11") _, options(nostack, preserves_flags));
            }
        }
    }
    r0
}"#;
        let f: syn::File = syn::parse_str(src).unwrap();
        let syn::Item::Fn(func) = &f.items[0] else { panic!() };
        let mut w = HashMap::new();
        w.insert("getrandom".to_string(), Wrapper { params: vec!["&mut [u8]".into(), "u32".into()], nonempty: true });
        let t = twin(func, &w).expect("ikiz");
        assert!(t.contains("::__r2r_std::os::linux::getrandom(::core::slice::from_raw_parts_mut((buf) as *mut u8, (buflen) as usize), (flags) as u32)"), "{t}");
        assert!(t.contains("if (buflen) as usize == 0"), "{t}");
    }
}

/// Yalnız yorumdan oluşan `asm!` (`asm!("/*{0}*/", inout(reg) x)`): derleyiciye "x'i bilmiyorsun" diyen
/// iyileştirme engeli, komut yok; anlamı boş. Rattle'da `asm!` olmadığından o satır Rattle derlemesinde kapanır
/// (zmij). Rust'taki denetimler (`r2r_rustc`) satırı görmeye devam eder.
pub(crate) fn drop_barrier_asm(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !is_shell(&f.display().to_string())) {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("asm!") {
                continue;
            }
            let mut lines: Vec<String> = text.lines().map(String::from).collect();
            let mut n = 0;
            let mut i = 0;
            while i < lines.len() {
                let l = lines[i].trim_start();
                let indent: String = lines[i].chars().take_while(|c| c.is_whitespace()).collect();
                let is_barrier = (l.starts_with("asm!(\"/*") || l.starts_with("core::arch::asm!(\"/*"))
                    && l.split('"').nth(1).is_some_and(|tpl| tpl.trim().starts_with("/*") && tpl.trim().ends_with("*/"))
                    && l.trim_end().ends_with(");");
                let prev = if i > 0 { lines[i - 1].trim() } else { "" };
                if is_barrier && !prev.contains("r2r_rustc") {
                    lines.insert(i, format!("{indent}#[cfg(any(not(feature = \"rattle\"), r2r_rustc))] // rust2rattle: komutsuz `asm!` engeli; Rattle'da `asm!` yok"));
                    n += 1;
                    i += 1;
                }
                i += 1;
            }
            // Bütün `asm!`'ler kapandıysa içe aktarması da (`use core::arch::asm;`).
            let open_asm = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.contains("asm!("))
                .any(|(k, _)| k == 0 || !lines[k - 1].contains("r2r_rustc"));
            if n > 0 && !open_asm {
                let mut k = 0;
                while k < lines.len() {
                    let t = lines[k].trim();
                    if (t == "use core::arch::asm;" || t == "use std::arch::asm;")
                        && (k == 0 || !lines[k - 1].contains("r2r_rustc"))
                    {
                        let indent: String = lines[k].chars().take_while(|c| c.is_whitespace()).collect();
                        lines.insert(k, format!("{indent}#[cfg(any(not(feature = \"rattle\"), r2r_rustc))]"));
                        k += 1;
                    }
                    k += 1;
                }
            }
            if n > 0 {
                fs::write(f, lines.join("\n") + "\n").ok();
                touched = true;
                out.push(format!(
                    "{} {}: {n} komutsuz `asm!` engeli Rattle derlemesinde kapalı",
                    c.name,
                    f.strip_prefix(root).unwrap_or(f).display()
                ));
            }
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            ensure_check_cfg(&c.dir.join("Cargo.toml"));
        }
    }
    out
}
