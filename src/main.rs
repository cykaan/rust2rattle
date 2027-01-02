//! rust2rattle: bir Rust projesindeki fonksiyonları tarar ve hangilerinin Rattle'a
//! olduğu gibi taşınabileceğini (saf), hangilerinin dışa bağlı olduğunu raporlar.
//!
//! Kullanım: `rust2rattle <proje-klasörü>`; rapor Markdown olarak ekrana yazılır.
//! `rust2rattle kabukla <proje-klasörü>`: dışa doğrudan dokunan kodu kabuk dosyalarına taşır (dosyaları değiştirir).
//! `rust2rattle incelt [--hedef <hedef>] <proje-klasörü>`: kabuktaki saf hesabı rust-analyzer'la geri alır.
//! Her komutun İngilizce adı da var: shell (kabukla), thin (incelt), check (uyum), bridge (kopru);
//! seçenekler: --target (--hedef), --ported (--var).
//! `rust2rattle port --rattle <rattle-tr> <proje>`: hepsi bir arada; sonunda Rattle'da (Bazel) derlenmeye hazır proje.
//! `rust2rattle sargi <proje>`: yalnız `struct X([T])` kuralını dener (geliştirirken).
//! `rust2rattle tipyaz [--hedef <hedef>] <proje>`: `as *const _` / `as *mut _` dönüşümlerine hedef tipi yazar, `fork()`/`try_fork()` çağrılarını `from_rng` yapar (rust-analyzer).
//! `rust2rattle betik <proje>`: derleme betiğini bir kez çalıştırır, açtığı `cfg`'leri `rattle` özelliğine bağlar.
//! `rust2rattle kopru <kabuk.rs>`: kabuğun arayüzünden Rattle köprüsünü (Rust tarafı, `kopru.rt`, Rattle tarafı) üretir.
//! `rust2rattle uyum --rattle <rattle-deposu> <proje-klasörü>`: Rattle'ın Rust lehçesinde takılacak yerleri işaretler.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use syn::visit::{self, Visit};

#[macro_use]
mod dil;

mod acici;
mod aile;
mod arama;
mod atomik;
mod ayikla;
mod ayrik;
mod bagla;
mod baslik;
mod bayt;
mod beklenen;
mod betik;
mod bicim;
mod birkez;
mod bol;
mod bosyer;
mod boylu;
mod cikar;
mod cyuz;
mod denetimli;
mod deyim;
mod dilim;
mod dilimptr;
mod dizi;
mod dongu;
mod duz;
mod esanli;
mod esit;
mod gercek;
mod getir;
mod guvenli;
mod hata;
mod havuz;
mod hucre;
mod igne;
mod imza;
mod incelt;
mod inek;
mod izdusum;
mod kabukla;
mod kalici;
mod kalip;
mod kapali;
mod kapat;
mod kapi;
mod karma;
mod kilit;
mod kismi;
mod kiyas;
mod kolay;
mod komut;
mod kopru;
mod kuresel;
mod kutu;
mod makro;
mod metin;
mod metinsi;
mod muhur;
mod olu;
mod parca;
mod pinmakro;
mod port;
mod program;
mod rastgele;
mod sabit;
mod sargi;
mod sistem;
mod son;
mod soyut;
mod sozdizim;
mod surec;
mod surum;
mod tablo;
mod takma;
mod tampon;
mod tarayici;
mod tipsayi;
mod tipyaz;
mod turet;
mod ucucu;
mod uygulama;
mod uyum;
mod vektor;
mod vektorsuz;
mod yazici;
mod yer;
mod yerel;
mod yuva;
mod zarf;

/// Ne yapılacak: rapor, kabuklama ya da inceltme (`--hedef` ile rust-analyzer'ın hedefi).
enum Mode {
    Report,
    Shell,
    Thin(Option<String>),
    Gate,
}

/// İşletim sistemine dokunan std modülleri: Rattle'ın std'sinde var ama kanıtı zor; engel değil, not.
const OS_MODULES: &[&str] = &["fs", "net", "process", "env", "io", "time", "thread", "os", "sync"];
/// Rattle'ın core/alloc/std kütüphanesinde de bulunan makrolar (rattle/library'den alındı).
const OK_MACROS: &[&str] = &[
    // Fonksiyon gövdesindeki `macro_rules!` tanımı bir çağrı değil; Rattle da derler (regex-automata).
    "macro_rules",
    "vec",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "matches",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "format",
    "format_args",
    "print",
    "println",
    "eprint",
    "eprintln",
    "write",
    "writeln",
    "dbg",
    "concat",
    "stringify",
    "include",
    "include_str",
    "line",
    "file",
    "column",
    "module_path",
    "env",
    "option_env",
    "cfg",
    "compile_error",
    "thread_local",
];

#[derive(Debug)]
struct Func {
    krate: String,
    name: String,
    file: String,
    line: usize,
    lines: usize,
    floats: bool,
    os: bool,
    /// `kabuk.rs` içinde: dış dünyaya açılan ince sınır. Rattle'da dış fonksiyon (FFI) olur;
    /// sözleşmesi kanıtsız kabul edilir. Onu çağıran fonksiyon bu yüzden dışa bağlı sayılmaz.
    sinir: bool,
    reasons: BTreeSet<String>,
    calls: BTreeSet<String>,
}

/// Sınır dosyası: adı `kabuk.rs` olan ya da bir `kabuk/` klasöründe duran dosya.
fn is_shell(file: &str) -> bool {
    file.ends_with("kabuk.rs") || file.contains("/kabuk/")
}

/// Dosyanın başındaki telif satırları (`// Copyright ..`; belge yorumu değil), sonunda boş satırla. Ondan ayrılan
/// dosyalar da bunlarla başlar (Apache-2.0, madde 4c).
fn license_head(text: &str) -> String {
    let head: Vec<&str> = text.lines().take_while(|l| l.starts_with("//") && !l.starts_with("//!") && (!l.starts_with("///") || l.starts_with("////"))).collect();
    let low = head.join("\n").to_lowercase();
    if low.contains("copyright") || low.contains("spdx-license") { head.join("\n") + "\n\n" } else { String::new() }
}

struct Crate {
    name: String,
    /// Cargo'daki adı (tireli olabilir) ve tarayıcıya mı yazılmış (web-sys / wasm-bindgen).
    pkg: String,
    web: bool,
    dir: PathBuf,
    external: HashSet<String>,
}

