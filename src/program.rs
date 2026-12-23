//! Program (yalnız `src/main.rs`) → kütüphane + ince `main`. Rattle'a kütüphaneler girer; programın kodu
//! olduğu gibi `src/lib.rs`'e taşınır, `src/main.rs`'te yalnız onu çağıran `main` kalır. Program aynı çalışır.

use super::*;
use syn::spanned::Spanned;

/// Ayrılmış programın `main.rs`'ini tanıtan satır.
const MARK: &str = "// rust2rattle: programın kodu `src/lib.rs`'te; Rattle'a o girer.";

/// Projenin programlarının (doğrudan ya da dolaylı) `path = ..` ile bağlandığı kendi kütüphaneleri. `port` doldurur.
static PARTS: std::sync::OnceLock<HashSet<PathBuf>> = std::sync::OnceLock::new();

/// Bu crate bir program ya da onun parçası mı: `run`'ın ayırdığı, zaten hem `lib.rs`'i hem `main.rs`'i olan ya da
/// projedeki bir programın kendi kütüphanesi (fl0wers-core).
pub(crate) fn is_program(dir: &Path) -> bool {
    let lib = dir.join("src/lib.rs").exists();
    lib && (dir.join("src/main.rs").exists() || PARTS.get().is_some_and(|p| p.contains(dir)))
}

/// Projede bir program ve onun parçası olan kütüphaneler var mı.
pub(crate) fn has_parts() -> bool {
    PARTS.get().is_some_and(|p| !p.is_empty())
}

/// Programların kendi kütüphanelerini bulur. Tiplerinde dış kütüphane tipi tutan kütüphane (rapier'li fizik) hariç: onu
/// köprü taşır, kapı taşıyamaz.
pub(crate) fn find_parts(root: &Path, available: &HashSet<String>) {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    for c in &mut crates {
        c.external.retain(|d| !available.contains(d));
    }
    let deps = |c: &Crate| -> Vec<PathBuf> {
        let doc: toml::Table = fs::read_to_string(c.dir.join("Cargo.toml"))
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or_default();
        let paths = doc.get("dependencies").and_then(|d| d.as_table()).into_iter().flatten();
        paths
            .filter_map(|(_, s)| s.get("path").and_then(|p| p.as_str()))
            .filter_map(|p| fs::canonicalize(c.dir.join(p)).ok())
            .collect()
    };
    let same = |p: &PathBuf| crates.iter().find(|c| fs::canonicalize(&c.dir).is_ok_and(|d| d == *p));
    let mut parts: HashSet<PathBuf> = HashSet::new();
    let mut todo: Vec<&Crate> = crates.iter().filter(|c| c.dir.join("src/main.rs").exists() && !c.web).collect();
    while let Some(c) = todo.pop() {
        for d in deps(c).iter().filter_map(same) {
            if !d.web && !holds_foreign_types(d) && parts.insert(d.dir.clone()) {
                todo.push(d);
            }
        }
    }
    let _ = PARTS.set(parts);
}

