//! Programın istediği kütüphane sürümü kayıttakinden farklıysa (`toml = "0.9"`, kayıtta 1.2.3) eşitlenir.
//!
//! Rattle derlemesi her durumda kayıttaki sürümü görür. Cargo eskisini çekerse Rust'taki bütün denetimler başka bir
//! kütüphaneyle yapılır ve API farkı ancak gerçek Rattle'da çıkar. Yeni sürümle derlenmeyen istek geri alınır ve
//! uyarı yazılır. Yalnız programlarda: kütüphanenin sürüm isteği onu kullananları da bağlar.

use super::*;

pub(crate) fn run(root: &Path, registry: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    crates.retain(|c| crate::program::is_program(&c.dir));
    if crates.is_empty() {
        return vec![];
    }
    let mut files: Vec<PathBuf> = crates.iter().map(|c| c.dir.join("Cargo.toml")).collect();
    files.push(root.join("Cargo.toml"));
    files.sort();
    files.dedup();
    let texts = || -> Vec<String> { files.iter().map(|f| fs::read_to_string(f).unwrap_or_default()).collect() };
    let names: std::collections::BTreeSet<String> = texts().iter().flat_map(|t| requests(t)).map(|r| r.name).collect();
    let mut out = Vec::new();
    for name in names {
        let Some(version) = registry_version(registry, &name) else { continue };
        let before = texts();
        let after: Vec<String> = before.iter().map(|t| raise(t, &name, &version)).collect();
        if after == before {
            continue;
        }
        let lock = fs::read_to_string(root.join("Cargo.lock")).ok();
        let write = |t: &[String]| files.iter().zip(t).for_each(|(f, t)| drop(fs::write(f, t)));
        write(&after);
        if crates.iter().all(|c| crate::port::cargo_ok(root, &c.pkg, &["--tests"])) {
            out.push(format!("`{name}` isteği kayıttaki sürüme ({version}) eşitlendi"));
        } else {
            write(&before);
            if let Some(l) = lock {
                fs::write(root.join("Cargo.lock"), l).ok();
            }
            out.push(format!(
                "DİKKAT: kod `{name}` {version} ile derlenmiyor, istek eski hâlinde; Rattle'da kayıttaki {version} kullanılır ve hata verebilir"
            ));
        }
    }
    out.extend(lock(root, registry, |root| crates.iter().all(|c| crate::port::cargo_ok(root, &c.pkg, &["--tests"]))));
    out
}

/// `Cargo.lock` uyumlu ama başka bir sürümde kalmışsa (serde 1.0.229, kayıtta 1.0.230) kayıttakine çekilir. serde'de
/// yama için de gerekir: türetilen kod sürümün adını taşır (`__private229`).
fn lock(root: &Path, registry: &Path, builds: impl Fn(&Path) -> bool) -> Option<String> {
    let file = root.join("Cargo.lock");
    let old = fs::read_to_string(&file).ok()?;
    let stale = stale(&old, |n| registry_version(registry, n));
    let mut done = Vec::new();
    for (name, from, to) in stale {
        // Bir önceki adım (serde) bunu (serde_core) zaten çekmiş olabilir; o zaman komut düşer, sorun değil.
        let ok = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["update", "-q", "-p", &format!("{name}@{from}"), "--precise", &to])
            .current_dir(root)
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            done.push(format!("{name} {from} → {to}"));
        }
    }
    if done.is_empty() {
        return None;
    }
    if builds(root) {
        return Some(format!("Cargo.lock kayıttaki sürümlere eşitlendi: {}", done.join(", ")));
    }
    fs::write(&file, old).ok();
    Some(format!("DİKKAT: kod kayıttaki sürümlerle derlenmiyor, Cargo.lock eski hâlinde: {}", done.join(", ")))
}

/// Kilitte kayıttakinden başka, uyumlu sürümde duran paketler: (ad, kilitteki, kayıttaki).
fn stale(lock: &str, version: impl Fn(&str) -> Option<String>) -> Vec<(String, String, String)> {
    let t: toml::Table = lock.parse().unwrap_or_default();
    let mut out: Vec<(String, String, String)> = t
        .get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let text = |k: &str| p.get(k).and_then(|v| v.as_str());
            let (name, have) = (text("name")?, text("version")?.split('+').next()?);
            text("source").filter(|s| s.starts_with("registry+"))?;
            let want = version(name)?;
            (want != have && compatible(have, &want)).then(|| (name.to_string(), have.to_string(), want))
        })
        .collect();
    // serde, serde_core'u tam sürümüyle ister: önce o.
    out.sort_by_key(|(n, _, _)| (n != "serde", n.clone()));
    out
}

fn registry_version(registry: &Path, name: &str) -> Option<String> {
    let t: toml::Table = fs::read_to_string(registry.join(name).join("Cargo.toml")).ok()?.parse().ok()?;
    let v = t.get("package")?.get("version")?.as_str()?;
    Some(v.split('+').next()?.to_string())
}