/// `cargo -p` için belirsiz olmayan ad: `ad@sürüm`. Test bağımlılıkları aynı crate'in başka bir sürümünü
/// çekince (itoa, proc-macro2) yalnız `-p ad` "ambiguous" der. Sürüm okunamazsa (çalışma alanından
/// miras) ad olduğu gibi kalır.
pub(crate) fn pkg_spec(root: &Path, pkg: &str) -> String {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    // Yoluyla: aynı ad ve sürüm crates.io'dan da gelebilir (winnow'u kullanan bir test bağımlılığı).
    crates
        .iter()
        .find(|c| c.pkg == pkg)
        .and_then(|c| {
            let doc: toml::Table = fs::read_to_string(c.dir.join("Cargo.toml")).ok()?.parse().ok()?;
            let version = doc.get("package")?.get("version")?.as_str()?.to_string();
            let dir = fs::canonicalize(&c.dir).ok()?;
            Some(format!("path+file://{}#{pkg}@{version}", dir.display()))
        })
        .unwrap_or_else(|| pkg.to_string())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    dil::choose(&mut args);
    match args.first().map_or("help", |a| a.as_str()) {
        "help" | "-h" | "--help" => {
            print!("{}", dil::help());
            return;
        }
        "-V" | "--version" => {
            println!("rust2rattle {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        _ if args.iter().any(|a| a == "--help" || a == "-h") => {
            print!("{}", dil::help());
            return;
        }
        _ => {}
    }
    // `--var glam,serde`: Rattle'a taşınmış (paket deposunda olan) kütüphaneler; engel sayılmaz.
    let mut available = HashSet::new();
    // İngilizce adlar da geçer (proje herkese açık): yalnız komut (ilk argüman) ve seçenekler çevrilir.
    if let Some(a) = args.first_mut() {
        let tr = match a.as_str() {
            "shell" => "kabukla",
            "thin" => "incelt",
            "check" => "uyum",
            "bridge" => "kopru",
            "expand" | "aç" => "ac",
            "cast" => "tipyaz",
            "pin" => "betik",
            "wire" => "bagla",
            "cevir" | "çevir" => "port",
            _ => "",
        };
        if !tr.is_empty() {
            *a = tr.into();
        }
    }
    for a in &mut args {
        match a.as_str() {
            "--target" => *a = "--hedef".into(),
            "--ported" => *a = "--var".into(),
            "--inceltme" => *a = "--no-thin".into(),
            "--partial" => *a = "--kismi".into(),
            "--features" => *a = "--ozellikler".into(),
            "--no-default-features" => *a = "--varsayilansiz".into(),
            "--closed-when-proved" => *a = "--kanitta-kapali".into(),
            "--without-serde" => *a = "--serdesiz".into(),
            "--no-shell" => *a = "--kabuksuz".into(),
            "--deps" => *a = "--eksikler".into(),
            _ => {}
        }
    }
    if let Some(i) = args.iter().position(|a| a == "--var") {
        let list = args.get(i + 1).cloned().unwrap_or_default();
        available.extend(list.split(',').filter(|x| !x.is_empty()).map(|x| x.replace('-', "_")));
        args.drain(i..(i + 2).min(args.len()));
    }
    let mut target = None;
    if let Some(i) = args.iter().position(|a| a == "--hedef") {
        target = args.get(i + 1).cloned();
        args.drain(i..(i + 2).min(args.len()));
    }
    if args.first().is_some_and(|a| a == "kopru") {
        let Some(shell) = args.get(1) else {
            eprintln!("usage: rust2rattle bridge <shell.rs>");
            std::process::exit(2);
        };
        if let Err(e) = kopru::run(Path::new(shell)) {
            esay!("rust2rattle kopru: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| a == "close") {
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        let root = fs::canonicalize(&root).unwrap_or(root);
        // SAFETY: tek iş parçacıklı başlangıç; başka iş parçacığı ortamı okumuyor.
        unsafe { std::env::set_var("RUSTFLAGS", "--cfg r2r_rustc --check-cfg cfg(r2r_rustc) --cap-lints warn") };
        yer::newer_rust(&root);
        let report = if args.iter().any(|a| a == "--count") { vec![] } else { kismi::close_at(&root, &std::io::read_to_string(std::io::stdin()).unwrap_or_default()) };
        for r in &report {
            println!("{}", dil::out(r));
        }
        let (off, all, macros) = kismi::share(&root);
        let made = if macros > 0 { format!(", {macros} makrodan üretilenler de (sayıya girmez)") } else { String::new() };
        println!("{}", dil::out(&format!("{off}/{all} işlev Rattle derlemesinde kapalı{made}")));
        std::process::exit(if report.is_empty() { 1 } else { 0 });
    }
    // Geliştirme: tek kuralı dönüştürülmüş bir projede çalıştırır (`rust2rattle kural kiyas .`).
    if args.first().is_some_and(|a| a == "kural") {
        let root = PathBuf::from(args.get(2).cloned().unwrap_or_else(|| ".".into()));
        let mut have = Vec::new();
        find_crates(&root, &mut have);
        program::find_parts(&root, &have.into_iter().flat_map(|c| c.external).collect());
        let lines = match args.get(1).map_or("", |s| s.as_str()) {
            "kiyas" => kiyas::run(&root),
            "baslik" => baslik::run(&root),
            "cikar" => cikar::run(&root),
            "arama" => arama::run(&root),
            "beklenen" => beklenen::run(&root),
            "imza" => imza::run(&root),
            "yazici" => yazici::run(&root),
            "metin" => metin::run(&root),
            "guvenli" => guvenli::run(&root),
            "esit" => esit::run(&root),
            "sargi" => sargi::run(&root),
            "dilimptr" => dilimptr::run(&root),
            "kuresel" => kuresel::run(&root),
            "yuva" => yuva::run(&root),
            "sabit" => sabit::run(&root),
            "uygulama" => uygulama::run(&root),
            "kalici" => kalici::run(&root),
            "soyut" => soyut::run(&root),
            "gercek" => gercek::run(&root),
            "yerel" => yerel::run(&root),
            "denetimli" => denetimli::run(&root),
            "bol" => bol::run(&root),
            "uzunmetin" => metin::split_long(&root),
            "tipsayi" => tipsayi::run(&root),
            "aile" => aile::run(&root),
            "boylu" => boylu::run(&root),
            "muhur" => muhur::run(&root),
            "tampon" => tampon::run(&root),
            "dongu" => dongu::run(&root),
            "pinmakro" => pinmakro::run(&root),
            "esanli" => esanli::run(&root),
            "zarf" => zarf::run(&root),
            "izdusum" => izdusum::run(&root),
            "son" => son::run(&root),
            "karma" => karma::run(&root),
            "kanit" => port::proof_twins(&root),
            "cyuz" => cyuz::run(&root),
            "metinsi" => metinsi::run(&root),
            "kutu" => kutu::run(&root),
            "kapali" => kapali::run(&root),
            "inek" => inek::run(&root),
            other => vec![format!("bilinmeyen kural: {other}")],
        };
        lines.iter().for_each(|l| say!("- {l}"));
        return;
    }
    if args.first().is_some_and(|a| a == "bagla") {
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        let mut have = Vec::new();
        find_crates(&root, &mut have);
        program::find_parts(&root, &have.into_iter().flat_map(|c| c.external).collect());
        for line in bagla::run(&root) {
            say!("- {line}");
        }
        return;
    }
    if args.first().is_some_and(|a| a == "betik") {
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        for line in betik::run(&root) {
            say!("{line}");
        }
        return;
    }
    // Tek kuralı, port'un geri kalanı olmadan dener (geliştirirken).
    if args.first().is_some_and(|a| a == "sargi") {
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        let mut all = Vec::new();
        find_crates(&root, &mut all);
        let _ = sabit::TESTS_BUILT.set(all.iter().map(|c| c.pkg.clone()).collect());
        for line in sargi::run(&root)
            .into_iter()
            .chain(kiyas::run(&root))
            .chain(beklenen::run(&root))
            .chain(imza::run(&root))
            .chain(yazici::run(&root))
            .chain(esit::run(&root))
            .chain(dilimptr::run(&root))
            .chain(igne::run(&root))
            .chain(gercek::run(&root))
            .chain(yerel::run(&root))
        {
            say!("{line}");
        }
        return;
    }
    if args.first().is_some_and(|a| a == "yerel") {
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        let mut all = Vec::new();
        find_crates(&root, &mut all);
        let _ = sabit::TESTS_BUILT.set(all.iter().map(|c| c.pkg.clone()).collect());
        for line in yerel::run(&root) {
            say!("{line}");
        }
        return;
    }
    if args.first().is_some_and(|a| a == "tipyaz") {
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        for line in tipyaz::run(&root, target.as_deref()) {
            say!("{line}");
        }
        return;
    }
    if args.first().is_some_and(|a| a == "ac") {
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        let mut crates = Vec::new();
        find_crates(&root, &mut crates);
        for c in &crates {
            match makro::expand_crate(&c.dir) {
                Ok((changed, problems)) => {
                    changed.iter().for_each(|f| say!("açıldı: {f}"));
                    problems.iter().for_each(|p| say!("açılamadı: {p}"));
                }
                Err(e) => esay!("{}: {e}", c.dir.display()),
            }
            match turet::expand_serde(&root, &c.dir, &c.pkg) {
                Ok((changed, problems)) => {
                    changed.iter().for_each(|f| say!("serde açıldı: {f}"));
                    problems.iter().for_each(|p| say!("açılamadı: {p}"));
                }
                Err(e) => esay!("{}: serde: {e}", c.dir.display()),
            }
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--serde") {
        if let Some(d) = args.get(i + 1) {
            let _ = bicim::SERDE.set(PathBuf::from(d));
        }
        args.drain(i..(i + 2).min(args.len()));
    }
    if args.first().is_some_and(|a| a == "bicim") {
        let (Some(root), Some(serde)) = (args.get(1), bicim::SERDE.get()) else {
            eprintln!("usage: rust2rattle bicim --serde <serde> <project>");
            std::process::exit(2);
        };
        let root = fs::canonicalize(root).unwrap_or_else(|_| PathBuf::from(root));
        for line in bicim::run(&root, serde) {
            say!("{line}");
        }
        return;
    }
    if args.first().is_some_and(|a| a == "port")
        && let Some(i) = args.iter().position(|a| a == "--auto")
    {
        args.remove(i);
        let Some(root) = args.last().filter(|r| args.len() > 1 && Path::new(r).is_dir()).cloned() else {
            esay!("usage: rust2rattle port --rattle <checkout> [options] <crate>; see rust2rattle --help");
            std::process::exit(2);
        };
        match kolay::run(Path::new(&root), &args[1..]) {
            Ok(code) => std::process::exit(code),
            Err(e) => {
                esay!("rust2rattle port: {e}");
                std::process::exit(1);
            }
        }
    }
    if args.first().is_some_and(|a| a == "port") {
        if let Some(i) = args.iter().position(|a| a == "--kismi") {
            args.remove(i);
            kismi::ON.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(i) = args.iter().position(|a| a == "--serdesiz") {
            args.remove(i);
            kapali::NO_SERDE.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let no_default = match args.iter().position(|a| a == "--varsayilansiz") {
            Some(i) => {
                args.remove(i);
                true
            }
            None => false,
        };
        if let Some(i) = args.iter().position(|a| a == "--kabuksuz") {
            args.remove(i);
            port::NO_SHELL.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let deps = match args.iter().position(|a| a == "--eksikler") {
            Some(i) => {
                args.remove(i);
                true
            }
            None => false,
        };
        let closed = args.iter().position(|a| a == "--kanitta-kapali").map(|i| args.drain(i..(i + 2).min(args.len())).nth(1).unwrap_or_default());
        let extra: Vec<String> = match args.iter().position(|a| a == "--ozellikler") {
            Some(i) => {
                let v = args.get(i + 1).cloned().unwrap_or_default();
                args.drain(i..(i + 2).min(args.len()));
                v.split(',').filter(|x| !x.is_empty()).map(String::from).collect()
            }
            None => vec![],
        };
        let thin = match args.iter().position(|a| a == "--no-thin") {
            Some(i) => {
                args.remove(i);
                false
            }
            None => true,
        };
        let rattle = match args.iter().position(|a| a == "--rattle") {
            Some(i) => {
                let r = args.get(i + 1).cloned();
                args.drain(i..(i + 2).min(args.len()));
                r
            }
            None => std::env::var("RATTLE_DIR").ok(),
        };
        let (Some(rattle), Some(root)) = (rattle, args.get(1).cloned()) else {
            esay!("usage: rust2rattle port --rattle <checkout> [options] <crate>; see rust2rattle --help");
            std::process::exit(2);
        };
        if let Some(f) = closed.filter(|f| !f.is_empty()) {
            port::close_when_proved(Path::new(&root), &f);
        }
        if (no_default || !extra.is_empty())
            && let Ok(r) = fs::canonicalize(&root)
        {
            let _ = port::FEATURES.set((r, no_default, extra));
        }
        if let Err(e) = port::run(Path::new(&root), Path::new(&rattle), &available, thin, deps) {
            esay!("rust2rattle port: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.first().is_some_and(|a| a == "uyum") {
        let rattle = match args.iter().position(|a| a == "--rattle") {
            Some(i) => {
                let r = args.get(i + 1).cloned();
                args.drain(i..(i + 2).min(args.len()));
                r
            }
            None => std::env::var("RATTLE_DIR").ok(),
        };
        let root = args.get(1).cloned().unwrap_or_else(|| ".".into());
        print!("{}", dil::out(&check_rattle(Path::new(&root), rattle.as_deref().map(Path::new), &available)));
        return;
    }
    // `kabukla --rattle <rattle-tr>`: Rattle'ın kütüphanesinde ve projede olmayan metotlar da dışa bağlı.
    if args.first().is_some_and(|a| a == "kabukla")
        && let Some(i) = args.iter().position(|a| a == "--rattle")
    {
        let r = PathBuf::from(args.get(i + 1).cloned().unwrap_or_default());
        args.drain(i..(i + 2).min(args.len()));
        let root = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
        let _ = KNOWN.set((uyum::library_names(&r), own_names(&root)));
    }
    let mode = match args.first().map(String::as_str) {
        Some("kabukla") => Mode::Shell,
        Some("incelt") => Mode::Thin(target),
        _ => Mode::Report,
    };
    if !matches!(mode, Mode::Report) {
        args.remove(0);
    }
    let root = args.first().cloned().unwrap_or_else(|| ".".into());
    if !Path::new(&root).is_dir() {
        eprintln!("rust2rattle: no folder `{root}`, and no such command; see rust2rattle --help");
        std::process::exit(2);
    }
    if !matches!(mode, Mode::Report) {
        analyze(Path::new(&root), &available, mode);
    }
    let (funcs, skipped) = analyze(Path::new(&root), &available, Mode::Report);
    print!("{}", dil::out(&report(&root, &funcs, &skipped, &available)));
}

/// Bütün crate'leri bulur, fonksiyonları toplar ve dolaylı bağımlılıkları işler.
/// `Shell`/`Thin` dosyaları yeniden yazar; rapor için yeniden çağrılmalı.
fn analyze(root: &Path, available: &HashSet<String>, mode: Mode) -> (Vec<Func>, Vec<String>) {
    let mut ra = match &mode {
        Mode::Thin(target) => Some(incelt::Ra::start(root, target.as_deref())),
        _ => None,
    };
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    for c in &mut crates {
        c.external.retain(|d| !available.contains(d));
    }
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut funcs = Vec::new();
    let mut skipped = Vec::new();
    let mut opaque: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut parsed = Vec::new();
        for f in files {
            let text = fs::read_to_string(&f).unwrap_or_default();
            match syn::parse_file(&text) {
                Ok(ast) => {
                    let rel = f.strip_prefix(root).unwrap_or(&f).display().to_string();
                    let (imports, globs) = imports(&ast);
                    let globs: Vec<String> = globs.into_iter().filter(|g| c.external.contains(g)).collect();
                    parsed.push((rel, ast, imports, globs, f, text));
                }
                Err(e) => skipped.push(format!("{} ({e})", f.display())),
            }
        }
        // 1. geçiş: crate'in kendi tipleri ve dış tipte alanları.
        let mut ctx = CrateCtx {
            c,
            local_macros: HashSet::new(),
            local_types: HashSet::new(),
            ext_fields: HashMap::new(),
            enabled: port::default_features(&c.dir).0,
            from_deps: c.external.clone(),
        };
        let deps = uyum::dependency_names(&c.dir);
        for (_, ast, ..) in &parsed {
            uyum::imported_names(ast, &deps, &mut ctx.from_deps);
            let mut t = TypeNames(&mut ctx.local_types, &mut ctx.local_macros);
            t.visit_file(ast);
        }
        for (_, ast, imports, globs, ..) in &parsed {
            let mut fv = FieldVisitor { ctx: &ctx, imports, globs, found: Vec::new() };
            fv.visit_file(ast);
            for (ty, field, why) in fv.found {
                ctx.ext_fields.entry(ty).or_default().insert(field, why);
            }
        }
        if let Some(ra) = &mut ra {
            let shells: Vec<PathBuf> = parsed.iter().map(|p| p.4.clone()).filter(|p| p.to_string_lossy().ends_with("_kabuk.rs")).collect();
            let n = incelt::crate_files(ra, &ctx, &shells, target_of(&mode));
            esay!("{}: {n} fonksiyon geri alındı", c.name);
            continue;
        }
        if matches!(mode, Mode::Shell) {
            if program::is_program(&c.dir) {
                for (_, ast, imports, globs, path, text) in &mut parsed {
                    if !is_shell(&path.display().to_string())
                        && let Some(new) = kismi::gate_fields(&ctx, text, ast, imports, globs)
                        && let Ok(a) = syn::parse_file(&new)
                    {
                        fs::write(&*path, &new).expect("dosya yazılamadı");
                        (*text, *ast) = (new, a);
                    }
                }
            }
            for (rel, ast, imports, globs, path, text) in &parsed {
                if let Some((parent, kabuk, moved)) = kabukla::file(&ctx, path, text, ast, imports, globs) {
                    let dest = path.with_file_name(format!("{}_kabuk.rs", path.file_stem().unwrap_or_default().to_string_lossy()));
                    fs::write(path, parent).expect("dosya yazılamadı");
                    fs::write(&dest, kabuk).expect("kabuk yazılamadı");
                    esay!("{rel}: {} öğe kabuğa → {}", moved.len(), moved.join(", "));
                }
            }
            continue;
        }
        // Programın kabukları Rattle'da kapıya bağlanır.
        if matches!(mode, Mode::Gate) {
            if program::is_program(&c.dir) {
                let names = opaque.entry(c.dir.clone()).or_default();
                let n: usize = parsed.iter().map(|(_, ast, _, _, path, _)| kapi::file(&ctx, path, ast, names)).sum();
                if n > 0 {
                    skipped.push(format!("`{}`: {n} kapı: kabuğun fonksiyonları Rattle'da dışarıdan bağlanan göstericiyle durur", c.name));
                }
            }
            continue;
        }
        // 2. geçiş: fonksiyonlar.
        for (rel, ast, imports, globs, ..) in &parsed {
            let mut v = ItemVisitor { ctx: &ctx, file: rel.clone(), imports, globs, impl_ty: None, out: &mut funcs };
            v.visit_file(ast);
        }
    }
    kapi::write_opaque(root, &opaque);
    propagate(&mut funcs);
    (funcs, skipped)
}

/// `rust2rattle uyum`: her crate'i Rattle'ın kurallarına göre tarar.
fn check_rattle(root: &Path, rattle: Option<&Path>, available: &HashSet<String>) -> String {
    uyum::report(&check_results(root, rattle, available))
}

/// Her crate'in uyum bulguları, crate adına göre sıralı.
fn check_results(root: &Path, rattle: Option<&Path>, available: &HashSet<String>) -> Vec<(String, uyum::Findings)> {
    let library = rattle.map(uyum::library_names).unwrap_or_default();
    if rattle.is_none() {
        esay!("--rattle verilmedi: kütüphane metotları denetlenmeyecek");
    }
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut parsed = Vec::new();
    let mut own = HashSet::new();
    for c in &mut crates {
        c.external.retain(|d| !available.contains(d));
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut asts = Vec::new();
        for f in files {
            let Ok(ast) = syn::parse_file(&fs::read_to_string(&f).unwrap_or_default()) else {
                continue;
            };
            own.extend(uyum::defined(&ast));
            asts.push((f.strip_prefix(root).unwrap_or(&f).display().to_string(), ast));
        }
        parsed.push(asts);
    }
    let mut results: Vec<(String, uyum::Findings)> = crates.iter().zip(&parsed).map(|(c, asts)| (c.name.clone(), uyum::check(c, asts, &library, &own))).collect();
    results.sort_by(|a, b| a.0.cmp(&b.0));
    results.dedup_by(|a, b| a.0 == b.0);
    results
}

fn target_of(mode: &Mode) -> Option<&str> {
    match mode {
        Mode::Thin(t) => t.as_deref(),
        _ => None,
    }
}

/// Kökten başlayarak `[package]` içeren her Cargo.toml'u bir crate sayar.
fn find_crates(dir: &Path, out: &mut Vec<Crate>) {
    let manifest = dir.join("Cargo.toml");
    if let Ok(text) = fs::read_to_string(&manifest)
        && let Ok(doc) = text.parse::<toml::Table>()
        && let Some(pkg) = doc.get("package").and_then(|p| p.get("name")).and_then(|n| n.as_str())
    {
        let mut external = HashSet::new();
        collect_deps(&doc, &mut external);
        // Varsayılanda kapalı isteğe bağlı bağımlılık (regex-automata'nın `log`'u, `logging` özelliğiyle gelir)
        // Rattle derlemesinde yok; ona dokunan kod da `cfg` ile düşer, dış kütüphane sayılmaz.
        let (_, on, optional) = port::default_features(dir);
        for p in optional.difference(&on) {
            external.remove(&p.replace('-', "_"));
        }
        // Tarayıcıya yazılmış: düz `[dependencies]`'de web-sys/wasm-bindgen var. Yalnız wasm hedefine
        // özel (`[target.'cfg(..wasm..)'.dependencies]`) ya da test bağımlılığı olan (fastrand, url) sayılmaz.
        let web = doc.get("dependencies").and_then(|d| d.as_table()).is_some_and(|d| d.contains_key("web-sys") || d.contains_key("wasm-bindgen"));
        out.push(Crate { name: pkg.replace('-', "_"), pkg: pkg.to_string(), web, dir: dir.to_path_buf(), external });
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        // Kısayollar (ör. Bazel'in `bazel-*` çıktıları) projenin parçası değil.
        let link = e.file_type().is_ok_and(|t| t.is_symlink());
        if p.is_dir() && !link && !name.starts_with('.') && !name.starts_with("bazel-") && name != "target" && name != bicim::DEPS && name != getir::DIR {
            find_crates(&p, out);
        }
    }
}

/// `path = ...` ile gelen bağımlılıklar projenin kendi kodudur; geri kalanı dış kütüphanedir.
fn collect_deps(doc: &toml::Table, out: &mut HashSet<String>) {
    for (key, val) in doc {
        let Some(table) = val.as_table() else {
            continue;
        };
        if key.ends_with("dependencies") && key != "dev-dependencies" {
            for (dep, spec) in table {
                let local = spec.as_table().is_some_and(|t| t.contains_key("path"));
                if !local {
                    // `package = "..."` ile yeniden adlandırılmışsa kodda anahtar adı kullanılır.
                    out.insert(dep.replace('-', "_"));
                }
            }
        } else if key == "target" {
            for cfg in table.values().filter_map(|v| v.as_table()) {
                collect_deps(cfg, out);
            }
        }
    }
}

fn rust_files(dir: &Path, crate_dirs: &HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
    let start = out.len();
    rust_files_all(dir, crate_dirs, out);
    // Varsayılanda kapalı bir özelliğin modülü (`#[cfg(feature = "arbitrary")] mod arbitrary;`) Rattle
    // derlemesinde yok: dosyaları taramaya, kabuklamaya ve denetime girmez (bitflags'in `external/arbitrary.rs`'i).
    if dir.file_name().is_some_and(|n| n == "src")
        && let Some(crate_dir) = dir.parent()
    {
        let off = disabled_modules(crate_dir, &out[start..]);
        if !off.is_empty() {
            let kept: Vec<PathBuf> = out.drain(start..).filter(|f| !off.iter().any(|o| f == o || f.starts_with(o))).collect();
            out.extend(kept);
        }
    }
}

/// Dosyanın en üst düzeyindeki modülleri ve makro çağrıları; ayrıştırılamıyorsa `None`. Aynı dosya her kural denemesinde
/// yeniden sorulur: metni değişmedikçe eski yanıt verilir, ikisinden de olmayan dosya hiç ayrıştırılmaz.
fn module_items(f: &Path) -> Option<Rc<Vec<syn::Item>>> {
    type Known = HashMap<PathBuf, (String, Option<Rc<Vec<syn::Item>>>)>;
    thread_local!(static KNOWN: RefCell<Known> = RefCell::default());
    let text = fs::read_to_string(f).ok()?;
    if !text.contains("mod") && !text.contains("cfg_select") {
        return None;
    }
    KNOWN.with_borrow_mut(|known| {
        if let Some((old, items)) = known.get(f)
            && *old == text
        {
            return items.clone();
        }
        let items = syn::parse_file(&text).ok().map(|file| Rc::new(file.items.into_iter().filter(|i| matches!(i, syn::Item::Mod(_) | syn::Item::Macro(_))).collect()));
        known.insert(f.to_path_buf(), (text, items.clone()));
        items
    })
}

/// Kapalı özellik altındaki `mod x;` bildirimlerinin dosya/dizin yolları. `cfg` içinde `feature = "X"`,
/// `all`, `any`, `not` değerlendirilir (`rattle` açık sayılır); başka bir koşul (`unix` gibi) bilinmez sayılır ve
/// modül kapatılmaz. `#[path = "imp_pl.rs"]` ile verilen dosya adı izlenir (once_cell'in `parking_lot` kolu).
fn disabled_modules(crate_dir: &Path, files: &[PathBuf]) -> Vec<PathBuf> {
    let (enabled, _, _) = port::default_features(crate_dir);
    let mut off = vec![];
    let mut edges: Vec<(PathBuf, Vec<PathBuf>, bool)> = vec![];
    for f in files {
        let Some(items) = module_items(f) else { continue };
        let dir = f.parent().unwrap_or(Path::new("."));
        let stem = f.file_stem().and_then(|x| x.to_str()).unwrap_or("");
        let base = if matches!(stem, "lib" | "main" | "mod") { dir.to_path_buf() } else { dir.join(stem) };
        // `cfg_select! { koşul => { .. } .. _ => { .. } }`: Rattle'da yalnız ilk doğru kol var; diğer kolların
        // dosya modülleri kapalı (parking_lot_core'un `windows/mod.rs`'i). Önce bilinmeyen koşul gelirse dokunulmaz.
        for item in items.iter() {
            if let syn::Item::Macro(mac) = item
                && mac.mac.path.segments.last().is_some_and(|s| s.ident == "cfg_select")
                && let Some(arms) = select_arms(&mac.mac.tokens)
            {
                let mut chosen = None;
                for (i, (cond, _)) in arms.iter().enumerate() {
                    let v = match cond {
                        None => Some(true),
                        Some(meta) => cfg_value(meta, &enabled),
                    };
                    match v {
                        Some(true) => {
                            chosen = Some(i);
                            break;
                        }
                        Some(false) => {}
                        None => break,
                    }
                }
                if let Some(c) = chosen {
                    for (i, (_, items)) in arms.iter().enumerate() {
                        if i == c {
                            continue;
                        }
                        for it in items {
                            if let syn::Item::Mod(m) = it
                                && m.content.is_none()
                            {
                                off.extend(mod_paths(dir, &base, m));
                            }
                        }
                    }
                }
            }
        }
        for item in items.iter() {
            let syn::Item::Mod(m) = item else { continue };
            if m.content.is_some() {
                continue;
            }
            let disabled = m.attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().ok().and_then(|meta| cfg_value(&meta, &enabled)) == Some(false));
            edges.push((f.clone(), mod_paths(dir, &base, m), disabled));
        }
    }
    // Erişilebilirlik: kapalı bir modülün alt modülleri de kapalı (getrandom'ın `getrandom.rs`'i kapalıyken
    // onun `#[path = "../utils/sys_fill_exact.rs"] mod utils;`'u da); aynı dosya başka yerde açık bildirilmişse
    // açık kalır (getrandom'ın `linux_raw`'ı: hem `getrandom_backend = "linux_raw"` hem `target_env = ""` altında).
    let under = |f: &PathBuf, c: &PathBuf| f == c || *f == c.join("mod.rs");
    let declared = |f: &PathBuf| edges.iter().any(|(_, cs, _)| cs.iter().any(|c| under(f, c)));
    let mut reach: HashSet<PathBuf> = files.iter().filter(|f| !declared(f)).cloned().collect();
    loop {
        let before = reach.len();
        for (parent, cs, disabled) in &edges {
            if *disabled || !reach.contains(parent) {
                continue;
            }
            for f in files {
                if cs.iter().any(|c| under(f, c)) {
                    reach.insert(f.clone());
                }
            }
        }
        if reach.len() == before {
            break;
        }
    }
    off.extend(files.iter().filter(|f| !reach.contains(*f)).cloned());
    off.retain(|o| !reach.contains(o));
    off
}

/// `a/b/../c` → `a/c` (dosya sistemine bakmadan).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Bir `mod ad;` bildiriminin dosya yolları (`#[path]` dosyanın kendi dizinine göre).
fn mod_paths(dir: &Path, base: &Path, m: &syn::ItemMod) -> Vec<PathBuf> {
    let path_attr = m.attrs.iter().find_map(|a| match &a.meta {
        syn::Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
            _ => None,
        },
        _ => None,
    });
    match path_attr {
        Some(p) => {
            let f = normalize(&dir.join(&p));
            // `windows/mod.rs` gibi: dizinin tamamı da kapalı.
            match (f.file_name().is_some_and(|n| n == "mod.rs"), f.parent()) {
                (true, Some(d)) => vec![f.clone(), d.to_path_buf()],
                _ => vec![f],
            }
        }
        None => {
            let name = m.ident.to_string();
            vec![base.join(format!("{name}.rs")), base.join(name)]
        }
    }
}

/// `cfg_select!` gövdesinin kolları: (koşul; `_` için `None`, kolun öğeleri). Ayrıştırılamazsa `None`.
pub(crate) fn select_arms(tokens: &proc_macro2::TokenStream) -> Option<Vec<(Option<syn::Meta>, Vec<syn::Item>)>> {
    use proc_macro2::TokenTree;
    let toks: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut arms = vec![];
    let mut i = 0;
    while i < toks.len() {
        // `=>`'a kadar koşul.
        let mut cond = proc_macro2::TokenStream::new();
        while i < toks.len() {
            if let TokenTree::Punct(p) = &toks[i]
                && p.as_char() == '='
                && let Some(TokenTree::Punct(q)) = toks.get(i + 1)
                && q.as_char() == '>'
            {
                break;
            }
            cond.extend([toks[i].clone()]);
            i += 1;
        }
        i += 2;
        let TokenTree::Group(g) = toks.get(i)? else { return None };
        i += 1;
        if let Some(TokenTree::Punct(p)) = toks.get(i)
            && p.as_char() == ','
        {
            i += 1;
        }
        let items = syn::parse2::<syn::File>(g.stream()).ok()?.items;
        let cond_s = cond.to_string();
        let meta = if cond_s.trim() == "_" { None } else { Some(syn::parse2::<syn::Meta>(cond).ok()?) };
        arms.push((meta, items));
    }
    Some(arms)
}

/// `cfg` koşulunun Rattle derlemesindeki değeri: açık özellikler ve `rattle` doğru; hedef Rattle'ınki
/// (x86-64 Linux, 64 bit, küçük sonlu, panik programı durdurur). Bilinmeyen koşul (`test`, `target_feature`) `None`.
/// Öznitelikler bu özelliklerle Rattle derlemesinde kapalı mı (bir `cfg` yanlış).
pub(crate) fn attrs_off(attrs: &[syn::Attribute], enabled: &[String]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("cfg") && a.parse_args::<syn::Meta>().ok().and_then(|m| cfg_value(&m, enabled)) == Some(false))
}

pub(crate) fn stmt_attrs(st: &syn::Stmt) -> &[syn::Attribute] {
    match st {
        syn::Stmt::Local(l) => &l.attrs,
        syn::Stmt::Macro(m) => &m.attrs,
        _ => &[],
    }
}

pub(crate) fn expr_attrs(e: &syn::Expr) -> &[syn::Attribute] {
    match e {
        syn::Expr::Block(b) => &b.attrs,
        syn::Expr::Call(c) => &c.attrs,
        syn::Expr::MethodCall(m) => &m.attrs,
        syn::Expr::Macro(m) => &m.attrs,
        syn::Expr::Path(p) => &p.attrs,
        syn::Expr::Struct(s) => &s.attrs,
        syn::Expr::Unsafe(u) => &u.attrs,
        syn::Expr::Match(m) => &m.attrs,
        syn::Expr::If(i) => &i.attrs,
        syn::Expr::Assign(a) => &a.attrs,
        syn::Expr::Return(r) => &r.attrs,
        _ => &[],
    }
}

/// `cfg_value`'ya özellik listesi yerine verilince: `rattle` dışındaki özellikler bilinmiyor sayılır.
pub(crate) const FEATURES_UNKNOWN: &str = "\u{0}bilinmez";

pub(crate) fn cfg_value(meta: &syn::Meta, enabled: &[String]) -> Option<bool> {
    // Rattle derleyicisinin tablosuyla birebir (rattle/compiler/syntax/expand/src/conditions.rt): tanınmayan ad
    // kapalıdır. Yalnız `test` ve `debug_assertions` derlemeye göre değişir: bilinmiyor.
    match meta {
        syn::Meta::Path(p) => {
            let name = p.get_ident()?.to_string();
            match name.as_str() {
                "test" | "debug_assertions" => None,
                "true" | "unix" => Some(true),
                _ => Some(false),
            }
        }
        syn::Meta::NameValue(nv) => {
            let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &nv.value else { return None };
            let v = s.value();
            let key = nv.path.get_ident()?.to_string();
            if key == "feature" && v != "rattle" && enabled.iter().any(|e| e == FEATURES_UNKNOWN) {
                return None;
            }
            Some(match key.as_str() {
                "feature" => v == "rattle" || enabled.contains(&v),
                "panic" => v == "abort",
                "target_abi" | "target_env" => v.is_empty(),
                "target_arch" => v == "x86_64",
                "target_endian" => v == "little",
                "target_family" => v == "unix",
                "target_has_atomic" => matches!(v.as_str(), "8" | "16" | "32" | "64" | "ptr"),
                "target_os" => v == "linux",
                "target_pointer_width" => v == "64",
                "target_vendor" => v == "unknown",
                _ => false,
            })
        }
        syn::Meta::List(list) => {
            let args = list.parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated).ok()?;
            let vals: Vec<Option<bool>> = args.iter().map(|m| cfg_value(m, enabled)).collect();
            if list.path.is_ident("not") {
                return match vals.as_slice() {
                    [v] => v.map(|b| !b),
                    _ => None,
                };
            }
            if list.path.is_ident("all") {
                if vals.contains(&Some(false)) {
                    return Some(false);
                }
                return if vals.iter().all(|v| *v == Some(true)) { Some(true) } else { None };
            }
            if list.path.is_ident("any") {
                if vals.contains(&Some(true)) {
                    return Some(true);
                }
                return if vals.iter().all(|v| *v == Some(false)) { Some(false) } else { None };
            }
            None
        }
    }
}

fn rust_files_all(dir: &Path, crate_dirs: &HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        // `rattle-deps`'teki kısayollar başkasının deposuna çıkar: oraya ne bakılır ne yazılır.
        if p.is_dir() && (p.ends_with(getir::DIR) || p.is_symlink()) {
            continue;
        }
        if p.is_dir() && !crate_dirs.contains(&p) {
            rust_files_all(&p, crate_dirs, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// `use` satırlarından: kısa ad → hangi kökten geldiği (örn. `Vec3` → `glam`).
/// Ayrıca `use kök::...::*` satırlarının köklerini döndürür.
fn imports(ast: &syn::File) -> (HashMap<String, Vec<String>>, Vec<String>) {
    fn walk(tree: &syn::UseTree, prefix: &mut Vec<String>, out: &mut HashMap<String, Vec<String>>, globs: &mut Vec<String>) {
        match tree {
            syn::UseTree::Path(p) => {
                prefix.push(p.ident.to_string());
                walk(&p.tree, prefix, out, globs);
                prefix.pop();
            }
            syn::UseTree::Name(n) => {
                let mut full = prefix.clone();
                full.push(n.ident.to_string());
                out.insert(n.ident.to_string(), full);
            }
            syn::UseTree::Rename(r) => {
                let mut full = prefix.clone();
                full.push(r.ident.to_string());
                out.insert(r.rename.to_string(), full);
            }
            syn::UseTree::Glob(_) => globs.extend(prefix.first().cloned()),
            syn::UseTree::Group(g) => g.items.iter().for_each(|t| walk(t, prefix, out, globs)),
        }
    }
    let (mut out, mut globs) = (HashMap::new(), Vec::new());
    for item in &ast.items {
        if let syn::Item::Use(u) = item {
            walk(&u.tree, &mut Vec::new(), &mut out, &mut globs);
        }
    }
    (out, globs)
}

/// `port` doldurur: (Rattle'ın kütüphanesindeki adlar, projenin kendi tanımladığı adlar). Doluysa
/// kabuklama, ikisinde de olmayan bir metot çağrısını dış kütüphane tipinin metodu sayar (ör.
/// `IndexMap::get_index`): kodu isimden okuyan araç değerin tipini bilmez, Rattle'ın derleyicisi bilir.
static KNOWN: std::sync::OnceLock<(HashSet<String>, HashSet<String>)> = std::sync::OnceLock::new();

/// Projedeki bütün crate'lerin kendi tanımladığı adlar (fonksiyon, metot, tip).
fn own_names(root: &Path) -> HashSet<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut own = HashSet::new();
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        for f in files {
            if let Ok(ast) = syn::parse_file(&fs::read_to_string(&f).unwrap_or_default()) {
                own.extend(uyum::defined(&ast));
            }
        }
    }
    own
}

struct CrateCtx<'a> {
    c: &'a Crate,
    /// Crate'in kendi `macro_rules!` makroları: Rattle bunları da derler.
    local_macros: HashSet<String>,
    /// Crate'in kendi tanımladığı tip adları (glob ile gelen dış adlardan ayırmak için).
    local_types: HashSet<String>,
    /// Tip → (alan → neden): dış kütüphane tipinde alanlar, örn. `World.world` → rapier3d.
    ext_fields: HashMap<String, HashMap<String, String>>,
    /// Varsayılanda açık özellikler. Bir kez hesaplanır: hesabı bütün kaynağı çözümler (her fonksiyonda
    /// yinelenince regex-syntax belleği tüketiyordu).
    enabled: Vec<String>,
    /// Dış crate'ler ve onlardan adıyla alınanlar: `Literal::i8_suffixed` (proc-macro2 makroyla üretiyor) bilinmeyen
    /// bir std fonksiyonu değil.
    from_deps: HashSet<String>,
}

/// Prelude'da olan, glob'dan gelmiş sayılmaması gereken adlar.
const PRELUDE: &[&str] = &[
    "Self",
    "Vec",
    "String",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Box",
    "Default",
    "Clone",
    "Copy",
    "Debug",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "Iterator",
    "IntoIterator",
    "From",
    "Into",
    "Fn",
    "FnMut",
    "FnOnce",
    "Sized",
    "Send",
    "Sync",
    "Drop",
    "ToString",
    "AsRef",
    "AsMut",
    "ToOwned",
    "Extend",
];

struct TypeNames<'a>(&'a mut HashSet<String>, &'a mut HashSet<String>);
impl<'ast> Visit<'ast> for TypeNames<'_> {
    fn visit_item_macro(&mut self, m: &'ast syn::ItemMacro) {
        if m.mac.path.is_ident("macro_rules")
            && let Some(name) = &m.ident
        {
            self.1.insert(name.to_string());
        }
    }
    fn visit_item_struct(&mut self, i: &'ast syn::ItemStruct) {
        self.0.insert(i.ident.to_string());
    }
    fn visit_item_enum(&mut self, i: &'ast syn::ItemEnum) {
        self.0.insert(i.ident.to_string());
        for v in &i.variants {
            self.0.insert(v.ident.to_string());
        }
    }
    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        self.0.insert(i.ident.to_string());
    }
    fn visit_item_type(&mut self, i: &'ast syn::ItemType) {
        self.0.insert(i.ident.to_string());
    }
    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        self.0.insert(i.ident.to_string());
    }
    fn visit_item_static(&mut self, i: &'ast syn::ItemStatic) {
        self.0.insert(i.ident.to_string());
    }
    fn visit_generics(&mut self, g: &'ast syn::Generics) {
        for t in g.type_params() {
            self.0.insert(t.ident.to_string());
        }
    }
}

struct FieldVisitor<'a> {
    ctx: &'a CrateCtx<'a>,
    imports: &'a HashMap<String, Vec<String>>,
    globs: &'a [String],
    found: Vec<(String, String, String)>,
}
impl<'ast> Visit<'ast> for FieldVisitor<'_> {
    fn visit_item_struct(&mut self, i: &'ast syn::ItemStruct) {
        for (n, f) in i.fields.iter().enumerate() {
            let mut b = BodyVisitor::new(self.ctx, self.imports, self.globs, None);
            b.visit_type(&f.ty);
            if let Some(why) = b.reasons.into_iter().next() {
                let name = f.ident.as_ref().map(|x| x.to_string()).unwrap_or(n.to_string());
                self.found.push((i.ident.to_string(), name, why));
            }
        }
    }
}

