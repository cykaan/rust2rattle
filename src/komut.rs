//! `std::process::Command`: Rattle program başlatamaz. Programda komutu hazırlayan kod düz hesaptır; onu dışarıda tutan
//! yalnız çalıştırma anı. Bu adım `Command` ailesini crate'in kendi modülüne (`r2r_komut`) bağlar: Rust'ta std'nin
//! kendisi, Rattle'da düz veri ve tek bir kapı (`komut_modeli.rs`).

use super::*;
use syn::spanned::Spanned;

/// Modülün dosyası; aracın yazdığı kod olduğu için çekirdeğin payına sayılmaz.
pub(crate) const FILE: &str = "r2r_komut.rs";
const NAMES: [&str; 6] = ["Child", "ChildStdin", "Command", "ExitStatus", "Output", "Stdio"];

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut report = vec![];
    for c in crates.iter().filter(|c| crate::program::is_program(&c.dir)) {
        let src = c.dir.join("src");
        let (lib, module) = (src.join("lib.rs"), src.join(FILE));
        if module.exists() {
            continue;
        }
        let mut files = Vec::new();
        rust_files_all(&src, &HashSet::new(), &mut files);
        let old: Vec<(PathBuf, String)> = files
            .into_iter()
            .filter(|f| !f.ends_with("src/main.rs"))
            .filter_map(|f| fs::read_to_string(&f).ok().map(|t| (f, t)))
            .collect();
        let new: Vec<(&PathBuf, String)> = old.iter().filter_map(|(f, t)| rewrite(t).map(|n| (f, n))).collect();
        if new.is_empty() || !port::cargo_ok(root, &c.pkg, &["--all-targets"]) {
            continue;
        }
        for (f, t) in &new {
            fs::write(f, t).ok();
        }
        let lib_text = fs::read_to_string(&lib).unwrap_or_default();
        fs::write(&lib, format!("{}\n\nmod r2r_komut;\n", lib_text.trim_end())).ok();
        fs::write(&module, license_head(&lib_text) + include_str!("komut_modeli.rs")).ok();
        if port::cargo_ok(root, &c.pkg, &["--all-targets"]) {
            kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            report.push(format!(
                "`{}`: program çalıştırma (`Command`) Rattle'da düz veri, yalnız çalıştırma anı kapıda ({} dosya)",
                c.name,
                new.len()
            ));
        } else {
            for (f, t) in &old {
                fs::write(f, t).ok();
            }
            fs::remove_file(&module).ok();
            report.push(format!("`{}`: `Command` modeli derlenmedi, geri alındı", c.name));
        }
    }
    report
}

/// `std::process`'in `Command` ailesini anan yollar ve `use`'lar `crate::r2r_komut`'a döner. Değişmezse `None`.
fn rewrite(text: &str) -> Option<String> {
    struct V(Vec<(std::ops::Range<usize>, String)>);
    impl<'a> Visit<'a> for V {
        fn visit_path(&mut self, p: &'a syn::Path) {
            let s: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
            if s.len() >= 3 && s[0] == "std" && s[1] == "process" && NAMES.contains(&s[2].as_str()) {
                let from = p.leading_colon.map_or(p.segments[0].ident.span(), |c| c.span()).byte_range().start;
                self.0.push((from..p.segments[1].ident.span().byte_range().end, "crate::r2r_komut".into()));
            }
            visit::visit_path(self, p);
        }
        fn visit_item_use(&mut self, u: &'a syn::ItemUse) {
            let f = syn::File { shebang: None, attrs: vec![], items: vec![syn::Item::Use(u.clone())] };
            let ours = |p: &[String]| matches!(p, [a, b, c] if a == "std" && b == "process" && NAMES.contains(&c.as_str()));
            let names = incelt::use_names(&f);
            // `*` ya da öznitelikli `use` olduğu gibi kalır.
            if !super::imports(&f).1.is_empty() || !u.attrs.is_empty() || !names.iter().any(|(_, p)| ours(p)) {
                return;
            }
            let vis = quote::ToTokens::to_token_stream(&u.vis).to_string();
            let line = |(n, p): &(String, Vec<String>)| {
                let path = if ours(p) { format!("crate::r2r_komut::{}", p[2]) } else { p.join("::") };
                let alias = if p.last() == Some(n) { String::new() } else { format!(" as {n}") };
                format!("{vis} use {path}{alias};").trim_start().to_string()
            };
            let r = u.span().byte_range();
            self.0.push((r, names.iter().map(line).collect::<Vec<_>>().join(" ")));
        }
    }
    if !text.contains("process") {
        return None;
    }
    let ast = syn::parse_file(text).ok()?;
    let mut v = V(vec![]);
    v.visit_file(&ast);
    if v.0.is_empty() {
        return None;
    }
    v.0.sort_by_key(|e| std::cmp::Reverse(e.0.start));
    let mut out = text.to_string();
    for (r, t) in v.0 {
        out.replace_range(r, &t);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn komut_yollari_doner() {
        assert_eq!(
            rewrite("use std::process::{Command, ExitCode};\nfn a() -> std::process::Output { std::process::Command::new(\"x\"); std::process::id(); }\n").unwrap(),
            "use crate::r2r_komut::Command; use std::process::ExitCode;\nfn a() -> crate::r2r_komut::Output { crate::r2r_komut::Command::new(\"x\"); std::process::id(); }\n"
        );
        assert!(rewrite("use std::process::ExitCode;\nfn a() { std::process::exit(1) }\n").is_none());
    }
}
