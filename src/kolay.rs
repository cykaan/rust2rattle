//! `port --auto`: tek komutla, elle seçim yapmadan. `--partial --deps` ile çevirir; crate yalnız köprüsü yüzünden
//! girmiyorsa dosyaları ilk hâline getirir ve bir de kabuksuz (`--no-shell`) dener. Çevrilen bağımlılıklar kalır.

use super::*;
use std::process::Command;

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().to_string());
        let link = e.file_type().is_ok_and(|t| t.is_symlink());
        if link || name == "target" || name == ".git" || name == getir::DIR || name.starts_with("bazel-") {
            continue;
        }
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// `rest`: `port` ve `--auto` dışındaki argümanlar. Döner: çıkış kodu.
pub(crate) fn run(root: &Path, rest: &[String]) -> Result<i32, String> {
    let mut before = vec![];
    files(root, &mut before);
    let before: HashMap<PathBuf, Vec<u8>> = before.into_iter().filter_map(|p| fs::read(&p).ok().map(|t| (p, t))).collect();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let go = |extra: &[&str]| -> Result<(i32, String), String> {
        let out = Command::new(&exe)
            .args(["port", "--partial", "--deps"])
            .args(extra)
            .args(rest)
            .stderr(std::process::Stdio::inherit())
            .output()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        Ok((out.status.code().unwrap_or(1), String::from_utf8_lossy(&out.stdout).to_string()))
    };
    let (code, text) = go(&[])?;
    if code != 0 || !stuck_on_bridge(&text) {
        print!("{text}");
        return Ok(code);
    }
    esay!("köprü kurulamadı: dosyalar geri alındı, dışa dokunan kod kabuğa taşınmadan yeniden deneniyor");
    let mut now = vec![];
    files(root, &mut now);
    for p in now.iter().filter(|p| !before.contains_key(*p) && p.file_name().is_none_or(|n| n != "Cargo.lock")) {
        fs::remove_file(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    for (p, t) in &before {
        fs::write(p, t).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let (code, text) = go(&["--no-shell"])?;
    print!("{text}");
    Ok(code)
}

/// Özet tablosunda hiçbir crate girmediyse ve nedenlerden biri köprüyse.
fn stuck_on_bridge(text: &str) -> bool {
    let rows: Vec<&str> = text.lines().filter_map(|l| l.strip_prefix("| ")?.split(" | ").nth(1)).filter(|c| *c == "yes" || *c == "evet" || c.contains(": ")).collect();
    !rows.iter().any(|c| *c == "yes" || *c == "evet") && rows.iter().any(|c| c.contains("bridge") || c.contains("köprü") || c.contains("shelling") || c.contains("kabuklama"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn koprude_kalan() {
        let row = |c: &str| super::stuck_on_bridge(&format!("| Crate | In Rattle | Bridge | Checks |\n|---|---|---|---|\n| a | {c} | built | - |\n"));
        assert!(row("no: the bridge didn't compile when tried in Rust (1 items have to be written by hand)"));
        assert!(!row("yes") && !row("no: not a library"));
    }
}