struct ItemVisitor<'a> {
    ctx: &'a CrateCtx<'a>,
    file: String,
    imports: &'a HashMap<String, Vec<String>>,
    globs: &'a [String],
    impl_ty: Option<String>,
    out: &'a mut Vec<Func>,
}

impl ItemVisitor<'_> {
    fn add(&mut self, ident: &syn::Ident, sig: &syn::Signature, body: &syn::Block, attrs: &[syn::Attribute]) {
        // Testler taşınmaz; onlar sözleşmelerin kaynağı olacak.
        if attrs.iter().any(|a| a.path().is_ident("test")) {
            return;
        }
        let name = match &self.impl_ty {
            Some(t) => format!("{t}::{ident}"),
            None => ident.to_string(),
        };
        let start = ident.span().start().line;
        let end = body.brace_token.span.close().end().line;
        let mut b = BodyVisitor::new(self.ctx, self.imports, self.globs, self.impl_ty.clone());
        // `unsafe` kabuk nedeni değil (bkz. kabukla.rs).
        if sig.asyncness.is_some() {
            b.os = true; // Rattle'da async var; kanıtı ise zor (bkz. REFERENCE.md, "Pinning and async").
        }
        b.visit_signature(sig);
        b.visit_block(body);
        b.reasons.extend(kabukla::attr_reasons(self.ctx, self.imports, self.globs, attrs));
        self.out.push(Func {
            krate: self.ctx.c.name.clone(),
            name,
            file: self.file.clone(),
            line: start,
            lines: end.saturating_sub(start) + 1,
            floats: b.floats,
            os: b.os,
            sinir: is_shell(&self.file),
            reasons: b.reasons,
            calls: b.calls,
        });
    }
}

