//! `port --deps`: projenin kullandığı ama `kutuphaneler`'de olmayan kütüphaneler. crates.io'daki kaynakları projenin
//! `rattle-deps/kutuphaneler/` klasörüne kopyalanır ve alttan başlayarak tek tek Rattle'a çevrilir; geçenler kayıttaki
//! gibi kullanılır, geçmeyenler (nedeni raporda) eskisi gibi kabukta kalır. `rattle-deps` kendisi bir Rattle deposu gibi
//! görünür: `rattle` ve kayıttaki kütüphaneler oraya kısayoldur. Rust derlemesi değişmez.

use super::*;
use std::process::Command;

/// Klasörün adı; proje taranırken atlanır.
pub(crate) const DIR: &str = "rattle-deps";

struct Dep {
    name: String,
    version: String,
    dir: PathBuf,
    features: Vec<String>,
    /// Rattle'a neden denenmediği.
    skip: Option<String>,
}

/// Eksik kütüphaneleri çevirir. Döner: `--rattle` yerine geçecek klasör (eksik yoksa verilen) ve rapor satırları.
pub(crate) fn run(root: &Path, rattle: &Path, options: &[String]) -> Result<(PathBuf, Vec<String>), String> {
    let registry = rattle.join("kutuphaneler");
    let deps = missing(root, &registry, options)?;
    let over = root.join(DIR);
    if deps.is_empty() {
        return Ok((rattle.to_path_buf(), vec![]));
    }
    let libs = over.join("kutuphaneler");
    fs::create_dir_all(&libs).map_err(|e| format!("{}: {e}", libs.display()))?;
    link(&rattle.join("rattle"), &over.join("rattle"))?;
    for e in fs::read_dir(&registry).into_iter().flatten().flatten() {
        let to = libs.join(e.file_name());
        if !to.is_dir() || to.is_symlink() {
            link(&e.path(), &to)?;
        }
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (mut report, total) = (vec![], deps.len());
    for (n, d) in deps.iter().enumerate() {
        let what = format!("{} {}", d.name, d.version);
        if let Some(why) = &d.skip {
            report.push(format!("bağımlılık `{what}` çevrilmedi: {why}"));
            continue;
        }
        let to = libs.join(&d.name);
        if to.join("BUILD.bazel").exists() {
            report.push(format!("bağımlılık `{what}` daha önce çevrilmiş"));
            continue;
        }
        esay!("bağımlılık {}/{total}: {what}", n + 1);
        fs::remove_dir_all(&to).ok();
        copy(&d.dir, &to)?;
        let mut c = Command::new(&exe);
        c.args(["port", "--partial", "--no-shell", "--no-default-features", "--rattle"]).arg(&over).env("RUST2RATTLE_LANG", "en");
        if !d.features.is_empty() {
            c.args(["--features", &d.features.join(",")]);
        }
        let out = c.arg(&to).output().map_err(|e| format!("{}: {e}", exe.display()))?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        fs::write(over.join(format!("{}.md", d.name)), &text).ok();
        fs::remove_dir_all(to.join("target")).ok();
        if into_registry(&to) {
            let off = text.lines().filter(|l| l.starts_with("- partial:")).count();
            let proved = fs::read_to_string(to.join("BUILD.bazel")).is_ok_and(|b| b.contains(".kanitli\""));
            let proof = if proved { "" } else { "; kanıtı elle yazılmalı" };
            report.push(format!("bağımlılık `{what}` Rattle'a çevrildi, {off} öğesi kapalı{proof}"));
        } else {
            fs::remove_dir_all(&to).ok();
            report.push(format!("bağımlılık `{what}` çevrilemedi: {} (ayrıntı: {DIR}/{}.md)", reason(&text), d.name));
        }
    }
    // Kanıt sırası (`scripts/prove.sh`): alttakiler önce.
    let order: String = deps.iter().filter(|d| libs.join(&d.name).join("BUILD.bazel").exists() && !libs.join(&d.name).is_symlink()).map(|d| format!("{}\n", d.name)).collect();
    fs::write(over.join("order"), order).map_err(|e| e.to_string())?;
    Ok((over, report))
}

/// Özet tablosundaki neden: `| ad | no: ... | - | - |`.
fn reason(text: &str) -> String {
    text.lines().find_map(|l| l.split(" | ").nth(1).filter(|c| c.starts_with("no: "))).map(|c| c.split_once(": ").map_or(c, |(_, r)| r).to_string()).unwrap_or_else(|| "?".into())
}

/// `port`'un kendi başına proje sayıp yazdığı dosyaları kayıttaki kütüphaneninkine çevirir. Girmediyse `false`.
fn into_registry(dir: &Path) -> bool {
    let build = dir.join("BUILD.bazel");
    for f in ["MODULE.bazel", ".bazelrc", ".bazelignore", ".bazelversion"] {
        fs::remove_file(dir.join(f)).ok();
    }
    let Ok(text) = fs::read_to_string(&build) else { return false };
    // Köprülü kütüphanenin Rust tarafı Bazel'in crate deposunu ister; ortak kayıtta o yok.
    if text.contains("rust_deps") {
        return false;
    }
    fs::write(&build, text.replace("@rattle_kutuphaneler//", "//")).is_ok()
}

fn link(from: &Path, to: &Path) -> Result<(), String> {
    fs::remove_file(to).ok();
    #[cfg(unix)]
    return std::os::unix::fs::symlink(from, to).map_err(|e| format!("{}: {e}", to.display()));
    #[cfg(not(unix))]
    Err(format!("{}: {}", from.display(), to.display()))
}

/// Yalnız kütüphanenin kendisi: `tests/`, `benches/`, `examples/` ve test bağımlılıkları gelmez.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    fn tree(from: &Path, to: &Path, top: bool) -> std::io::Result<()> {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || top && matches!(name.as_str(), "tests" | "benches" | "examples" | "target" | "Cargo.lock" | "Cargo.toml.orig" | "BUILD.bazel") {
                continue;
            }
            if e.path().is_dir() {
                tree(&e.path(), &to.join(name), false)?;
            } else {
                fs::write(to.join(name), fs::read(e.path())?)?;
            }
        }
        Ok(())
    }
    tree(from, to, true).map_err(|e| format!("{}: {e}", to.display()))?;
    let manifest = to.join("Cargo.toml");
    let text = fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    fs::write(&manifest, library_only(&text)?).map_err(|e| format!("{}: {e}", manifest.display()))
}

