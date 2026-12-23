//! Derleme betiğini sabitleme (`rust2rattle pin`): Rattle'da `build.rs` yok. Betiğin çoğu yalnız
//! derleyiciyi yoklayıp `cargo:rustc-cfg=...` basar. Rattle tanımadığı her `cfg` adını kapalı sayar,
//! tanıdığı tek ayar `feature` (ve sabit hedef: x86-64 Linux). O yüzden betik bir kez Cargo'yla
//! çalıştırılır; açtığı her `cfg(X)` kaynakta `cfg(any(X, feature = "rattle"))` olur. Rust derlemesi
//! aynı kalır (`rattle` özelliği kapalı), Rattle'da betiğin bu makinedeki cevabı geçerli olur.
//! `cargo:rustc-env` değerleri `[package.metadata.rust2rattle] build_env` olarak saklanır ve
//! `port` onları Bazel'de `crate_env`'e yazar. Kütüphane bağlayan ya da `OUT_DIR`'a kod üreten
//! betik sabitlenmez.

use super::*;
use std::process::{Command, Stdio};

/// Betiğin bu makinedeki çıktısı.
#[derive(Default)]
struct Output {
    cfgs: Vec<String>,
    env: Vec<(String, String)>,
    libs: bool,
    /// Betiğin ürettiği dosyaların klasörü (`OUT_DIR`).
    out_dir: Option<PathBuf>,
}

/// `cargo check` çalıştırır, `pkg`'nin betiğinin ne bastığını okur.
fn run_script(dir: &Path, pkg: &str) -> Option<Output> {
    let out = Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["check", "-q", "--message-format=json", "--manifest-path"])
        .arg("Cargo.toml")
        .current_dir(dir)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let mut found = None;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if v["reason"] != "build-script-executed" {
            continue;
        }
        // package_id: "path+file:///.../x#name@1.0.0", ya da klasör adı paket adıysa "...x#1.0.0".
        let id = v["package_id"].as_str().unwrap_or("");
        let (path, frag) = id.rsplit_once('#').unwrap_or((id, ""));
        let name = match frag.split_once('@') {
            Some((n, _)) => n,
            None => path.rsplit('/').next().unwrap_or(""),
        };
        if name != pkg || !path.starts_with("path+") {
            continue;
        }
        let strs = |k: &str| -> Vec<String> {
            v[k].as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        let env = v["env"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        found = Some(Output {
            cfgs: strs("cfgs"),
            env,
            libs: !strs("linked_libs").is_empty() || !strs("linked_paths").is_empty(),
            out_dir: v["out_dir"].as_str().map(PathBuf::from),
        });
    }
    found
}

/// `cfg(...)`, `cfg!(...)` ve `cfg_attr(<koşul>, ...)` koşullarındaki `name` (ya da `name = "value"`)
/// yerine `any(<o>, feature = "rattle")` yazar. Döner: yeni metin ve değişen yer sayısı.
pub(crate) fn rewrite(text: &str, cfg: &str) -> (String, usize) {
    let (name, value) = match cfg.split_once('=') {
        Some((n, v)) => (n.trim(), Some(v.trim())),
        None => (cfg.trim(), None),
    };
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut n = 0;
    let mut i = 0;
    while i < b.len() {
        if !text.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let rest = &text[i..];
        let head = ["cfg_attr(", "cfg!(", "cfg("]
            .into_iter()
            .find(|h| rest.starts_with(h));
        let word_start = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        let Some(h) = head.filter(|_| word_start) else {
            i += 1;
            continue;
        };
        // Koşulun sonu: dengeli parantez; cfg_attr'da ilk üst düzey virgül.
        let start = i + h.len();
        let (mut depth, mut j, mut in_str) = (1usize, start, false);
        while j < b.len() {
            match b[j] {
                b'"' => in_str = !in_str,
                b'(' if !in_str => depth += 1,
                b')' if !in_str => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                b',' if !in_str && depth == 1 && h == "cfg_attr(" => break,
                _ => {}
            }
            j += 1;
        }
        let cond = &text[start..j];
        if !cond.is_ascii() {
            i = j.max(i + 1);
            continue;
        }
        let mut new = String::new();
        let mut k = 0;
        let cb = cond.as_bytes();
        let mut changed = false;
        while k < cb.len() {
            let ok_start = k == 0
                || !(cb[k - 1].is_ascii_alphanumeric() || cb[k - 1] == b'_' || cb[k - 1] == b'"');
            if ok_start && cond[k..].starts_with(name) {
                let after = k + name.len();
                let ok_end =
                    after == cb.len() || !(cb[after].is_ascii_alphanumeric() || cb[after] == b'_');
                if ok_end {
                    // `name = "value"` biçimi: değeri de eşleşmeli.
                    let tail = cond[after..].trim_start();
                    let has_eq = tail.starts_with('=');
                    let span_end = match (value, has_eq) {
                        (None, false) => Some(after),
                        (Some(v), true) => {
                            let t = tail[1..].trim_start();
                            t.starts_with(v).then(|| cond.len() - t.len() + v.len())
                        }
                        _ => None,
                    };
                    if let Some(e) = span_end {
                        new.push_str(&format!("any({}, feature = \"rattle\")", &cond[k..e]));
                        k = e;
                        changed = true;
                        continue;
                    }
                }
            }
            new.push(cb[k] as char);
            k += 1;
        }
        if changed && cond.is_ascii() {
            out.push_str(&text[last..start]);
            out.push_str(&new);
            last = j;
            n += 1;
        }
        i = j.max(i + 1);
    }
    out.push_str(&text[last..]);
    (out, n)
}