impl<'ast> Visit<'ast> for ItemVisitor<'_> {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.add(&f.sig.ident, &f.sig, &f.block, &f.attrs);
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        let prev = self.impl_ty.take();
        if let syn::Type::Path(p) = &*i.self_ty {
            self.impl_ty = p.path.segments.last().map(|s| s.ident.to_string());
        }
        // `impl dış::Trait for Tip` kendi başına dışa bağlılık sayılmaz; metodun gövdesine bakılır.
        for item in &i.items {
            if let syn::ImplItem::Fn(f) = item {
                self.add(&f.sig.ident, &f.sig, &f.block, &f.attrs);
            }
        }
        self.impl_ty = prev;
    }
    fn visit_item_trait(&mut self, t: &'ast syn::ItemTrait) {
        let prev = self.impl_ty.replace(t.ident.to_string());
        for item in &t.items {
            if let syn::TraitItem::Fn(f) = item
                && let Some(body) = &f.default
            {
                self.add(&f.sig.ident, &f.sig, body, &f.attrs);
            }
        }
        self.impl_ty = prev;
    }
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        // `#[cfg(test)] mod tests` taşınmaz.
        if m.attrs.iter().any(|a| a.path().is_ident("cfg") && quote_tokens(a).contains("test")) {
            return;
        }
        visit::visit_item_mod(self, m);
    }
}