fn holds_foreign_types(c: &Crate) -> bool {
    let mut files = Vec::new();
    rust_files_all(&c.dir.join("src"), &HashSet::new(), &mut files);
    let ctx = CrateCtx {
        c,
        local_macros: HashSet::new(),
        local_types: HashSet::new(),
        ext_fields: HashMap::new(),
        enabled: port::default_features(&c.dir).0,
        from_deps: c.external.clone(),
    };
    files.iter().filter_map(|f| syn::parse_file(&fs::read_to_string(f).ok()?).ok()).any(|ast| {
        let (imports, globs) = super::imports(&ast);
        let globs: Vec<String> = globs.into_iter().filter(|g| c.external.contains(g)).collect();
        let mut v = FieldVisitor { ctx: &ctx, imports: &imports, globs: &globs, found: vec![] };
        v.visit_file(&ast);
        // `*` ile gelen adlardan tahmin edilen sayılmaz: yalnız adıyla bilinen dış tip.
        v.found.iter().any(|(_, _, why)| why.starts_with("dış kütüphane") && !why.contains("glob"))
    })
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
        let Ok(text) = fs::read_to_string(&main) else {
            continue;
        };
        if lib.exists() {
            if !text.contains(MARK) {
                out.push(join(root, c, &text));
            }
            continue;
        }
        if manifest.contains_key("lib") {
            continue;
        }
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

/// Programın kendi fonksiyon satırlarından kaçı Rattle derlemesinde: (Rattle'da, toplam). Testler, ince `main.rs` ve
/// serde'nin açılmış kodu sayılmaz; kabuk toplamda var, Rattle'da yok.
pub(crate) fn core_lines(dir: &Path) -> (usize, usize) {
    struct Count {
        live: bool,
        inside: usize,
        total: usize,
    }
    impl Count {
        fn with(&mut self, attrs: &[syn::Attribute], f: impl FnOnce(&mut Self)) {
            let test = attrs.iter().any(|a| {
                a.path().is_ident("test") || (a.path().is_ident("cfg") && quote_tokens(a).contains("test"))
            });
            if test {
                return;
            }
            let was = self.live;
            self.live &= !uyum::off_in_rattle(attrs);
            f(self);
            self.live = was;
        }
        /// İmzadan gövdenin sonuna; belge yorumu ve öznitelikler sayılmaz.
        fn add(&mut self, sig: &syn::Signature, body: &syn::Block) {
            let n = body.span().end().line - sig.span().start().line + 1;
            self.total += n;
            self.inside += if self.live { n } else { 0 };
        }
    }
    impl<'a> Visit<'a> for Count {
        fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
            self.with(&f.attrs, |s| s.add(&f.sig, &f.block));
        }
        fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
            self.with(&f.attrs, |s| s.add(&f.sig, &f.block));
        }
        fn visit_trait_item_fn(&mut self, f: &'a syn::TraitItemFn) {
            if let Some(b) = &f.default {
                self.with(&f.attrs, |s| s.add(&f.sig, b));
            }
        }
        fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
            self.with(&i.attrs, |s| visit::visit_item_impl(s, i));
        }
        fn visit_item_trait(&mut self, i: &'a syn::ItemTrait) {
            self.with(&i.attrs, |s| visit::visit_item_trait(s, i));
        }
        fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
            self.with(&m.attrs, |s| visit::visit_item_mod(s, m));
        }
        fn visit_item_const(&mut self, c: &'a syn::ItemConst) {
            if c.ident != "_" {
                visit::visit_item_const(self, c);
            }
        }
    }
    let mut files = Vec::new();
    // `rust_files` Rattle'da kapalı modülleri (kabuk!) atlar; pay hesabında onlar da toplamdadır.
    rust_files_all(&dir.join("src"), &HashSet::new(), &mut files);
    files.retain(|f| {
        let n = f.file_name().unwrap_or_default().to_string_lossy();
        !n.ends_with("_kopru.rs") && !kapi::is_gate(&n) && !n.starts_with("rattle_")
    });
    let (mut inside, mut total) = (0, 0);
    for f in &files {
        let Some(ast) = fs::read_to_string(f).ok().and_then(|t| syn::parse_file(&t).ok()) else {
            continue;
        };
        // Taşınamamış `main.rs` programın kendi kodudur ama Rattle'a girmez.
        let is_main = f.ends_with("src/main.rs");
        if is_main && fs::read_to_string(f).is_ok_and(|t| t.contains(MARK)) {
            continue;
        }
        let live = !is_main && !is_shell(&f.display().to_string());
        let mut c = Count { live, inside: 0, total: 0 };
        c.visit_file(&ast);
        inside += c.inside;
        total += c.total;
    }
    (inside, total)
}

