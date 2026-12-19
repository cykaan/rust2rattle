//! `port` (`çevir`): bir Rust projesini baştan sona Rattle'a hazırlar. Sırası: kabuklama, inceltme,
//! uyum denetimi, Rattle'a girecek crate'lerin seçimi, kabukların köprüsü, `cargo check` ile sınama,
//! Bazel dosyaları. Sonunda `bazel build //...` Rattle'ın derleyicisiyle derlenmeye hazırdır.

use super::*;
use std::fmt::Write as _;

/// Bazel dosyalarının üretildiğini gösteren ilk satır; yalnız bunu taşıyan dosyalar yeniden yazılır.
const MARK: &str = "# rust2rattle port üretti";

/// crates.io'dan gelen bir bağımlılık.
#[derive(Clone)]
struct Ext {
    /// Kodda geçen adı (`-` yerine `_`).
    key: String,
    package: String,
    version: String,
    default_features: bool,
    features: Vec<String>,
}

struct Info {
    name: String,
    pkg: String,
    dir: PathBuf,
    /// Bazel paketi (proje köküne göre klasör; kökse boş).
    rel: String,
    edition: String,
    path_deps: Vec<String>,
    ext: Vec<Ext>,
    /// Rattle'a girmiyorsa neden.
    out: Option<String>,
    bridged: bool,
    hand: Vec<String>,
    checked: Vec<String>,
}