fn quote_tokens(a: &syn::Attribute) -> String {
    match &a.meta {
        syn::Meta::List(l) => l.tokens.to_string(),
        _ => String::new(),
    }
}

struct BodyVisitor<'a> {
    ctx: &'a CrateCtx<'a>,
    c: &'a Crate,
    imports: &'a HashMap<String, Vec<String>>,
    globs: &'a [String],
    impl_ty: Option<String>,
    /// Fonksiyonun kendi içindeki `use` satırlarından gelen adlar.
    inner: HashMap<String, Vec<String>>,
    reasons: BTreeSet<String>,
    calls: BTreeSet<String>,
    floats: bool,
    os: bool,
    /// Varsayılan özellikler: kapalı özellik altındaki ifade/deyim (`#[cfg(feature = "preserve_order")]`) sayılmaz.
    enabled: Vec<String>,
}

impl<'a> BodyVisitor<'a> {
    fn off(&self, attrs: &[syn::Attribute]) -> bool {
        attrs_off(attrs, &self.enabled)
    }
    fn new(ctx: &'a CrateCtx<'a>, imports: &'a HashMap<String, Vec<String>>, globs: &'a [String], impl_ty: Option<String>) -> Self {
        BodyVisitor {
            ctx,
            c: ctx.c,
            imports,
            globs,
            impl_ty,
            inner: HashMap::new(),
            reasons: BTreeSet::new(),
            calls: BTreeSet::new(),
            floats: false,
            os: false,
            enabled: ctx.enabled.clone(),
        }
    }