struct Request {
    name: String,
    /// Sürüm metninin yeri (tırnakların içi).
    at: std::ops::Range<usize>,
}

/// `[dependencies]` ve benzeri tablolardaki sürüm istekleri; `package = ..` ile adı değişen hariç.
fn requests(text: &str) -> Vec<Request> {
    let mut out = Vec::new();
    let (mut table, mut single, mut pos) = (false, None::<String>, 0);
    for line in text.split_inclusive('\n') {
        let start = pos;
        pos += line.len();
        let l = line.trim();
        if let Some(h) = l.strip_prefix('[').and_then(|h| h.split(']').next()) {
            table = h.ends_with("dependencies");
            single = h.rsplit_once("dependencies.").map(|(_, n)| n.trim_matches('"').to_string());
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value_at = start + key.len() + 1;
        let key = key.trim().trim_matches('"');
        let quoted = |from: usize| -> Option<std::ops::Range<usize>> {
            let a = from + text[from..pos].find('"')? + 1;
            Some(a..a + text[a..pos].find('"')?)
        };
        let (name, at) = if let Some(n) = single.as_ref().filter(|_| key == "version") {
            (n.clone(), quoted(value_at))
        } else if table && value.trim_start().starts_with('"') {
            (key.to_string(), quoted(value_at))
        } else if table && value.trim_start().starts_with('{') && !value.contains("package") {
            let at = value.find("version").and_then(|i| quoted(value_at + i));
            (key.to_string(), at)
        } else {
            continue;
        };
        out.extend(at.map(|at| Request { name, at }));
    }
    out
}

/// Cargo'nun uyumlu saydığı aralık: `1.x` için 1, `0.9.x` için 0.9. Yalnız düz ve `^`'li istek.
fn compatible(request: &str, version: &str) -> bool {
    let nums = |s: &str| -> Option<Vec<u64>> { s.split('.').take(3).map(|p| p.parse().ok()).collect() };
    let (Some(r), Some(v)) = (nums(request.trim().trim_start_matches('^')), nums(version)) else { return true };
    match r.iter().position(|n| *n != 0) {
        Some(i) => r[..=i] == v[..=i],
        None => v.starts_with(&r),
    }
}

fn raise(text: &str, name: &str, version: &str) -> String {
    let mut new = text.to_string();
    for r in requests(text).into_iter().rev() {
        if r.name == name && !compatible(&text[r.at.clone()], version) {
            new.replace_range(r.at, version);
        }
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kilitteki_eski_surum_bulunur() {
        let r = "source = \"registry+https://github.com/rust-lang/crates.io-index\"";
        let lock = format!(
            "[[package]]\nname = \"serde_core\"\nversion = \"1.0.229\"\n{r}\n[[package]]\nname = \"serde\"\nversion = \"1.0.229\"\n{r}\n\
             [[package]]\nname = \"rand\"\nversion = \"0.8.5\"\n{r}\n[[package]]\nname = \"itoa\"\nversion = \"1.0.1\"\n"
        );
        let v = |n: &str| Some(if n == "rand" { "0.9.0" } else { "1.0.230" }.to_string());
        let names: Vec<String> = stale(&lock, v).into_iter().map(|s| s.0).collect();
        assert_eq!(names, ["serde", "serde_core"]);
    }

    #[test]
    fn surum_istegi_esitlenir() {
        let t = "[package]\nversion = \"0.1.0\"\n[dependencies]\ntoml = { version = \"0.9\", features = [\"std\"] }\nminiz = \"0.8\" # not\nx = { package = \"toml\", version = \"0.5\" }\n[dependencies.serde]\nversion = \"1.0\"\n";
        assert!(raise(t, "toml", "1.2.3").contains("toml = { version = \"1.2.3\", features"));
        assert!(raise(t, "toml", "1.2.3").contains("version = \"0.5\""));
        assert!(raise(t, "miniz", "0.9.1").contains("miniz = \"0.9.1\" # not"));
        assert_eq!(raise(t, "serde", "1.0.230"), t);
        assert_eq!(raise(t, "package", "9.0.0"), t);
        assert!(raise(t, "serde", "2.0.0").contains("[dependencies.serde]\nversion = \"2.0.0\""));
    }

    #[test]
    fn uyumlu_aralik() {
        assert!(compatible("1", "1.2.3") && compatible("^0.9.1", "0.9.4") && compatible("0", "0.4.2"));
        assert!(!compatible("0.8", "0.9.1") && !compatible("0.9", "1.2.3") && !compatible("0.0.3", "0.0.4"));
        assert!(compatible(">=0.8, <2", "3.0.0") && compatible("*", "3.0.0"));
    }
}