/// Kütüphanesi de olan crate: `main.rs`'in kodu kütüphanenin bir modülüne taşınır (`src/program_main.rs`); yoksa
/// `main.rs`'teki fonksiyonlar Rattle'a hiç girmezdi.
fn join(root: &Path, c: &Crate, text: &str) -> String {
    let (main, lib) = (c.dir.join("src/main.rs"), c.dir.join("src/lib.rs"));
    let module = c.dir.join("src/program_main.rs");
    let Ok(lib_text) = fs::read_to_string(&lib) else {
        return format!("`{}`: `main.rs` taşınamadı: `lib.rs` okunamadı", c.name);
    };
    let (body, new_main) = match split(text, &format!("{}::program_main", c.name)) {
        Ok(x) if !module.exists() => x,
        Ok(_) => return format!("`{}`: `main.rs` taşınmadı: `src/program_main.rs` zaten var", c.name),
        Err(e) => return format!("`{}`: `main.rs` taşınamadı: {e}", c.name),
    };
    // Taşınan kodda `crate::` artık kütüphanedir; kütüphanenin adı ise crate'in kendisi.
    let body = kabukla::pin_mod_paths(&kabukla::replace_path_head(&body, "crate", "self"), &c.dir.join("src"), "");
    let body = format!("{}\n\n#[allow(unused_imports)]\nuse crate as {};\n", body.trim_end(), c.name);
    let ok = |a: &[&str]| port::cargo_ok(root, &c.pkg, a);
    if !ok(&["--all-targets"]) {
        return format!("`{}`: `main.rs` taşınmadı: zaten derlenmiyordu", c.name);
    }
    let written = fs::write(&module, body)
        .and_then(|()| fs::write(&lib, format!("{}\n\n#[doc(hidden)]\npub mod program_main;\n", lib_text.trim_end())))
        .and_then(|()| fs::write(&main, new_main));
    if written.is_err() || !ok(&["--all-targets"]) {
        fs::write(&main, text).ok();
        fs::write(&lib, lib_text).ok();
        fs::remove_file(&module).ok();
        return format!("`{}`: `main.rs` taşınamadı: taşınınca derlenmedi, geri alındı", c.name);
    }
    kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
    format!("`{}`: `main.rs`'in kodu `src/program_main.rs` modülünde, `main.rs` yalnız onu çağırıyor", c.name)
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
    // Rattle değer döndüren `main` adlı kök fonksiyonu çağıramıyor ("calls of `main` .. aren't supported yet"): adı değişir.
    let renamed = main.sig.asyncness.is_none() && matches!(main.sig.output, syn::ReturnType::Type(..));
    let entry = if renamed { ENTRY } else { "main" };
    if renamed {
        lib.replace_range(main.sig.ident.span().byte_range(), ENTRY);
    }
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
            "{}{head}{MARK}\n#[cfg(not(feature = \"rattle\"))]\nfn main(){ret} {{\n    {name}::{entry}(){end}\n}}\n\n#[cfg(feature = \"rattle\")]\n{}",
            license_head(text),
            rattle_main(&main.sig.output, name)
        ),
    ))
}

/// Rattle'ın `main`'i `impl Trait` döndüremez; dönüş tipine göre aynı sonucu veren giriş. Tanınmayan tipte boş kalır.
fn rattle_main(ret: &syn::ReturnType, name: &str) -> String {
    let last = match ret {
        syn::ReturnType::Default => return format!("fn main() {{\n    {name}::main();\n}}\n"),
        syn::ReturnType::Type(_, t) => match &**t {
            syn::Type::Path(p) => p.path.segments.last().cloned(),
            _ => None,
        },
    };
    let Some(last) = last else { return format!("{EMPTY_MAIN}\n") };
    let first = match &last.arguments {
        syn::PathArguments::AngleBracketed(a) => a.args.first().map(|a| quote::ToTokens::to_token_stream(a).to_string()),
        _ => None,
    };
    match (last.ident.to_string().as_str(), first.as_deref().map(|f| f.replace(' ', "")).as_deref()) {
        ("ExitCode", None) => format!("fn main() -> std::process::ExitCode {{\n    {name}::{ENTRY}()\n}}\n"),
        // std'nin `Result` için yaptığının aynısı: hata `Error: ..` diye yazılır, çıkış kodu 1.
        ("Result", Some("()")) => format!(
            "fn main() -> std::process::ExitCode {{\n    match {name}::{ENTRY}() {{\n        Ok(()) => std::process::ExitCode::SUCCESS,\n        Err(e) => {{\n            eprintln!(\"Error: {{e:?}}\");\n            std::process::ExitCode::FAILURE\n        }}\n    }}\n}}\n"
        ),
        _ => format!("{EMPTY_MAIN}\n"),
    }
}