    /// Bir yolun tam kökünü bulur (`Vec3::new` → `glam::Vec3::new`) ve sınıflar.
    fn check(&mut self, segs: Vec<String>) {
        let Some(first) = segs.first() else { return };
        let full = match self.inner.get(first).or_else(|| self.imports.get(first)) {
            Some(imp) => imp.iter().cloned().chain(segs.iter().skip(1).cloned()).collect(),
            None => segs.clone(),
        };
        let root = full[0].as_str();
        if matches!(root, "std" | "core" | "alloc") {
            // Rattle'ın kütüphanesi program başlatamaz (REFERENCE.md, "What is missing").
            if full.get(1).is_some_and(|m| m == "process") && full.get(2).is_some_and(|t| t == "Command") {
                self.reasons.insert("std::process::Command: Rattle'da yok".into());
            } else if program::is_program(&self.c.dir) && full.get(1).is_some_and(|m| m == "os") && full.get(3).is_some_and(|m| m == "process" || m == "thread") {
                // Rattle'ın `std::os`'unda bunlar yok (`parent_id`, `CommandExt`); programda kapı kurulur.
                self.reasons.insert(format!("{}: Rattle'da yok", full.join("::")));
            } else if full.get(1).is_some_and(|m| OS_MODULES.contains(&m.as_str())) {
                self.os = true;
            }
        } else if self.c.external.contains(root) {
            self.reasons.insert(format!("dış kütüphane: {root}"));
        } else if let Some(g) = self.globs.first() {
            // shortcut: büyük harfle başlayan, crate'te tanımlı olmayan ad dış glob'dan gelmiş sayılır; küçük harfli glob fonksiyonları kaçabilir.
            let is_type = root.starts_with(|ch: char| ch.is_ascii_uppercase());
            if segs.len() == full.len() && is_type && !self.ctx.local_types.contains(root) && !PRELUDE.contains(&root) {
                self.reasons.insert(format!("dış kütüphane: {g} (glob)"));
            }
        }
        if matches!(segs.last().map(String::as_str), Some("f32" | "f64")) {
            self.floats = true;
        }
    }
}