/// Test bağımlılıkları ve kütüphane dışındaki hedefler çıkar; `[workspace]` üstteki projeden ayırır.
fn library_only(manifest: &str) -> Result<String, String> {
    let mut doc: toml::Table = manifest.parse().map_err(|e: toml::de::Error| e.to_string())?;
    let dev: Vec<String> = doc.get("dev-dependencies").and_then(|d| d.as_table()).into_iter().flat_map(|t| t.keys().cloned()).collect();
    for k in ["dev-dependencies", "test", "bench", "example", "bin"] {
        doc.remove(k);
    }
    for t in doc.get_mut("target").and_then(|t| t.as_table_mut()).into_iter().flat_map(|t| t.iter_mut()) {
        if let Some(t) = t.1.as_table_mut() {
            t.remove("dev-dependencies");
        }
    }
    // Yalnız testte bulunan bir bağımlılığın özelliğini açan özellik (`serde_test/std`) artık okunamaz.
    let kept = |k: &str| doc.get("dependencies").and_then(|d| d.get(k)).is_some() || doc.get("target").is_some_and(|t| t.to_string().contains(k));
    let gone: Vec<String> = dev.into_iter().filter(|d| !kept(d)).collect();
    for (_, v) in doc.get_mut("features").and_then(|f| f.as_table_mut()).into_iter().flat_map(|t| t.iter_mut()) {
        if let Some(a) = v.as_array_mut() {
            a.retain(|x| !x.as_str().and_then(|x| x.split_once('/')).is_some_and(|(d, _)| gone.iter().any(|g| g == d.trim_end_matches('?'))));
        }
    }
    if let Some(p) = doc.get_mut("package").and_then(|p| p.as_table_mut()) {
        for k in ["autobins", "autotests", "autobenches", "autoexamples"] {
            p.insert(k.into(), false.into());
        }
        p.remove("default-run");
    }
    doc.insert("workspace".into(), toml::Table::new().into());
    // İlk satır tablo başlığı olmasın: `\n[features]` arayan kurallar onu da bulsun.
    Ok(format!("# rust2rattle: yalnız kütüphanesi.\n{}", toml::to_string(&doc).map_err(|e| e.to_string())?))
}

/// Kayıtta olmayan bağımlılıklar, alttakiler önce. Kayıttakilerin altına bakılmaz: onlarınki de kayıtta.
fn missing(root: &Path, registry: &Path, options: &[String]) -> Result<Vec<Dep>, String> {
    let out = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--filter-platform", "x86_64-unknown-linux-gnu"])
        .args(options)
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let data: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    Ok(walk(&data, &|name| registry.join(name).is_dir()))
}