pub(crate) fn run(
    root: &Path,
    rattle: &Path,
    available: &HashSet<String>,
    thin: bool,
) -> Result<(), String> {
    let root = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    // Kısayol çözülmez: `MODULE.bazel`'deki yol kullanıcının verdiği gibi kalsın (ör. ../rattle-tr).
    let rattle = std::path::absolute(rattle).map_err(|e| format!("{}: {e}", rattle.display()))?;
    let module_dir = rattle.join("rattle");
    if !module_dir.join("MODULE.bazel").exists() {
        return Err(format!(
            "{}: Rattle deposu değil (rattle/MODULE.bazel yok)",
            rattle.display()
        ));
    }
    // rattle-tr'nin `kutuphaneler/` klasöründe Rattle'a çevrilmiş kütüphaneler: kodları kabuğa gitmez.
    let ported: HashSet<String> = fs::read_dir(rattle.join("kutuphaneler"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().replace('-', "_"))
        .collect();
    let available: &HashSet<String> = &available.union(&ported).cloned().collect();
    let _ = KNOWN.set((uyum::library_names(&rattle), own_names(&root)));
    eprintln!("1/6 kabuklama");
    analyze(&root, available, Mode::Shell);
    if thin {
        eprintln!("2/6 inceltme (rust-analyzer; birkaç dakika sürebilir)");
        analyze(&root, available, Mode::Thin(None));
    } else {
        eprintln!("2/6 inceltme atlandı (--no-thin)");
    }
    eprintln!("3/6 uyum denetimi");
    let findings: HashMap<String, usize> = check_results(&root, Some(&rattle), available)
        .into_iter()
        .map(|(n, f)| (n, f.blockers.len()))
        .collect();

    eprintln!("4/6 Rattle'a girecek crate'ler");
    let mut crates = Vec::new();
    find_crates(&root, &mut crates);
    let workspace: toml::Table = fs::read_to_string(root.join("Cargo.toml"))
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or_default();
    let mut infos: Vec<Info> = crates
        .iter()
        .map(|c| {
            info(
                c,
                &root,
                &workspace,
                findings.get(&c.name).copied(),
                &rattle,
            )
        })
        .collect();
    infos.sort_by(|a, b| a.rel.cmp(&b.rel));
    exclude_dependents(&mut infos);

    eprintln!("5/6 köprüler ve sınama");
    for i in infos.iter_mut().filter(|i| i.out.is_none()) {
        let mut files = Vec::new();
        rust_files(&i.dir.join("src"), &HashSet::new(), &mut files);
        files.sort();
        for f in files.iter().filter(|f| {
            let n = f.file_name().unwrap_or_default().to_string_lossy();
            is_shell(&f.display().to_string()) && !n.starts_with("rattle_")
        }) {
            match kopru::bridge(f) {
                Ok(b) => {
                    i.bridged = true;
                    i.hand
                        .extend(b.hand.into_iter().map(|h| format!("kopru_{}: {h}", b.id)));
                }
                Err(e) if e.contains("modül olarak bulunamadı") => {}
                Err(e) => {
                    i.out = Some(format!("{}: köprü kurulamadı: {e}", f.display()));
                    break;
                }
            }
        }
        if i.out.is_some() {
            continue;
        }
        let mut runs = vec![vec![]];
        if i.bridged {
            runs.push(vec!["--features", "kopru-dene"]);
        }
        for extra in runs {
            let ok = std::process::Command::new(
                std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()),
            )
            .args(["check", "-q", "--tests", "-p", &i.pkg])
            .args(&extra)
            .current_dir(&root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
            let what = if extra.is_empty() {
                "cargo check".to_string()
            } else {
                format!("cargo check {}", extra.join(" "))
            };
            i.checked
                .push(format!("{what}: {}", if ok { "geçti" } else { "HATA" }));
            if !ok && i.out.is_none() {
                i.out = Some(if extra.is_empty() {
                    "kabuklamadan sonra derlenmedi".into()
                } else {
                    format!(
                        "köprü Rust'ta denenirken derlenmedi ({} öğe elle yazılmalı)",
                        i.hand.len()
                    )
                });
            }
        }
    }
    exclude_dependents(&mut infos);

    eprintln!("6/6 Bazel dosyaları");
    let written = bazel(&root, &module_dir, &infos)?;
    print!("{}", summary(&infos, &written));
    Ok(())
}

/// Rattle'a girmeyen bir crate'e bağlı olan da giremez.
fn exclude_dependents(infos: &mut [Info]) {
    loop {
        let outs: HashSet<String> = infos
            .iter()
            .filter(|i| i.out.is_some())
            .map(|i| i.name.clone())
            .collect();
        let known: HashSet<String> = infos.iter().map(|i| i.name.clone()).collect();
        let mut changed = false;
        for i in infos.iter_mut().filter(|i| i.out.is_none()) {
            if let Some(d) = i
                .path_deps
                .iter()
                .find(|d| outs.contains(*d) || !known.contains(*d))
            {
                i.out = Some(format!("`{d}`'e bağlı, o Rattle'a girmiyor"));
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn info(
    c: &Crate,
    root: &Path,
    workspace: &toml::Table,
    blockers: Option<usize>,
    rattle: &Path,
) -> Info {
    let doc: toml::Table = fs::read_to_string(c.dir.join("Cargo.toml"))
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or_default();
    let ws_deps = workspace
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.as_table());
    let mut path_deps = vec![];
    let mut ext = vec![];
    let mut tables = vec![];
    if let Some(t) = doc.get("dependencies").and_then(|d| d.as_table()) {
        tables.push(t);
    }
    if let Some(t) = doc.get("target").and_then(|t| t.as_table()) {
        tables.extend(
            t.values()
                .filter_map(|c| c.get("dependencies").and_then(|d| d.as_table())),
        );
    }
    for t in tables {
        for (key, spec) in t {
            let mut spec = spec.clone();
            if spec.get("workspace").and_then(|w| w.as_bool()) == Some(true)
                && let Some(w) = ws_deps.and_then(|d| d.get(key))
            {
                let extra = spec.get("features").cloned();
                spec = w.clone();
                if let (Some(toml::Value::Array(f)), Some(t)) = (extra, spec.as_table_mut()) {
                    let mut all = t
                        .get("features")
                        .and_then(|x| x.as_array())
                        .cloned()
                        .unwrap_or_default();
                    all.extend(f);
                    t.insert("features".into(), toml::Value::Array(all));
                }
            }
            if spec.get("path").is_some() {
                let pkg = spec.get("package").and_then(|p| p.as_str()).unwrap_or(key);
                path_deps.push(pkg.replace('-', "_"));
                continue;
            }
            let version = match &spec {
                toml::Value::String(v) => v.clone(),
                _ => spec
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("*")
                    .to_string(),
            };
            ext.push(Ext {
                key: key.replace('-', "_"),
                package: spec
                    .get("package")
                    .and_then(|p| p.as_str())
                    .unwrap_or(key)
                    .to_string(),
                version,
                default_features: spec
                    .get("default-features")
                    .and_then(|d| d.as_bool())
                    .unwrap_or(true),
                features: spec
                    .get("features")
                    .and_then(|f| f.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        }
    }
    let package = doc.get("package");
    let edition = match package.and_then(|p| p.get("edition")) {
        Some(toml::Value::String(e)) => e.clone(),
        Some(t) if t.get("workspace").is_some() => workspace
            .get("workspace")
            .and_then(|w| w.get("package"))
            .and_then(|p| p.get("edition"))
            .and_then(|e| e.as_str())
            .unwrap_or("2021")
            .to_string(),
        _ => "2021".into(),
    };
    let lib = doc.get("lib");
    let types: Vec<String> = lib
        .and_then(|l| l.get("crate-type"))
        .and_then(|t| t.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let out = if !c.dir.join("src/lib.rs").exists() {
        Some("kütüphane değil (src/lib.rs yok); Rattle'a şimdilik kütüphaneler giriyor".into())
    } else if lib
        .and_then(|l| l.get("proc-macro"))
        .and_then(|p| p.as_bool())
        == Some(true)
    {
        Some("procedural macro: Rattle'da yok".into())
    } else if !types.is_empty() && !types.iter().any(|t| t == "lib" || t == "rlib") {
        Some(format!(
            "yalnız {} olarak derleniyor (tarayıcı ya da C kütüphanesi)",
            types.join(", ")
        ))
    } else if let Some(e) = ext.iter().find(|e| {
        let d = rattle.join("kutuphaneler").join(&e.package);
        d.is_dir() && !d.join("BUILD.bazel").exists()
    }) {
        Some(format!(
            "`{}` Rattle'a çevrildi ama henüz Rattle'da derlenmedi (rattle-tr kutuphaneler/{0}, BUILD.bazel yok)",
            e.package
        ))
    } else if c.web {
        Some("tarayıcıya yazılmış (web-sys / wasm-bindgen): Rust'ta kalır".into())
    } else {
        match blockers {
            Some(0) => None,
            Some(n) => Some(format!(
                "uyum denetiminde {n} engel (`rust2rattle check` ayrıntıyı verir)"
            )),
            None => Some("uyum denetimi okuyamadı".into()),
        }
    };
    let rel = c
        .dir
        .strip_prefix(root)
        .unwrap_or(&c.dir)
        .to_string_lossy()
        .replace('\\', "/");
    Info {
        name: c.name.clone(),
        pkg: c.pkg.clone(),
        dir: c.dir.clone(),
        rel,
        edition,
        path_deps,
        ext,
        out,
        bridged: false,
        hand: vec![],
        checked: vec![],
    }
}

/// Dosyayı yazar; elle yazılmış (işaretsiz) bir dosyanın üstüne yazmaz.
fn write_marked(path: &Path, text: &str, written: &mut Vec<String>) -> Result<(), String> {
    if let Ok(old) = fs::read_to_string(path)
        && !old.starts_with(MARK)
    {
        written.push(format!("{} elle yazılmış, dokunulmadı", path.display()));
        return Ok(());
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    written.push(format!("{} yazıldı", path.display()));
    Ok(())
}

/// Crate ya da altındaki bir crate köprüden yabancı kod çağırıyor mu.
fn foreign_below(name: &str, by_name: &HashMap<&str, &Info>) -> bool {
    let i = by_name[name];
    i.bridged || i.path_deps.iter().any(|d| foreign_below(d, by_name))
}

fn label(rel: &str, target: &str) -> String {
    format!("//{rel}:{target}")
}

fn list(items: &[String]) -> String {
    if items.is_empty() {
        return "[]".into();
    }
    format!(
        "[\n{}    ]",
        items
            .iter()
            .map(|i| format!("        \"{i}\",\n"))
            .collect::<String>()
    )
}

fn bazel(root: &Path, module_dir: &Path, infos: &[Info]) -> Result<Vec<String>, String> {
    let mut written = vec![];
    let ins: Vec<&Info> = infos.iter().filter(|i| i.out.is_none()).collect();
    if ins.is_empty() {
        return Ok(written);
    }
    let by_name: HashMap<&str, &Info> = ins.iter().map(|i| (i.name.as_str(), *i)).collect();

    // Rattle'ın kendi ayarları: rules_rust sürümü, Rust derleyicisi, Bazel sürümü.
    let rattle_module =
        fs::read_to_string(module_dir.join("MODULE.bazel")).map_err(|e| e.to_string())?;
    let rules_rust = rattle_module
        .lines()
        .find(|l| l.contains("name = \"rules_rust\"") && l.contains("version"))
        .and_then(|l| l.split("version = \"").nth(1))
        .and_then(|v| v.split('"').next())
        .unwrap_or("0.74.0")
        .to_string();
    let toolchain = match (
        rattle_module.find("rust = use_extension("),
        rattle_module.find("use_repo(rust, \"rust_toolchains\")"),
    ) {
        (Some(a), Some(b)) if a < b => {
            rattle_module[a..b].to_string() + "use_repo(rust, \"rust_toolchains\")\n"
        }
        _ => return Err("Rattle'ın MODULE.bazel'inde Rust derleyici ayarı bulunamadı".into()),
    };
    let mut exts: Vec<Ext> = vec![];
    for e in ins.iter().flat_map(|i| &i.ext) {
        match exts.iter_mut().find(|x| x.package == e.package) {
            Some(x) => {
                for f in &e.features {
                    if !x.features.contains(f) {
                        x.features.push(f.clone());
                    }
                }
                x.default_features |= e.default_features;
            }
            None => exts.push(e.clone()),
        }
    }
    exts.sort_by(|a, b| a.package.cmp(&b.package));
    let name = root
        .file_name()
        .map(|n| {
            n.to_string_lossy()
                .to_lowercase()
                .replace(|c: char| !c.is_ascii_alphanumeric(), "_")
        })
        .unwrap_or_else(|| "proje".into());
    let mut m = format!(
        "{MARK}; elle değiştirirseniz bu satırı silin (silinmezse yeniden üretilir).\n\
         \"\"\"Projenin Rattle derlemesi. Cargo düzeni olduğu gibi kalır.\"\"\"\n\n\
         module(name = \"{name}\")\n\n\
         bazel_dep(name = \"rattle\")\nlocal_path_override(\n    module_name = \"rattle\",\n    path = \"{}\",\n)\n\n\
         bazel_dep(name = \"rules_rust\", version = \"{rules_rust}\")\n\n\
         # Kabukların Rust tarafı Rattle'ın kendi Rust derleyicisiyle derlensin diye Rattle'ın ayarlarının aynısı.\n\
         {toolchain}\nregister_toolchains(\"@rust_toolchains//:all\")\n",
        kopru::relative(root, module_dir)
    );
    if !exts.is_empty() {
        m += "\n# Kabukların dış kütüphaneleri, Cargo.toml'lardaki sürüm ve özelliklerle.\ncrate = use_extension(\"@rules_rust//crate_universe:extensions.bzl\", \"crate\")\n";
        for e in &exts {
            let _ = writeln!(
                m,
                "crate.spec(\n    default_features = {},\n    features = [{}],\n    package = \"{}\",\n    version = \"{}\",\n)",
                if e.default_features { "True" } else { "False" },
                e.features
                    .iter()
                    .map(|f| format!("\"{f}\""))
                    .collect::<Vec<_>>()
                    .join(", "),
                e.package,
                e.version
            );
        }
        m += "crate.from_specs(name = \"crates\")\nuse_repo(crate, \"crates\")\n";
    }
    write_marked(&root.join("MODULE.bazel"), &m, &mut written)?;
    for (f, t) in [
        (
            ".bazelrc",
            format!(
                "{MARK}.\nbuild --@rules_rust//rust/toolchain/channel=nightly\nbuild --incompatible_strict_action_env\nbuild --sandbox_default_allow_network=false\ntest --test_output=errors\ntry-import %workspace%/user.bazelrc\n"
            ),
        ),
        (".bazelignore", "target\n".into()),
    ] {
        if f == ".bazelignore" {
            if !root.join(f).exists() {
                fs::write(root.join(f), t).map_err(|e| e.to_string())?;
                written.push(format!("{f} yazıldı"));
            }
        } else {
            write_marked(&root.join(f), &t, &mut written)?;
        }
    }
    if let Ok(v) = fs::read_to_string(module_dir.join(".bazelversion"))
        && !root.join(".bazelversion").exists()
    {
        fs::write(root.join(".bazelversion"), v).map_err(|e| e.to_string())?;
    }
    if !root.join("BUILD.bazel").exists() && ins.iter().all(|i| !i.rel.is_empty()) {
        fs::write(root.join("BUILD.bazel"), format!("{MARK}.\n")).map_err(|e| e.to_string())?;
    }

    for i in &ins {
        let mut deps = vec!["@rattle//library/std".to_string()];
        let mut rdeps = vec![];
        let mut aliases = vec![];
        for d in &i.path_deps {
            let o = by_name[d.as_str()];
            deps.push(label(&o.rel, &o.name));
            let l = label(&o.rel, &format!("{}_rust", o.name));
            aliases.push(format!("        \"{l}\": \"{}\",\n", o.name));
            rdeps.push(l);
        }
        for e in &i.ext {
            let l = format!("@crates//:{}", e.package);
            if e.key != e.package.replace('-', "_") {
                aliases.push(format!("        \"{l}\": \"{}\",\n", e.key));
            }
            rdeps.push(l);
        }
        let n = &i.name;
        let mut b = format!(
            "{MARK}; elle değiştirirseniz bu satırı silin (silinmezse yeniden üretilir).\n\n\
             load(\"@rattle//bazel:rules.bzl\", \"rattle_library\", \"rattle_test\")\n\
             load(\"@rules_rust//rust:defs.bzl\", \"rust_library\")\n\n"
        );
        // Yabancı kod çağıran bir crate'in test programı libc ile başlar: Rattle bunu açıkça ister.
        let test_cc = if foreign_below(&i.name, &by_name) {
            "    cc_deps = [],\n"
        } else {
            ""
        };
        let (features, rust_deps) = if i.bridged {
            (
                "    crate_features = [\"rattle\"],\n".to_string(),
                format!("    rust_deps = [\":{n}_rust\"],\n"),
            )
        } else {
            (String::new(), String::new())
        };
        let _ = write!(
            b,
            "# Rattle'da, kanıtsız: derlenir ve testleri çalışır.\nrattle_library(\n    name = \"{n}\",\n{features}    proved = False,\n    root = \"src/lib.rs\",\n{rust_deps}    visibility = [\"//visibility:public\"],\n    deps = {},\n)\n\n\
             rattle_test(\n    name = \"{n}_test\",\n    size = \"large\",\n{test_cc}    crate = \":{n}\",\n    proved = False,\n)\n",
            list(&deps)
        );
        if !i.bridged {
            let kdeps: Vec<String> = deps
                .iter()
                .map(|d| {
                    if d.starts_with("//") {
                        format!("{d}_kanitli")
                    } else {
                        d.clone()
                    }
                })
                .collect();
            let all_pure = i.path_deps.iter().all(|d| !by_name[d.as_str()].bridged);
            if all_pure {
                let _ = write!(
                    b,
                    "\n# Rattle'da, kanıtlı: tanımsız davranış olmadığı kanıtlanır (sözleşme gerekmez).\nrattle_library(\n    name = \"{n}_kanitli\",\n    root = \"src/lib.rs\",\n    visibility = [\"//visibility:public\"],\n    deps = {},\n)\n\n\
                     rattle_test(\n    name = \"{n}_kanitli_test\",\n    size = \"large\",\n    crate = \":{n}_kanitli\",\n)\n",
                    list(&kdeps)
                );
            }
        }
        let rust_features = if i.bridged {
            "    crate_features = [\"kopru\"],\n"
        } else {
            ""
        };
        let alias_text = if aliases.is_empty() {
            String::new()
        } else {
            format!("    aliases = {{\n{}    }},\n", aliases.concat())
        };
        let _ = write!(
            b,
            "\n# Rust'ta: {}\nrust_library(\n    name = \"{n}_rust\",\n    srcs = glob([\"src/**/*.rs\"]),\n{alias_text}{rust_features}    crate_root = \"src/lib.rs\",\n    edition = \"{}\",\n    visibility = [\"//visibility:public\"],\n    deps = {},\n)\n",
            if i.bridged {
                "gerçek kabuk ve Rattle'ın çağırdığı köprü."
            } else {
                "köprülü bir crate buna bağlıysa onun Rust tarafı için."
            },
            i.edition,
            list(&rdeps)
        );
        write_marked(&i.dir.join("BUILD.bazel"), &b, &mut written)?;
    }
    Ok(written)
}

fn summary(infos: &[Info], written: &[String]) -> String {
    let ins: Vec<&Info> = infos.iter().filter(|i| i.out.is_none()).collect();
    let mut s = format!(
        "# Rattle'a çeviri\n\n{} crate'ten {}'i Rattle'a giriyor.\n\n| Crate | Rattle'da | Köprü | Sınama |\n|---|---|---|---|\n",
        infos.len(),
        ins.len()
    );
    for i in infos {
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} |",
            if i.rel.is_empty() { &i.name } else { &i.rel },
            match &i.out {
                None => "girer".to_string(),
                Some(why) => format!("girmez: {why}"),
            },
            if !i.bridged {
                "-".to_string()
            } else if i.hand.is_empty() {
                "kuruldu".into()
            } else {
                format!("kuruldu, {} elle", i.hand.len())
            },
            if i.checked.is_empty() {
                "-".into()
            } else {
                i.checked.join("; ")
            }
        );
    }
    let hand: Vec<&String> = ins.iter().flat_map(|i| &i.hand).collect();
    if !hand.is_empty() {
        s += "\n## Köprüde elle yazılacaklar\n\nRattle tarafında `unimplemented!` ile duruyorlar; derleme geçer, çağrılırsa durur.\n\n";
        for h in hand {
            let _ = writeln!(s, "- {h}");
        }
    }
    s += "\n## Dosyalar\n\n";
    for w in written {
        let _ = writeln!(s, "- {w}");
    }
    if !ins.is_empty() {
        s += "\n## Sonra\n\n```sh\nbazel build //...   # Rattle'da derle (Rattle'ın derleyicisi rattle/build'de olmalı)\nbazel test //...    # testler Rattle'da; `_kanitli` hedefleri kanıtı da yapar\n```\n";
    }
    s
}
