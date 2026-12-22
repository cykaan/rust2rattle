//! Program (yalnız `src/main.rs`) → kütüphane + ince `main`. Rattle'a kütüphaneler girer; programın kodu
//! olduğu gibi `src/lib.rs`'e taşınır, `src/main.rs`'te yalnız onu çağıran `main` kalır. Program aynı çalışır.

use super::*;
use syn::spanned::Spanned;

/// Ayrılmış programın `main.rs`'ini tanıtan satır.
const MARK: &str = "// rust2rattle: programın kodu `src/lib.rs`'te; Rattle'a o girer.";

/// Bu crate `run`'ın ayırdığı bir program mı.
pub(crate) fn is_split(dir: &Path) -> bool {
    fs::read_to_string(dir.join("src/main.rs")).is_ok_and(|t| t.contains(MARK))
}

/// Program olan her crate'i ayırır. Döner: rapor satırları.
pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut out = vec![];
    for c in &crates {
        let (main, lib) = (c.dir.join("src/main.rs"), c.dir.join("src/lib.rs"));
        let manifest: toml::Table = fs::read_to_string(c.dir.join("Cargo.toml"))
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or_default();
        if lib.exists() || manifest.contains_key("lib") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&main) else {
            continue;
        };
        let (new_lib, new_main) = match split(&text, &c.name) {
            Ok(x) => x,
            Err(e) => {
                out.push(format!("`{}`: program kütüphaneye ayrılamadı: {e}", c.name));
                continue;
            }
        };
        if !port::cargo_ok(root, &c.pkg, &["--all-targets"]) {
            out.push(format!(
                "`{}`: program kütüphaneye ayrılmadı: zaten derlenmiyordu",
                c.name
            ));
            continue;
        }
        let written = fs::write(&lib, new_lib).and_then(|()| fs::write(&main, new_main));
        if written.is_err() || !port::cargo_ok(root, &c.pkg, &["--all-targets"]) {
            fs::write(&main, &text).ok();
            fs::remove_file(&lib).ok();
            out.push(format!(
                "`{}`: program kütüphaneye ayrılamadı: ayrılınca derlenmedi, geri alındı",
                c.name
            ));
            continue;
        }
        kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        out.push(format!(
            "`{}`: program kütüphaneye ayrıldı: kod `src/lib.rs`'te, `src/main.rs` yalnız onu çağırıyor",
            c.name
        ));
    }
    out
}

/// `main.rs`'in metninden (yeni `lib.rs`, yeni `main.rs`).
fn split(text: &str, name: &str) -> Result<(String, String), String> {
    let ast = syn::parse_file(text).map_err(|e| format!("okunamadı: {e}"))?;
    let main = ast
        .items
        .iter()
        .find_map(|i| match i {
            syn::Item::Fn(f) if f.sig.ident == "main" => Some(f),
            _ => None,
        })
        .ok_or("`fn main` dosyanın kendisinde değil")?;
    let mut lib = text.to_string();
    // Sondan başa: önce `main` herkese açılır, sonra yalnız programa ait nitelikler taşınır.
    if matches!(main.vis, syn::Visibility::Inherited) {
        let at = main.sig.span().byte_range().start;
        lib.insert_str(at, "pub ");
    }
    let mut head = String::new();
    for a in ast.attrs.iter().rev() {
        let t = quote::ToTokens::to_token_stream(&a.meta).to_string();
        if t.contains("no_main") {
            return Err("`#![no_main]`".into());
        }
        if t.contains("windows_subsystem") {
            // Kararlı derleyicide `a.span()` yalnız `#`'i verir.
            let r = a.pound_token.span.byte_range().start..a.bracket_token.span.close().byte_range().end;
            head.insert_str(0, &format!("{}\n\n", &text[r.clone()]));
            lib.replace_range(r, "");
        }
    }
    // Dönüş tipi programın kendi tipi olabilir (`Result<(), Hata>`); `Termination` hepsini kapsar.
    let ret = match main.sig.output {
        syn::ReturnType::Default => "",
        _ => " -> impl std::process::Termination",
    };
    let end = if ret.is_empty() { ";" } else { "" };
    Ok((
        lib,
        format!(
            "{}{head}{MARK}\n#[cfg(not(feature = \"rattle\"))]\nfn main(){ret} {{\n    {name}::main(){end}\n}}\n\n#[cfg(feature = \"rattle\")]\nfn main() {{}}\n",
            license_head(text)
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_kutuphaneye_ayrilir() {
        let (lib, main) = split(
            "//! Belge ğ.\n#![windows_subsystem = \"windows\"]\nmod a;\n\n/// Giriş.\nfn main() -> Result<(), a::Hata> {\n    a::is()\n}\n",
            "bir_iki",
        )
        .unwrap();
        assert_eq!(
            lib,
            "//! Belge ğ.\n\nmod a;\n\n/// Giriş.\npub fn main() -> Result<(), a::Hata> {\n    a::is()\n}\n"
        );
        assert!(main.starts_with("#![windows_subsystem = \"windows\"]\n\n"));
        assert!(main.contains("fn main() -> impl std::process::Termination {\n    bir_iki::main()\n}\n"));
        assert!(main.contains(MARK));
        assert!(syn::parse_file(&main).is_ok());
    }

    #[test]
    fn donusu_olmayan_ve_async_main() {
        let (lib, main) = split("#[tokio::main]\nasync fn main() {}\n", "p").unwrap();
        assert_eq!(lib, "#[tokio::main]\npub async fn main() {}\n");
        assert!(main.contains("fn main() {\n    p::main();\n}\n"));
        assert!(split("mod x;\npub use x::main;\n", "p").is_err());
    }
}