fn walk(data: &serde_json::Value, have: &dyn Fn(&str) -> bool) -> Vec<Dep> {
    let list = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
    let packages: HashMap<String, serde_json::Value> = list(&data["packages"]).into_iter().map(|p| (text(&p["id"]), p)).collect();
    let nodes: HashMap<String, serde_json::Value> = list(&data["resolve"]["nodes"]).into_iter().map(|n| (text(&n["id"]), n)).collect();
    let (mut out, mut seen) = (vec![], HashSet::new());
    // (kimlik, altındakiler bitti mi)
    let mut stack: Vec<(String, bool)> = list(&data["workspace_members"]).iter().rev().map(|m| (text(m), false)).collect();
    while let Some((id, done)) = stack.pop() {
        let (Some(p), Some(n)) = (packages.get(&id), nodes.get(&id)) else { continue };
        let name = text(&p["name"]);
        let own = p["source"].is_null();
        if done {
            if !own {
                out.push(Dep {
                    version: text(&p["version"]),
                    dir: PathBuf::from(text(&p["manifest_path"])).parent().unwrap_or(Path::new("")).to_path_buf(),
                    features: list(&n["features"]).iter().map(text).filter(|f| f != "default").collect(),
                    skip: outside(&name, p),
                    name,
                });
            }
            continue;
        }
        let kind = |k: &str| list(&p["targets"]).iter().any(|t| list(&t["kind"]).iter().any(|x| x == k));
        if !seen.insert(id.clone()) || !own && (have(&name) || kind("proc-macro")) {
            continue;
        }
        stack.push((id, true));
        if !own && outside(&name, p).is_some() {
            continue;
        }
        for d in list(&n["deps"]).iter().rev() {
            // `kind: null` olağan bağımlılık; `dev` ve `build` Rattle'a girmez.
            if list(&d["dep_kinds"]).iter().any(|k| k["kind"].is_null()) {
                stack.push((text(&d["pkg"]), false));
            }
        }
    }
    // Aynı kütüphanenin iki sürümü: kayıtta tek sürüm durur, projeye yakın olan (sonraki) kalır.
    let mut last: HashMap<String, usize> = HashMap::new();
    for (i, d) in out.iter().enumerate() {
        last.insert(d.name.clone(), i);
    }
    let mut i = 0;
    out.retain(|d| {
        i += 1;
        last[&d.name] == i - 1
    });
    out
}

/// İşletim sistemine ya da C kütüphanesine bağlanan: Rattle'a kanıtla giremez, Rust'ta kalır.
fn outside(name: &str, package: &serde_json::Value) -> Option<String> {
    let system = ["libc", "rustix", "errno", "nix", "mio", "socket2", "wasm-bindgen", "js-sys", "web-sys", "winapi", "windows", "objc", "objc2"];
    if package["links"].is_string() || name.ends_with("-sys") || system.contains(&name) || name.starts_with("windows-") {
        return Some("işletim sistemine ya da C'ye bağlanıyor, Rust'ta kalır".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eksikler_alttan_uste() {
        let p = |n: &str, own: bool, kind: &str| {
            serde_json::json!({"id": n, "name": n, "version": "1.0.0", "source": if own { None } else { Some("registry") },
                "manifest_path": format!("/r/{n}/Cargo.toml"), "targets": [{"kind": [kind]}], "links": null})
        };
        let d = |n: &str, kind: Option<&str>| serde_json::json!({"pkg": n, "dep_kinds": [{"kind": kind}]});
        let data = serde_json::json!({
            "packages": [p("a", true, "lib"), p("b", false, "lib"), p("c", false, "lib"), p("have", false, "lib"), p("under", false, "lib"),
                p("mac", false, "proc-macro"), p("t", false, "lib"), p("x-sys", false, "lib")],
            "workspace_members": ["a"],
            "resolve": {"nodes": [
                {"id": "a", "features": [], "deps": [d("b", None), d("have", None), d("mac", None), d("t", Some("dev"))]},
                {"id": "b", "features": ["default", "std"], "deps": [d("c", None), d("x-sys", None)]},
                {"id": "c", "features": [], "deps": []}, {"id": "have", "features": [], "deps": [d("under", None)]},
                {"id": "under", "features": [], "deps": []}, {"id": "mac", "features": [], "deps": []},
                {"id": "t", "features": [], "deps": []}, {"id": "x-sys", "features": [], "deps": []}]}
        });
        let got = walk(&data, &|n| n == "have");
        assert_eq!(got.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["c", "x-sys", "b"]);
        assert_eq!(got[2].features, ["std"]);
        assert!(got[1].skip.is_some() && got[0].skip.is_none());
    }

    #[test]
    fn yalniz_kutuphane() {
        let t = library_only("[package]\nname = \"a\"\nversion = \"1.0.0\"\n[dependencies]\nb = \"1\"\n[dev-dependencies]\nt = \"1\"\n[features]\nstd = [\"b/std\", \"t/std\"]\n[[bench]]\nname = \"x\"\n").unwrap();
        assert!(!t.contains("t/std") && t.contains("b/std") && !t.contains("bench]]") && t.contains("[workspace]"), "{t}");
    }
}