impl<'ast> Visit<'ast> for BodyVisitor<'_> {
    fn visit_stmt(&mut self, st: &'ast syn::Stmt) {
        if !self.off(stmt_attrs(st)) {
            syn::visit::visit_stmt(self, st);
        }
    }
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        if !self.off(expr_attrs(e)) {
            syn::visit::visit_expr(self, e);
        }
    }
    fn visit_field(&mut self, f: &'ast syn::Field) {
        if !self.off(&f.attrs) {
            visit::visit_field(self, f);
        }
    }
    fn visit_variant(&mut self, v: &'ast syn::Variant) {
        if !self.off(&v.attrs) {
            visit::visit_variant(self, v);
        }
    }
    fn visit_arm(&mut self, a: &'ast syn::Arm) {
        if !self.off(&a.attrs) {
            syn::visit::visit_arm(self, a);
        }
    }
    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !self.off(&f.attrs) {
            syn::visit::visit_impl_item_fn(self, f);
        }
    }
    fn visit_item(&mut self, i: &'ast syn::Item) {
        let attrs: &[syn::Attribute] = match i {
            syn::Item::Fn(f) => &f.attrs,
            syn::Item::Use(u) => &u.attrs,
            syn::Item::Impl(x) => &x.attrs,
            syn::Item::Const(c) => &c.attrs,
            syn::Item::Static(s) => &s.attrs,
            _ => &[],
        };
        if !self.off(attrs) {
            syn::visit::visit_item(self, i);
        }
    }
    fn visit_path(&mut self, p: &'ast syn::Path) {
        let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        // Çağrı anahtarı: `Tip::ad` ya da serbest fonksiyon için yalnız `ad`.
        // Tek kelimelik adlar değişken de olabilir; onlar yalnız `visit_expr_call`'da sayılır.
        if let [.., ty, name] = segs.as_slice() {
            let ty = if ty == "Self" { self.impl_ty.clone().unwrap_or_default() } else { ty.clone() };
            self.calls.insert(format!("{ty}::{name}"));
            self.calls.insert(format!("{ty}/{name}")); // `rr_nav::f` gibi crate adıyla çağrı
        }
        self.check(segs);
        visit::visit_path(self, p);
    }
    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = &*c.func
            && let [one] = p.path.segments.iter().collect::<Vec<_>>().as_slice()
        {
            self.calls.insert(format!("{}/{}", self.c.name, one.ident));
        }
        if let syn::Expr::Path(p) = &*c.func
            && let Some((library, own)) = KNOWN.get()
        {
            let segs: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
            if let Some(why) = uyum::unknown_assoc(&segs, library, own, &self.ctx.from_deps) {
                self.reasons.insert(format!("bilinmeyen fonksiyon: {why}"));
            }
        }
        visit::visit_expr_call(self, c);
    }
    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        self.calls.insert(format!(".{}/{}", self.c.name, m.method));
        let name = m.method.to_string();
        if let Some((library, own)) = KNOWN.get()
            && !library.contains(&name)
            && !own.contains(&name)
        {
            self.reasons.insert(format!("bilinmeyen metot: .{name}() (dış kütüphane tipinin olabilir)"));
        }
        visit::visit_expr_method_call(self, m);
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        let name = m.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
        // `--rattle` ile Rattle'ın kütüphanesindeki makrolar da bilinir (ör. `ptr::addr_of_mut!`).
        let in_rattle = KNOWN.get().is_some_and(|(library, _)| library.contains(&format!("{name}!")));
        // Programda gömülü dosya Rattle'da sabit bayt dizisi olur (`metin`).
        let embedded = name == "include_bytes" && program::is_program(&self.c.dir);
        if !embedded && !OK_MACROS.contains(&name.as_str()) && !self.ctx.local_macros.contains(&name) && !in_rattle {
            self.reasons.insert(format!("makro: {name}!"));
        }
        visit::visit_macro(self, m);
    }
    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        let file = syn::File { shebang: None, attrs: Vec::new(), items: vec![syn::Item::Use(u.clone())] };
        let (names, globs) = imports(&file);
        self.inner.extend(names);
        for g in globs.iter().filter(|g| self.c.external.contains(*g)) {
            self.reasons.insert(format!("dış kütüphane: {g}"));
        }
    }
    fn visit_expr_field(&mut self, e: &'ast syn::ExprField) {
        if let (syn::Expr::Path(base), Some(ty)) = (&*e.base, &self.impl_ty)
            && base.path.is_ident("self")
        {
            let field = match &e.member {
                syn::Member::Named(i) => i.to_string(),
                syn::Member::Unnamed(i) => i.index.to_string(),
            };
            if let Some(why) = self.ctx.ext_fields.get(ty).and_then(|m| m.get(&field)) {
                self.reasons.insert(format!("{why} (self.{field})"));
            }
        }
        visit::visit_expr_field(self, e);
    }
    fn visit_expr_await(&mut self, a: &'ast syn::ExprAwait) {
        self.os = true;
        visit::visit_expr_await(self, a);
    }
    fn visit_lit_float(&mut self, _: &'ast syn::LitFloat) {
        self.floats = true;
    }
}

/// Std'de de bulunan yaygın metot adları: `x.len()` gibi bir çağrı projedeki aynı adlı metoda bağlanmaz.
const STD_METHODS: &[&str] = &[
    "new",
    "len",
    "is_empty",
    "get",
    "get_mut",
    "push",
    "pop",
    "insert",
    "remove",
    "iter",
    "iter_mut",
    "into_iter",
    "map",
    "clone",
    "from",
    "into",
    "default",
    "unwrap",
    "min",
    "max",
    "abs",
    "sqrt",
    "contains",
    "as_str",
    "to_string",
    "eq",
    "cmp",
    "partial_cmp",
    "hash",
    "fmt",
    "next",
    "extend",
    "clear",
    "sum",
    "collect",
    "update",
];

/// Dışa bağlı bir fonksiyonu çağıran fonksiyon da dışa bağlıdır.
// shortcut: metot çağrıları (`x.ad()`) tipe göre değil, aynı crate içinde ada göre eşleniyor; başka crate'in tipinin metodu kaçabilir, tip çözümü gerekirse rust-analyzer'a geçilir.
fn propagate(funcs: &mut [Func]) {
    loop {
        let mut blocked: HashSet<String> = HashSet::new();
        for f in funcs.iter().filter(|f| !f.reasons.is_empty() && !f.sinir) {
            match f.name.rsplit_once("::") {
                Some((_, m)) => {
                    blocked.insert(f.name.clone());
                    if !STD_METHODS.contains(&m) {
                        blocked.insert(format!(".{}/{m}", f.krate));
                    }
                }
                None => {
                    blocked.insert(format!("{}/{}", f.krate, f.name));
                }
            }
        }
        let mut changed = false;
        for f in funcs.iter_mut().filter(|f| !f.sinir) {
            let me = f.name.rsplit("::").next().unwrap_or(&f.name).to_string();
            let hit: Vec<String> = f.calls.iter().filter(|c| blocked.contains(*c) && c.trim_start_matches('.').rsplit(['/', ':']).next() != Some(me.as_str())).cloned().collect();
            for c in hit {
                changed |= f.reasons.insert(format!("dolaylı: {}()", c.trim_start_matches('.').rsplit('/').next().unwrap_or(c.as_str())));
            }
        }
        if !changed {
            break;
        }
    }
}

