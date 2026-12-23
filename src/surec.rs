//! `std::os::unix::process::parent_id()`: Rattle'ın std'sinde yok. Programda `crate::r2r_surec::parent_id()` olur:
//! Rust'ta aynı çağrı, Rattle'da (yalnız Linux) `/proc/self/stat`'ın dördüncü alanı. Tek bu çağrı yüzünden kapıya giden
//! fonksiyon (kımıltı'nın teşekkür notu) böylece içeride kalır.

use super::*;

const CALL: &str = "std::os::unix::process::parent_id()";
const FILE: &str = "r2r_surec.rs";
const MODEL: &str = r#"//! Üst sürecin numarası; Rattle'ın std'sinde olmadığı için orada `/proc`'tan okunur. rust2rattle üretti.

#[cfg(any(not(feature = "rattle"), r2r_rustc))]
pub(crate) fn parent_id() -> u32 {
    std::os::unix::process::parent_id()
}

/// `/proc/self/stat`: "no (ad) durum üst ..."; ad parantez ve boşluk içerebilir, o yüzden sondan ayrılır.
#[cfg(all(feature = "rattle", not(r2r_rustc)))]
pub(crate) fn parent_id() -> u32 {
    let text = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = match text.rfind(')') {
        Some(i) => &text[i + 1..],
        None => "",
    };
    after.split_whitespace().nth(1).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0)
}
"#;

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut out = vec![];
    for c in crates.iter().filter(|c| crate::program::is_program(&c.dir)) {
        let src = c.dir.join("src");
        let (lib, module) = (src.join("lib.rs"), src.join(FILE));
        let mut files = Vec::new();
        rust_files_all(&src, &HashSet::new(), &mut files);
        let old: Vec<(PathBuf, String)> = files
            .into_iter()
            .filter(|f| *f != module && !f.ends_with("src/main.rs"))
            .filter_map(|f| fs::read_to_string(&f).ok().map(|t| (f, t)))
            .collect();
        let uses: Vec<&(PathBuf, String)> = old.iter().filter(|(_, t)| t.contains(CALL)).collect();
        if module.exists() || uses.is_empty() {
            continue;
        }
        for (f, t) in &uses {
            fs::write(f, t.replace(&format!("::{CALL}"), CALL).replace(CALL, "crate::r2r_surec::parent_id()")).ok();
        }
        let lib_text = fs::read_to_string(&lib).unwrap_or_default();
        fs::write(&lib, format!("{}\n\n#[cfg(unix)]\nmod r2r_surec;\n", lib_text.trim_end())).ok();
        fs::write(&module, license_head(&lib_text) + MODEL).ok();
        if port::cargo_ok(root, &c.pkg, &["--all-targets"]) {
            kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            out.push(format!("`{}`: `parent_id()` Rattle'da `/proc/self/stat`'tan ({} dosya)", c.name, uses.len()));
        } else {
            for (f, t) in &old {
                fs::write(f, t).ok();
            }
            fs::remove_file(&module).ok();
        }
    }
    out
}