const EMPTY_MAIN: &str = "fn main() {}";
const ENTRY: &str = "program_main";

/// `main.rs` Rattle'da gerçekten programı mı çağırıyor (BUILD'e program hedefi yazılır mı).
pub(crate) fn runs_in_rattle(dir: &Path) -> bool {
    fs::read_to_string(dir.join("src/main.rs")).is_ok_and(|t| t.contains(MARK) && !t.contains(&format!("\n{EMPTY_MAIN}\n")))
}

/// Taşımanın sonunda: programın girişi Rattle'da kapandıysa (async `main`) çağıran `main` boşalır, kütüphane yine girer.
pub(crate) fn settle_rattle_main(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut out = vec![];
    for c in crates.iter().filter(|c| runs_in_rattle(&c.dir)) {
        if port::cargo_ok(root, &c.pkg, &["--bins", "--features", "rattle"]) {
            out.push(format!("`{}`: program Rattle'da da çalıştırılabilir (`{}_program`); kapıdaki işler orada durur", c.name, c.name));
            continue;
        }
        let main = c.dir.join("src/main.rs");
        let text = fs::read_to_string(&main).unwrap_or_default();
        let Some(i) = text.rfind(RATTLE_CFG) else { continue };
        fs::write(&main, format!("{}{RATTLE_CFG}{EMPTY_MAIN}\n", &text[..i])).ok();
    }
    out
}
const RATTLE_CFG: &str = "#[cfg(feature = \"rattle\")]\n";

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
            "//! Belge ğ.\n\nmod a;\n\n/// Giriş.\npub fn program_main() -> Result<(), a::Hata> {\n    a::is()\n}\n"
        );
        assert!(main.starts_with("#![windows_subsystem = \"windows\"]\n\n"));
        assert!(main.contains("fn main() -> impl std::process::Termination {\n    bir_iki::program_main()\n}\n"));
        assert!(main.contains(MARK));
        assert!(main.contains("fn main() -> std::process::ExitCode {\n    match bir_iki::program_main() {"), "{main}");
        assert!(syn::parse_file(&main).is_ok());
    }

    #[test]
    fn donusu_olmayan_ve_async_main() {
        let (lib, main) = split("#[tokio::main]\nasync fn main() {}\n", "p").unwrap();
        assert_eq!(lib, "#[tokio::main]\npub async fn main() {}\n");
        assert!(main.contains("fn main() {\n    p::main();\n}\n"));
        assert!(split("mod x;\npub use x::main;\n", "p").is_err());
    }

    #[test]
    fn cekirdek_satirlari_sayilir() {
        let d = std::env::temp_dir().join("r2r-cekirdek");
        fs::create_dir_all(d.join("src")).unwrap();
        fs::write(d.join("src/main.rs"), format!("{MARK}\nfn main() {{}}\n")).unwrap();
        fs::write(d.join("src/lib.rs"), "fn a() {\n}\n#[cfg(not(feature = \"rattle\"))]\nfn b() {}\n#[cfg(not(feature = \"rattle\"))]\n#[path = \"lib_kabuk.rs\"]\nmod kabuk;\nstruct S;\nimpl S { fn c() {} }\nconst _: () = { fn x() {} };\n#[cfg(test)]\nmod t { fn y() {} }\n").unwrap();
        fs::write(d.join("src/lib_kabuk.rs"), "fn k() {\n\n}\n").unwrap();
        assert_eq!(core_lines(&d), (3, 7));
        fs::write(d.join("src/main.rs"), "fn main() {}\n").unwrap();
        assert_eq!(core_lines(&d), (3, 8));
        fs::remove_dir_all(d).ok();
    }
}