fn report(root: &str, funcs: &[Func], skipped: &[String], available: &HashSet<String>) -> String {
    let mut by_crate: BTreeMap<&str, Vec<&Func>> = BTreeMap::new();
    for f in funcs {
        by_crate.entry(&f.krate).or_default().push(f);
    }
    let mut s = format!("# rust2rattle raporu: `{root}`\n\n");
    s += "Taşınabilir = yalnızca Rust'ın kendisini ve projenin kendi kodunu kullanan, `async` içermeyen fonksiyon: Rattle'a neredeyse olduğu gibi kopyalanabilir. ";
    s += "\"kayan nokta\" ve \"işletim sistemi\" notları engel değildir (Rattle'da da var), sadece kanıtın daha zor olacağını gösterir.\n\n";
    if !available.is_empty() {
        let mut v: Vec<_> = available.iter().cloned().collect();
        v.sort();
        s += &format!("Rattle'a taşınmış sayılan kütüphaneler: {}.\n\n", v.join(", "));
    }
    s += "Sınır = `kabuk.rs` dosyalarındaki ince fonksiyonlar: tarayıcıya, ekran kartına ya da başka bir dış kütüphaneye açılan kapı. Rattle'da dış fonksiyon olurlar; sözleşmeleri kanıtsız kabul edilir.\n\n";
    s += "| Crate | Fonksiyon | Taşınabilir | Sınır | Dışa bağlı |\n|---|---:|---:|---:|---:|\n";
    let count = |fs: &[&Func]| {
        let ok = fs.iter().filter(|f| !f.sinir && f.reasons.is_empty()).count();
        let edge = fs.iter().filter(|f| f.sinir).count();
        (ok, edge, fs.len() - ok - edge)
    };
    for (c, fs) in &by_crate {
        let (ok, edge, bad) = count(fs);
        s += &format!("| {c} | {} | {ok} | {edge} | {bad} |\n", fs.len());
    }
    let all: Vec<&Func> = funcs.iter().collect();
    let (ok, edge, bad) = count(&all);
    s += &format!("| **Toplam** | **{}** | **{ok}** | **{edge}** | **{bad}** |\n\n", funcs.len());

    let mut causes: BTreeMap<String, usize> = BTreeMap::new();
    for f in funcs.iter().filter(|f| !f.sinir) {
        let keys: BTreeSet<String> = f
            .reasons
            .iter()
            .map(|r| match r.split_once(" (self.") {
                _ if r.starts_with("dolaylı") => "dolaylı (bağlı bir fonksiyonu çağırıyor)".to_string(),
                Some((base, _)) => format!("{base} (dış tipte alan üzerinden)"),
                None => r.clone(),
            })
            .collect();
        for k in keys {
            *causes.entry(k).or_default() += 1;
        }
    }
    let mut causes: Vec<_> = causes.into_iter().collect();
    causes.sort_by_key(|c| std::cmp::Reverse(c.1));
    s += "## En sık engeller\n\n";
    for (r, n) in causes.iter().take(12) {
        s += &format!("- {r}: {n} fonksiyon\n");
    }

    for (c, fs) in &by_crate {
        s += &format!("\n## {c}\n\n### Taşınabilir\n\n");
        let mut ok: Vec<_> = fs.iter().filter(|f| !f.sinir && f.reasons.is_empty()).collect();
        ok.sort_by_key(|f| (f.lines, f.name.clone()));
        if ok.is_empty() {
            s += "_yok_\n";
        }
        for f in ok {
            let fl = format!("{}{}", if f.floats { " · kayan nokta" } else { "" }, if f.os { " · işletim sistemi/async" } else { "" });
            s += &format!("- `{}` — {}:{} ({} satır{fl})\n", f.name, f.file, f.line, f.lines);
        }
        let edge: Vec<_> = fs.iter().filter(|f| f.sinir).collect();
        if !edge.is_empty() {
            s += "\n### Sınır (kabuk)\n\n";
            for f in edge {
                s += &format!("- `{}` — {}:{} ({} satır)\n", f.name, f.file, f.line, f.lines);
            }
        }
        s += "\n### Dışa bağlı\n\n";
        for f in fs.iter().filter(|f| !f.sinir && !f.reasons.is_empty()) {
            let rs: Vec<_> = f.reasons.iter().take(3).cloned().collect();
            let more = if f.reasons.len() > 3 { format!(" +{}", f.reasons.len() - 3) } else { String::new() };
            s += &format!("- `{}` — {}{more}\n", f.name, rs.join(", "));
        }
    }
    if !skipped.is_empty() {
        s += "\n## Okunamayan dosyalar\n\n";
        for k in skipped {
            s += &format!("- {k}\n");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(unix)]
    fn kisayola_girilmez() {
        let d = std::env::temp_dir().join(format!("r2r-kisa-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a/rattle-deps/x")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        for f in ["a/lib.rs", "a/rattle-deps/x/y.rs", "b/z.rs"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        std::os::unix::fs::symlink(d.join("b"), d.join("a/b")).unwrap();
        let mut out = vec![];
        super::rust_files_all(&d.join("a"), &Default::default(), &mut out);
        assert_eq!(out, [d.join("a/lib.rs")]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn cfg_select_kollari_ayrilir() {
        let ts: proc_macro2::TokenStream = r#"
            any(target_os = "linux", target_os = "android") => { #[path = "linux.rs"] mod imp; }
            windows => { #[path = "windows/mod.rs"] mod imp; }
            _ => { #[path = "generic.rs"] mod imp; }
        "#
        .parse()
        .unwrap();
        let arms = super::select_arms(&ts).unwrap();
        assert_eq!(arms.len(), 3);
        assert!(arms[2].0.is_none());
        assert_eq!(super::cfg_value(arms[0].0.as_ref().unwrap(), &[]), Some(true));
    }

    #[test]
    fn telif_satirlari_tasinir() {
        assert_eq!(license_head("// Copyright X\n// SPDX\n\n//! Belge\n"), "// Copyright X\n// SPDX\n\n");
        assert_eq!(license_head("// not\nfn a() {}\n"), "");
        assert_eq!(license_head("/// Copyright anlatır\nfn a() {}\n"), "");
    }

    #[test]
    fn cfg_kosulu_degerlendirilir() {
        let on = vec!["std".to_string(), "alloc".to_string()];
        let v = |src: &str| super::cfg_value(&syn::parse_str::<syn::Meta>(src).unwrap(), &on);
        assert_eq!(v(r#"all(feature = "std", feature = "parking_lot")"#), Some(false));
        assert_eq!(v(r#"all(feature = "std", not(feature = "parking_lot"))"#), Some(true));
        assert_eq!(v(r#"all(feature = "critical-section", not(feature = "std"))"#), Some(false));
        assert_eq!(v(r#"any(unix, feature = "std")"#), Some(true));
        assert_eq!(v(r#"all(unix, feature = "std")"#), Some(true));
        assert_eq!(v(r#"all(test, feature = "std")"#), None);
        assert_eq!(v(r#"any(target_os = "linux", target_os = "android")"#), Some(true));
        assert_eq!(v("windows"), Some(false));
        assert_eq!(v(r#"getrandom_backend = "custom""#), Some(false));
        assert_eq!(v(r#"target_has_atomic = "8""#), Some(true));
        assert_eq!(v(r#"target_feature = "sse2""#), Some(false));
        assert_eq!(v(r#"panic = "unwind""#), Some(false));
        assert_eq!(v(r#"not(feature = "rattle")"#), Some(false));
    }

    #[test]
    fn kutuphanenin_ekledigi_fonksiyon_bilinmez() {
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<String>>();
        let (lib, own, ext) = (set(&["with_capacity", "sqrt"]), set(&["kendi"]), set(&["bstr"]));
        let segs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let f = |p: &[&str]| uyum::unknown_assoc(&segs(p), &lib, &own, &ext);
        assert!(f(&["Vec", "from_path_lossy"]).is_some());
        assert!(f(&["Vec", "with_capacity"]).is_none());
        assert!(f(&["f32", "kendi"]).is_none());
        assert!(f(&["bstr", "B"]).is_none());
        assert!(f(&["Option", "Some"]).is_none());
    }

    #[test]
    fn kisayollarin_icine_girilmez() {
        // Bazel'in `bazel-*` kısayolları önbellekteki kütüphanelere gider; oraya dokunulmamalı.
        let d = std::env::temp_dir().join(format!("r2r-kisayol-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("asil/src")).unwrap();
        fs::write(d.join("asil/Cargo.toml"), "[package]\nname = \"asil\"\n").unwrap();
        fs::create_dir_all(d.join("proje")).unwrap();
        std::os::unix::fs::symlink(d.join("asil"), d.join("proje/bazel-out")).unwrap();
        std::os::unix::fs::symlink(d.join("asil"), d.join("proje/baska")).unwrap();
        let mut found = Vec::new();
        find_crates(&d.join("proje"), &mut found);
        let _ = fs::remove_dir_all(&d);
        assert!(found.is_empty());
    }

    use super::*;

    #[test]
    fn ornek_proje() {
        let (funcs, skipped) = analyze(Path::new("tests/ornek"), &HashSet::new(), Mode::Report);
        assert!(skipped.is_empty());
        let get = |n: &str| funcs.iter().find(|f| f.name == n).unwrap_or_else(|| panic!("{n} yok"));
        assert!(get("topla").reasons.is_empty());
        assert!(get("Nokta::uzaklik").reasons.is_empty());
        assert!(get("Nokta::uzaklik").floats);
        assert!(get("vektor").reasons.contains("dış kütüphane: glam"));
        assert!(get("dosya_oku").reasons.is_empty() && get("dosya_oku").os, "std::fs Rattle'da var");
        assert!(get("yaz").reasons.is_empty(), "println! Rattle'da var");
        assert!(get("makrolu").reasons.contains("makro: serde_json!"));
        assert!(get("makrolu_sarici").reasons.iter().any(|r| r.starts_with("dolaylı")));
        assert!(get("sarici").reasons.iter().any(|r| r.starts_with("dolaylı")));
        assert!(get("yerel_crate").reasons.is_empty(), "path bağımlılığı dış sayılmamalı");
        assert!(funcs.iter().all(|f| f.name != "test_gizli"));
        assert!(get("Dunya::ilerlet").reasons.iter().any(|r| r.contains("self.motor")), "dış tipte alan");
        assert!(get("Dunya::say").reasons.is_empty(), "dış olmayan alan");
        assert!(get("Dunya::yeni").reasons.contains("dış kütüphane: glam (glob)"));
        assert!(get("kendi_makrom").reasons.is_empty(), "crate'in kendi makrosu");
        assert!(get("kabuk_cagir").sinir && !get("kabuk_cagir").reasons.is_empty());
        assert!(get("kabugu_kullan").reasons.is_empty(), "kabuğu çağıran dışa bağlı sayılmaz");
        assert!(get("ic_use").reasons.is_empty(), "fonksiyon içindeki use");

        // glam Rattle'a taşınmış sayılınca glam'a bağlı her şey açılmalı.
        let (funcs, _) = analyze(Path::new("tests/ornek"), &HashSet::from(["glam".to_string()]), Mode::Report);
        let get = |n: &str| funcs.iter().find(|f| f.name == n).unwrap();
        assert!(get("vektor").reasons.is_empty() && get("sarici").reasons.is_empty());
        assert!(get("Dunya::ilerlet").reasons.is_empty() && get("Dunya::yeni").reasons.is_empty());
    }
}