/// Cargo.toml'a `[package.metadata.rust2rattle] build_rs = "pinned"` ve `build_env` yazar.
fn record(manifest: &Path, env: &[(String, String)]) {
    let Ok(m) = fs::read_to_string(manifest) else {
        return;
    };
    if m.contains("[package.metadata.rust2rattle]") {
        return;
    }
    let mut s = String::from("\n[package.metadata.rust2rattle]\nbuild_rs = \"pinned\"\n");
    if !env.is_empty() {
        s.push_str("build_env = { ");
        s.push_str(
            &env.iter()
                .map(|(k, v)| format!("{k} = {}", toml::Value::String(v.clone())))
                .collect::<Vec<_>>()
                .join(", "),
        );
        s.push_str(" }\n");
    }
    fs::write(manifest, format!("{}\n{s}", m.trim_end())).unwrap();
}

/// Betiği sabitlenmiş mi (Cargo.toml'daki kayıt).
pub(crate) fn pinned(dir: &Path) -> bool {
    meta(dir).is_some_and(|t| t.get("build_rs").and_then(|v| v.as_str()) == Some("pinned"))
}

/// Saklanan `build_env`: Bazel'de `crate_env`.
pub(crate) fn build_env(dir: &Path) -> Vec<(String, String)> {
    meta(dir)
        .and_then(|t| t.get("build_env").and_then(|v| v.as_table()).cloned())
        .map(|t| {
            t.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn meta(dir: &Path) -> Option<toml::Table> {
    let m: toml::Table = fs::read_to_string(dir.join("Cargo.toml"))
        .ok()?
        .parse()
        .ok()?;
    m.get("package")?
        .get("metadata")?
        .get("rust2rattle")?
        .as_table()
        .cloned()
}

/// Projedeki her betikli crate'i sabitlemeyi dener. Döner: rapor satırları.
pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut report = Vec::new();
    for c in &crates {
        if !c.dir.join("build.rs").exists() || pinned(&c.dir) {
            continue;
        }
        let mut files = Vec::new();
        rust_files(&c.dir, &crate_dirs, &mut files);
        files.retain(|f| !f.ends_with("build.rs"));
        let uses_out_dir = files
            .iter()
            .any(|f| fs::read_to_string(f).is_ok_and(|t| t.contains("OUT_DIR")));
        let Some(o) = run_script(&c.dir, &c.pkg) else {
            report.push(format!(
                "`{}`: derleme betiği çalıştırılamadı, sabitlenmedi",
                c.name
            ));
            continue;
        };
        // `include!(concat!(env!("OUT_DIR"), "/x.rs"))`: betiğin bu makinede ürettiği dosya kaynağın yanına
        // (`__r2r_out/x.rs`) kopyalanır, Rattle derlemesi onu sabit yolla okur (serde_json'ın `private.rs`'i).
        let pinned_out = uses_out_dir && !o.libs && o.out_dir.as_deref().is_some_and(|d| pin_out_dir(&files, d));
        if pinned_out {
            report.push(format!(
                "`{}`: derleme betiğinin `OUT_DIR`'a ürettiği dosyalar kaynağa kopyalandı (Rattle'da sabit yolla okunur)",
                c.name
            ));
        }
        if o.libs || (uses_out_dir && !pinned_out) {
            report.push(format!(
                "`{}`: derleme betiği {}, sabitlenmedi",
                c.name,
                if o.libs {
                    "yerel kütüphane bağlıyor"
                } else {
                    "OUT_DIR'a kod üretiyor"
                }
            ));
            continue;
        }
        // Yedek: derlenmezse geri dönmek için.
        let originals: Vec<(PathBuf, String)> = files
            .iter()
            .filter_map(|f| Some((f.clone(), fs::read_to_string(f).ok()?)))
            .collect();
        let mut places = 0;
        for (f, text) in &originals {
            let mut t = text.clone();
            // Derleyiciye bağlanan kol (`wrap_proc_macro`): Rattle'da `proc_macro` yok, orada kapalı kalır.
            for cfg in o.cfgs.iter().filter(|c| !c.contains("proc_macro")) {
                let (nt, n) = rewrite(&t, cfg);
                t = nt;
                places += n;
            }
            if &t != text {
                fs::write(f, t).unwrap();
            }
        }
        let manifest = c.dir.join("Cargo.toml");
        let manifest_before = fs::read_to_string(&manifest).unwrap_or_default();
        if places > 0 {
            crate::kapat::ensure_rattle_feature(&manifest);
        }
        record(&manifest, &o.env);
        // İki derleme de geçmeli: olduğu gibi ve `--features rattle` ile.
        let ok = [vec![], vec!["--features", "rattle"]].iter().all(|extra| {
            if !extra.is_empty() && places == 0 {
                return true;
            }
            Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
                .args(["check", "-q", "--manifest-path"])
                .arg("Cargo.toml")
                .args(extra)
                .current_dir(&c.dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        });
        if !ok {
            for (f, text) in &originals {
                fs::write(f, text).unwrap();
            }
            fs::write(&manifest, manifest_before).unwrap();
            report.push(format!(
                "`{}`: sabitlenen betikle derlenmedi, geri alındı",
                c.name
            ));
            continue;
        }
        report.push(format!(
            "`{}`: derleme betiği sabitlendi ({} ayar, {places} yer{})",
            c.name,
            o.cfgs.len(),
            if o.env.is_empty() {
                String::new()
            } else {
                format!(", {} ortam değişkeni", o.env.len())
            }
        ));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::rewrite;

    #[test]
    fn adlı_ayar() {
        let src = "#[cfg(not(no_foo))]\nfn a() {}\n#[cfg(no_foobar)]\nfn b() { if cfg!(no_foo) {} }\n#[cfg_attr(no_foo, derive(no_foo))]\nstruct S;";
        let (t, n) = rewrite(src, "no_foo");
        assert_eq!(n, 3);
        assert!(t.contains("#[cfg(not(any(no_foo, feature = \"rattle\")))]"));
        assert!(t.contains("#[cfg(no_foobar)]"));
        assert!(t.contains("cfg!(any(no_foo, feature = \"rattle\"))"));
        assert!(t.contains("#[cfg_attr(any(no_foo, feature = \"rattle\"), derive(no_foo))]"));
    }

    #[test]
    fn değerli_ayar() {
        let src = "#[cfg(all(kind = \"fast\", kind = \"slow\"))]";
        let (t, n) = rewrite(src, "kind=\"fast\"");
        assert_eq!(n, 1);
        assert_eq!(
            t,
            "#[cfg(all(any(kind = \"fast\", feature = \"rattle\"), kind = \"slow\"))]"
        );
    }

    #[test]
    fn dizedeki_ad_değişmez() {
        let (t, n) = rewrite("#[cfg(feature = \"no_foo\")]", "no_foo");
        assert_eq!(n, 0);
        assert_eq!(t, "#[cfg(feature = \"no_foo\")]");
    }
}

/// `include!("uts46_mapping_table.rs");` (idna_mapping): Rattle'da `include!` yok. Kaynağın yanındaki dosya öğelerden
/// oluşuyorsa içeriği olduğu yere yazılır; iki derlemede de aynı kod.
pub(crate) fn inline_includes(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in &files {
            let Ok(text) = fs::read_to_string(f) else { continue };
            if !text.contains("include!(\"") {
                continue;
            }
            let mut n = 0;
            let lines: Vec<String> = text
                .lines()
                .map(|line| {
                    let name = line.strip_prefix("include!(\"").and_then(|r| r.split_once("\");")).map(|(n, _)| n);
                    let content = name.and_then(|n| fs::read_to_string(f.parent()?.join(n)).ok()).filter(|t| syn::parse_file(t).is_ok_and(|a| a.attrs.is_empty()));
                    match (name, content) {
                        (Some(name), Some(content)) => {
                            n += 1;
                            format!("// rattle-tr: `{name}` buraya açıldı (Rattle'da `include!` yok).\n{}", content.trim_end())
                        }
                        _ => line.to_string(),
                    }
                })
                .collect();
            if n > 0 && fs::write(f, lines.join("\n") + "\n").is_ok() {
                out.push(format!("{} {}: {n} `include!` yerinde açıldı", c.name, f.strip_prefix(root).unwrap_or(f).display()));
            }
        }
    }
    out
}

/// Her `include!(concat!(env!("OUT_DIR"), "/ad"))` için üretilen dosyayı `<dosyanın klasörü>/__r2r_out/ad`'a
/// kopyalar ve satırı Rust'ta aynı, Rattle'da sabit yollu iki satıra çevirir. `OUT_DIR`'ın başka bir kullanımı
/// varsa (ya da dosya yoksa) hiçbir şeye dokunmaz.
fn pin_out_dir(files: &[PathBuf], out_dir: &Path) -> bool {
    const HEAD: &str = "include!(concat!(env!(\"OUT_DIR\"), \"/";
    let mut plan: Vec<(PathBuf, String, Vec<String>)> = vec![];
    for f in files {
        let Ok(text) = fs::read_to_string(f) else { continue };
        if !text.contains("OUT_DIR") {
            continue;
        }
        let mut names = vec![];
        let mut rest = text.as_str();
        while let Some(i) = rest.find("OUT_DIR") {
            // Bu `OUT_DIR` bizim kalıbın içinde mi?
            let start = text.len() - rest.len() + i;
            let line_start = text[..start].rfind('\n').map_or(0, |p| p + 1);
            let line_end = text[start..].find('\n').map_or(text.len(), |p| start + p);
            let line = text[line_start..line_end].trim();
            // `include!(..); // generated by build.rs` (unicode-joining-type)
            let line = line.split_once(" //").map_or(line, |(code, _)| code.trim_end());
            let Some(name) = line
                .strip_prefix(HEAD)
                .and_then(|r| r.strip_suffix("\"));"))
                .filter(|n| !n.contains('"') && !n.contains(".."))
            else {
                return false;
            };
            if !out_dir.join(name).is_file() {
                return false;
            }
            names.push(name.to_string());
            rest = &text[line_end..];
        }
        plan.push((f.clone(), text, names));
    }
    for (f, text, names) in plan {
        let here = f.parent().unwrap_or(Path::new("."));
        let mut t = text;
        for name in names {
            // Rattle'da `include!` yok (ve `cfg` dışı bırakılmış `env!("OUT_DIR")` bile açılıyor): betiğin bu makinede
            // ürettiği dosyanın içeriği olduğu yere yazılır, iki derlemede de aynı (serde_core'un `private.rs`'i).
            let Ok(content) = fs::read_to_string(out_dir.join(&name)) else { return false };
            if syn::parse_file(&content).is_err() {
                return false; // öğe değil (ifade): yerinde açılamaz
            }
            let old = format!("{HEAD}{name}\"));");
            let new = format!(
                "// rattle-tr: derleme betiğinin ürettiği `{name}` buraya açıldı (Rattle'da derleme betiği ve `include!` yok).\n{}",
                content.trim_end()
            );
            t = t.replacen(&old, &new, 1);
            let _ = here;
        }
        let _ = fs::write(&f, t);
    }
    true
}
