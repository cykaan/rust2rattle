//! `port`'un ilk adımı: crate'in kökü `src/lib.rs` değilse (`[lib] path = "lib.rs"`, servo_arc) oraya taşınır; öteki
//! bütün adımlar kodu orada arar. Kökle birlikte modül dosyaları da gider, `Cargo.toml`'daki yol güncellenir.

use super::*;

/// Döner: rapor satırları.
pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    crates.iter().filter_map(|c| move_lib(&c.dir).map(|from| format!("{}: kütüphanenin kökü `{from}` yerine artık `src/lib.rs`", c.name))).collect()
}

fn move_lib(dir: &Path) -> Option<String> {
    let manifest = dir.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).ok()?;
    let doc: toml::Table = text.parse().ok()?;
    let from = doc.get("lib")?.get("path")?.as_str()?.trim_start_matches("./").to_string();
    let root = dir.join(&from);
    let to = dir.join("src/lib.rs");
    if from == "src/lib.rs" || to.exists() || !root.is_file() {
        return None;
    }
    // Yol bir kez, `[lib]`'in altında geçmeli: metinde elle değiştirilir, dosyanın geri kalanı olduğu gibi kalır.
    let lib = text.lines().scan(false, |on, l| {
        if l.trim_start().starts_with('[') {
            *on = l.trim() == "[lib]";
        }
        Some((*on && l.trim_start().starts_with("path"), l))
    });
    let new: String = lib.map(|(hit, l)| if hit { "path = \"src/lib.rs\"\n".to_string() } else { format!("{l}\n") }).collect();
    let ast = syn::parse_file(&fs::read_to_string(&root).ok()?).ok()?;
    let here = root.parent()?.to_path_buf();
    fs::create_dir_all(dir.join("src")).ok()?;
    if here != dir.join("src") {
        for m in ast.items.iter().filter_map(|i| if let syn::Item::Mod(m) = i { m.content.is_none().then(|| m.ident.to_string()) } else { None }) {
            for f in [format!("{m}.rs"), m.clone()] {
                if here.join(&f).exists() && !dir.join("src").join(&f).exists() {
                    fs::rename(here.join(&f), dir.join("src").join(&f)).ok()?;
                }
            }
        }
    }
    fs::rename(&root, &to).ok()?;
    fs::write(&manifest, new).ok()?;
    Some(from)
}

/// 2015 sürümünde `use a::b` kökten okunur; Rattle ve sonraki sürümler `use crate::a::b` ister. `cargo fix --edition` iki
/// sürümde de aynı anlama gelen biçimi yazar, sonra sürüm 2018 olur. Derlenmezse her şey geri alınır.
pub(crate) fn edition_2018(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    crates.iter().filter_map(|c| newer_edition(root, c)).collect()
}

fn newer_edition(root: &Path, c: &Crate) -> Option<String> {
    let manifest = c.dir.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).ok()?;
    let doc: toml::Table = text.parse().ok()?;
    let written = match doc.get("package")?.get("edition") {
        None => false,
        Some(toml::Value::String(e)) if e == "2015" => true,
        _ => return None,
    };
    let mut files = Vec::new();
    rust_files(&c.dir, &HashSet::new(), &mut files);
    let before: Vec<(PathBuf, String)> = files.into_iter().filter_map(|f| Some((f.clone(), fs::read_to_string(&f).ok()?))).collect();
    // `--cap-lints warn` altında `cargo fix` düzeltmelerini uygulamaz: burada kapalı.
    std::process::Command::new("cargo")
        .args(["fix", "-q", "--edition", "--allow-no-vcs", "--allow-dirty", "--allow-staged", "--lib", "-p", &pkg_spec(root, &c.pkg)])
        .current_dir(root)
        .env("RUSTFLAGS", "")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?;
    let new = if written { text.replacen("edition = \"2015\"", "edition = \"2018\"", 1) } else { text.replacen("[package]\n", "[package]\nedition = \"2018\"\n", 1) };
    fs::write(&manifest, &new).ok()?;
    if new != text && port::cargo_ok(root, &c.pkg, &["--lib"]) {
        return Some(format!("{}: Rust 2015 yolları (`use a::b`) 2018 biçiminde (`use crate::a::b`)", c.name));
    }
    fs::write(&manifest, &text).ok()?;
    for (f, t) in before {
        fs::write(f, t).ok()?;
    }
    None
}

/// Proje eski bir Rust sürümüne sabitlenmişse (`rust-toolchain`) denetimlerin istediği seçenekler orada yok: kurulu
/// varsayılan sürüm kullanılır. Projenin dosyası değişmez.
pub(crate) fn newer_rust(root: &Path) -> Option<String> {
    if std::env::var_os("RUSTUP_TOOLCHAIN").is_some() || !["rust-toolchain", "rust-toolchain.toml"].iter().any(|f| root.join(f).exists()) {
        return None;
    }
    let out = std::process::Command::new("rustup").arg("default").current_dir("/").output().ok()?;
    let name = String::from_utf8_lossy(&out.stdout).split_whitespace().next()?.to_string();
    // SAFETY: tek iş parçacıklı başlangıç; başka iş parçacığı ortamı okumuyor.
    unsafe { std::env::set_var("RUSTUP_TOOLCHAIN", &name) };
    Some(format!("denetimler projenin `rust-toolchain`'iyle değil, kurulu varsayılan Rust ile yapıldı ({name})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kok_tasinir() {
        let d = std::env::temp_dir().join(format!("r2r-yer-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("Cargo.toml"), "[package]\nname = \"a\"\nversion = \"1.0.0\"\n\n[lib]\nname = \"a\"\npath = \"lib.rs\"\n").unwrap();
        fs::write(d.join("lib.rs"), "mod b;\n").unwrap();
        fs::write(d.join("b.rs"), "").unwrap();
        assert_eq!(run(&d).len(), 1);
        assert!(d.join("src/lib.rs").exists() && d.join("src/b.rs").exists() && !d.join("lib.rs").exists());
        assert!(fs::read_to_string(d.join("Cargo.toml")).unwrap().ends_with("path = \"src/lib.rs\"\n"));
        fs::remove_dir_all(&d).ok();
    }
}
