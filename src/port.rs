//! `port` (`çevir`): bir Rust projesini baştan sona Rattle'a hazırlar. Sırası: kabuklama, inceltme,
//! uyum denetimi, Rattle'a girecek crate'lerin seçimi, kabukların köprüsü, `cargo check` ile sınama,
//! Bazel dosyaları. Sonunda `bazel build //...` Rattle'ın derleyicisiyle derlenmeye hazırdır.

use super::*;
use std::fmt::Write as _;

/// Bazel dosyalarının üretildiğini gösteren ilk satır; yalnız bunu taşıyan dosyalar yeniden yazılır.
const MARK: &str = "# rust2rattle port üretti";

/// `--kabuksuz`: dışa dokunan kod kabuğa taşınmaz, yerinde kalır; `--kismi` onu Rattle'da kapatır. Ortak kayda giren
/// kütüphanenin köprüsü olamaz.
pub(crate) static NO_SHELL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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

pub(crate) fn run(root: &Path, rattle: &Path, available: &HashSet<String>, thin: bool, deps: bool) -> Result<(), String> {
    let root = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    // Rust'taki bütün denetimler `r2r_rustc` işaretiyle: Rattle'a özgü kod (std'nin sistem çağrısı sarmalayıcıları gibi,
    // Rust'ta yok) yalnız Rattle'da derlenir; Rust aynı yerde asıl kodu görür. Rattle bu işareti tanımaz, kapalı sayar.
    {
        let mut flags = std::env::var("RUSTFLAGS").unwrap_or_default();
        if !flags.contains("r2r_rustc") {
            // `deny(warnings)` yazan crate'te (libm) yeni Rust'ın bir uyarısı öğeleri kapattırmasın.
            flags.push_str(" --cfg r2r_rustc --check-cfg cfg(r2r_rustc) --cap-lints warn");
            // SAFETY: tek iş parçacıklı başlangıç; başka iş parçacığı ortamı okumuyor.
            unsafe { std::env::set_var("RUSTFLAGS", flags.trim()) };
        }
    }
    // Kısayol çözülmez: `MODULE.bazel`'deki yol kullanıcının verdiği gibi kalsın (ör. ../rattle-tr).
    let rattle = std::path::absolute(rattle).map_err(|e| format!("{}: {e}", rattle.display()))?;
    let module_dir = rattle.join("rattle");
    if !module_dir.join("MODULE.bazel").exists() {
        return Err(format!("{}: Rattle deposu değil (rattle/MODULE.bazel yok)", rattle.display()));
    }
    let mut gated: Vec<String> = crate::yer::newer_rust(&root).into_iter().collect();
    gated.extend(crate::yer::run(&root));
    gated.extend(crate::yer::edition_2018(&root));
    // Kayıtta olmayan kütüphaneler: çevrilenler kayıttakilerin yanında durur, bundan sonrası farkı bilmez.
    let (rattle, module_dir) = if deps {
        let options: Vec<String> = match FEATURES.get() {
            Some((_, no_default, extra)) => {
                no_default.then(|| "--no-default-features".to_string()).into_iter().chain((!extra.is_empty()).then(|| format!("--features={}", extra.join(",")))).collect()
            }
            None => vec![],
        };
        let (over, report) = crate::getir::run(&root, &rattle, &options)?;
        gated.extend(report);
        let module = over.join("rattle");
        (over, module)
    } else {
        (rattle, module_dir)
    };
    // rattle-tr'nin `kutuphaneler/` klasöründe Rattle'a çevrilmiş kütüphaneler: kodları kabuğa gitmez.
    let ported: HashSet<String> = fs::read_dir(rattle.join("kutuphaneler"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().replace('-', "_"))
        .collect();
    let available: &HashSet<String> = &available.union(&ported).cloned().collect();
    // Rattle'da proc makro yok: bilinenler (thiserror, deprecate-until) önce düz Rust'a açılır, o
    // crate'ler bağımlılıktan çıkar; böylece kabuğa gitmezler.
    // Program olan crate'ler önce kütüphane + ince `main` olur; sonraki adımlar yalnız kütüphaneye bakar.
    gated.extend(crate::uygulama::copy_shared(&root));
    gated.extend(crate::program::run(&root));
    crate::program::find_parts(&root, available);
    gated.extend(crate::tarayici::run(&root));
    gated.extend(crate::surum::run(&root, &rattle.join("kutuphaneler")));
    gated.extend(crate::komut::run(&root));
    gated.extend(crate::surec::run(&root));
    let mut all = Vec::new();
    find_crates(&root, &mut all);
    for c in &all {
        let (changed, problems) = crate::makro::expand_crate(&c.dir)?;
        if changed.iter().any(|f| f.ends_with(".rs")) {
            gated.push(format!("`{}`: proc makrolar ({}) düz Rust'a açıldı", c.name, crate::makro::EXPANDED.join(", ")));
        }
        gated.extend(problems.into_iter().map(|p| format!("açılamadı: {p}")));
        // clap kayıttaysa komut satırı kodu da Rattle'a girer; değilse kabukta kalır, türetmeye dokunulmaz.
        if available.contains("clap") && c.name != "clap" {
            match crate::turet::expand_clap(&root, &c.dir, &c.pkg) {
                Ok((n, problems)) => {
                    if n > 0 {
                        gated.push(format!("`{}`: {n} clap türetmesi (`Parser`, `Args`, `Subcommand`, `ValueEnum`) düz Rust'a açıldı", c.name));
                    }
                    gated.extend(problems.into_iter().map(|p| format!("açılamadı: {p}")));
                }
                Err(e) => gated.push(format!("`{}`: clap türetmeleri açılamadı: {e}", c.name)),
            }
        }
        if crate::kapali::without_serde() {
            continue;
        }
        match crate::turet::expand_serde(&root, &c.dir, &c.pkg) {
            Ok((changed, problems)) => {
                if !changed.is_empty() {
                    gated.push(format!("`{}`: serde türetmeleri (`Serialize`/`Deserialize`) düz Rust'a açıldı ({} dosya)", c.name, changed.len()));
                }
                gated.extend(problems.into_iter().map(|p| format!("açılamadı: {p}")));
            }
            Err(e) => gated.push(format!("`{}`: serde türetmeleri açılamadı: {e}", c.name)),
        }
    }
    // Kendi biçimini yazan crate'ler (toml, ron …): döngüsü kesilmiş serde varsa ona bağlanır.
    let serde = crate::bicim::SERDE.get().cloned().unwrap_or_else(|| rattle.join("kutuphaneler"));
    if !crate::kapali::without_serde() && (crate::bicim::SERDE.get().is_some() || crate::bicim::find_serde(&serde).is_some()) {
        gated.extend(crate::bicim::run(&root, &serde));
    }
    // Bağlanan biçimlerin yeni yöntemleri (`__grab_*`, `raw_*`) projenin kendi adlarıdır.
    let _ = KNOWN.set((uyum::library_names(&rattle), own_names(&root)));
    // Derleme betiği: Rattle'da yok. Bir kez çalıştırılır, açtığı `cfg`'ler `rattle` özelliğine bağlanır.
    gated.extend(crate::betik::run(&root));
    gated.extend(crate::betik::inline_includes(&root));
    // Testleri kabuklamadan önce de derlenmeyen crate'ler (ör. lazy_static: `#![deny(warnings)]` ile yeni
    // Rust'ın bir uyarısı): sonraki denetimde kabuklama suçlanmasın, yalnız kütüphane denetlensin.
    let tests_broken_before: HashSet<String> = all.iter().filter(|c| !cargo_ok(&root, &c.pkg, &["--tests"])).map(|c| c.pkg.clone()).collect();
    let _ = crate::sabit::TESTS_BUILT.set(all.iter().map(|c| c.pkg.clone()).filter(|p| !tests_broken_before.contains(p)).collect());
    gated.extend(crate::acici::open_module_macros(&root));
    gated.extend(crate::ayikla::drop_doc_includes(&root));
    gated.extend(crate::ayikla::warnings_stay_warnings(&root));
    gated.extend(crate::ayikla::fix_compile_error_strings(&root));
    gated.extend(crate::ayikla::qualify_thread_locals(&root));
    gated.extend(crate::ayikla::gate_proc_macro_reexports(&root));
    gated.extend(crate::ayikla::fn_addr_casts(&root));
    gated.extend(crate::ayikla::pin_target_env(&root));
    gated.extend(crate::sistem::drop_barrier_asm(&root));
    // Rattle'da olmayan test bağımlılığını kullanan test modülleri kabuklanmadan önce Rattle derlemesinde kapanır.
    gated.extend(crate::ayikla::drop_pretty_assertions(&root));
    // Kapatmadan önce: eş zamansız testler Rattle'da koşabilir.
    gated.extend(crate::esanli::run(&root));
    gated.extend(crate::ayikla::gate_external_tests(&root));
    gated.extend(crate::ayikla::force_soft_backends(&root));
    gated.extend(crate::ayikla::gate_arch_select(&root));
    gated.extend(crate::ayikla::expand_cfg_select(&root));
    // `NonNull<[u8]>`'dan önce: ham tablo Rattle'da kapanınca o ikize gerek kalmaz.
    gated.extend(crate::karma::run(&root));
    gated.extend(crate::ayikla::byte_slice_ptrs(&root));
    // Kabuklamadan önce: Rattle'ın bilmediği yöntem fonksiyonu kabuğa göndermesin (http-body).
    gated.extend(crate::pinmakro::run(&root));
    gated.extend(crate::ucucu::run(&root));
    gated.extend(crate::izdusum::run(&root));
    gated.extend(crate::zarf::run(&root));
    gated.extend(crate::igne::run(&root));
    gated.extend(crate::vektorsuz::run(&root));
    gated.extend(crate::kapali::before_shelling(&root));
    gated.extend(crate::gercek::before_shelling(&root));
    let shelled = !NO_SHELL.load(std::sync::atomic::Ordering::Relaxed);
    if shelled {
        esay!("1/6 kabuklama");
        analyze(&root, available, Mode::Shell);
    }
    if !shelled {
        // Kabuk yoksa inceltilecek bir şey de yok.
    } else if thin {
        esay!("2/6 inceltme (rust-analyzer; birkaç dakika sürebilir)");
        analyze(&root, available, Mode::Thin(None));
    } else {
        esay!("2/6 inceltme atlandı (--no-thin)");
    }
    gated.extend(crate::kapi::lift_constructors(&root));
    gated.extend(analyze(&root, available, Mode::Gate).1);
    // `as *const _`: hedefi Rattle'da sonradan çözülemez; tipi yazılır (Rust'ta da aynı kod).
    if thin {
        gated.extend(crate::tipyaz::run(&root, None));
    }
    gated.extend(crate::esit::deny_only_in_rust(&root));
    let (closed, templates) = gate_slice_impls(&root);
    // Kapatılan dizinleme impl'lerini kullanan yerler hemen düzelir: Rattle biçimi bozuk kalırsa aradaki kuralların
    // hiçbiri denetimi geçemez (aho-corasick, regex-automata).
    if !templates.is_empty() {
        let mut all = Vec::new();
        find_crates(&root, &mut all);
        for c in &all {
            let n = inline_index_uses(&root, &c.pkg, &templates);
            if n > 0 {
                gated.push(format!("{}: {n} dizinleme kapatılan uygulamanın gövdesiyle değiştirildi", c.name));
            }
        }
    }
    gated.extend(closed);
    if crate::kismi::on() {
        gated.extend(crate::zarf::close(&root));
    }
    // Kapanan impl'i crate'in kendisi kullanıyorsa (`*other == *self`) sonraki kuralların bütün denemeleri düşer:
    // önce karşılaştırmalar.
    gated.extend(crate::kiyas::run(&root));
    gated.extend(crate::beklenen::run(&root));
    gated.extend(crate::imza::run(&root));
    gated.extend(crate::yazici::run(&root));
    gated.extend(crate::metin::run(&root));
    // `utf8_checked`'ten önce: metni hazır olan yerde denetim hiç gerekmez.
    gated.extend(crate::guvenli::run(&root));
    gated.extend(crate::deyim::run(&root));
    gated.extend(crate::takma::run(&root));
    gated.extend(crate::ayikla::utf8_checked(&root));
    gated.extend(crate::ayikla::safe_unaligned_reads(&root));
    gated.extend(crate::ayikla::ref_casts(&root));
    gated.extend(crate::ayikla::slice_ptr_casts(&root));
    gated.extend(crate::esit::run(&root));
    gated.extend(crate::sargi::run(&root));
    gated.extend(crate::dilimptr::run(&root));
    gated.extend(crate::kuresel::run(&root));
    gated.extend(crate::yuva::run(&root));
    gated.extend(crate::tipsayi::run(&root));
    gated.extend(crate::aile::run(&root));
    gated.extend(crate::boylu::run(&root));
    gated.extend(crate::muhur::run(&root));
    gated.extend(crate::tampon::run(&root));
    gated.extend(crate::dongu::run(&root));
    gated.extend(crate::cikar::run(&root));
    gated.extend(crate::cikar::address_tests(&root));
    gated.extend(crate::arama::run(&root));
    gated.extend(crate::sabit::run(&root));
    gated.extend(crate::sabit::materialize_trait_defaults(&root));
    gated.extend(crate::sabit::trait_consts_to_fns(&root));
    gated.extend(crate::dilim::defaults_into_unsized_impls(&root));
    gated.extend(crate::dilim::slice_size_of_val(&root));
    // `kalici`'den önce: metin sızdırma orada kutuya sarılırdı.
    gated.extend(crate::uygulama::run(&root));
    gated.extend(crate::kalici::run(&root));
    gated.extend(crate::soyut::run(&root));
    gated.extend(crate::gercek::run(&root));
    gated.extend(crate::yerel::run(&root));
    gated.extend(crate::metinsi::run(&root));
    gated.extend(crate::denetimli::run(&root));
    gated.extend(crate::kutu::run(&root));
    gated.extend(crate::kapali::run(&root));
    gated.extend(crate::metin::split_long(&root));
    gated.extend(crate::bol::run(&root));
    gated.extend(crate::inek::run(&root));
    gated.extend(crate::sistem::run(&root, &rattle));
    gated.extend(crate::ayikla::gate_unwind_tests(&root));
    gated.extend(crate::ayikla::strip_non_ascii_tests(&root));
    gated.extend(crate::ayikla::gate_clone_from(&root));
    gated.extend(crate::ayikla::gate_final_overrides(&root, &rattle));
    gated.extend(crate::ayikla::gate_debug_raw_ptrs(&root));
    gated.extend(crate::ayikla::gate_unsized_trait_arg_macros(&root));
    gated.extend(crate::ayikla::gate_packed(&root));
    gated.extend(crate::ayikla::rewrite_unsized_impls(&root));
    gated.extend(crate::yerel::after_unsized_impls(&root));
    gated.extend(crate::ayikla::type_self_casts(&root));
    gated.extend(crate::ayikla::gate_arch_uses(&root));
    gated.extend(crate::kapat::gate(&root, &rattle, available));
    esay!("3/6 uyum denetimi");
    // `--kismi`: engelli öğeler (ve onlara bağlı olanlar) Rattle derlemesinde kapanır; crate eksik API ile girer.
    if crate::kismi::on() {
        gated.extend(crate::kismi::run(&root, &rattle, available));
    }
    // Programlar: kabuk ve ona bağlı olanlar Rattle'da kapanır, çekirdek köprüsüz girer.
    gated.extend(crate::kismi::core_only(&root, &rattle, available));
    // Rattle özelliğiyle derlenir hâle geldikten sonra: `--kismi`'de öncesi derlenmez.
    gated.extend(crate::soyut::late(&root));
    gated.extend(proof_twins(&root));
    gated.extend(crate::cyuz::run(&root));
    let findings: HashMap<String, usize> = check_results(&root, Some(&rattle), available)
        .into_iter()
        .map(|(n, f)| {
            gated.extend(f.blockers.iter().take(5).map(|(at, what)| format!("{n} ENGEL {at}: {what}")));
            (n, f.blockers.len())
        })
        .collect();

    esay!("4/6 Rattle'a girecek crate'ler");
    let mut crates = Vec::new();
    find_crates(&root, &mut crates);
    let workspace: toml::Table = fs::read_to_string(root.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    let mut infos: Vec<Info> = crates.iter().map(|c| info(c, &root, &workspace, findings.get(&c.name).copied(), &rattle)).collect();
    infos.sort_by(|a, b| a.rel.cmp(&b.rel));
    exclude_dependents(&mut infos);

    esay!("5/6 köprüler ve sınama");
    for i in infos.iter_mut().filter(|i| i.out.is_none()) {
        let mut files = Vec::new();
        if !crate::program::is_program(&i.dir) {
            rust_files(&i.dir.join("src"), &HashSet::new(), &mut files);
        }
        files.sort();
        for f in files.iter().filter(|f| {
            let n = f.file_name().unwrap_or_default().to_string_lossy();
            is_shell(&f.display().to_string()) && !n.starts_with("rattle_")
        }) {
            match kopru::bridge(f) {
                Ok(b) => {
                    i.bridged = true;
                    i.hand.extend(b.hand.into_iter().map(|h| format!("kopru_{}: {h}", b.id)));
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
            let missing: HashSet<String> = all.iter().find(|c| c.dir == i.dir).map(|c| c.external.difference(available).cloned().collect()).unwrap_or_default();
            kopru::gate_left_imports(&i.dir, &missing);
            runs.push(vec!["--features", "kopru-dene"]);
        } else if has_rattle_feature(&i.dir) {
            // Rattle'da kapatılan dilim uygulamaları olmadan da derlenmeli: kendi kullanımları gömülür.
            let n = inline_index_uses(&root, &i.pkg, &templates);
            if n > 0 {
                i.checked.push(format!("{n} dizinleme kapatılan uygulamanın gövdesiyle değiştirildi"));
            }
            runs.push(vec!["--features", "rattle"]);
        }
        // Rattle'ın göreceği özellik listesiyle (BUILD'deki) sınama: varsayılan özellikler Rattle'da başka olabilir
        // (hashbrown'da `allocator-api2` yok). Bu listeyle derlenmeyen yalnız-test öğeleri Rattle'da kapanır.
        let rattle_list = if !i.bridged && has_rattle_feature(&i.dir) { rattle_feature_names(i, &rattle.join("kutuphaneler")) } else { vec![] };
        let rattle_list_arg = rattle_list.join(",");
        if !rattle_list.is_empty() {
            let closed = crate::kismi::gate_test_errors(&root, &i.pkg, &["--no-default-features", "--features", &rattle_list_arg]);
            if !closed.is_empty() {
                i.checked.push(format!("{} yalnız-test öğesi Rattle'ın özellikleriyle derlenmiyordu, Rattle'da kapalı", closed.len()));
                gated.extend(closed);
            }
            runs.push(vec!["--no-default-features", "--features", &rattle_list_arg]);
        }
        // Çevrilmiş kütüphane Rattle'da tek özellik listesiyle derlenir; Cargo gibi birleştirmez.
        for gap in library_feature_gaps(&i.dir, &rattle_feature_names(i, &rattle.join("kutuphaneler")), &rattle.join("kutuphaneler")) {
            i.checked.push(format!("DİKKAT, Rattle'da derlenmez: {gap}"));
        }
        let tests_too = !tests_broken_before.contains(&i.pkg);
        if !tests_too {
            i.checked.push("testleri kabuklamadan önce de derlenmiyordu: yalnız kütüphane denetlendi".into());
        }
        for extra in runs {
            // Programda `rattle` özelliğiyle yalnız kütüphane denenir (`main.rs` Rattle'a girmez).
            let core = !extra.is_empty() && crate::program::is_program(&i.dir);
            let mut args: Vec<&str> = match (core, tests_too) {
                (true, true) => vec!["--lib", "--profile", "test"],
                (true, false) => vec!["--lib"],
                (false, true) => vec!["--tests"],
                (false, false) => vec![],
            };
            args.extend(extra.iter().copied());
            let mut ok = cargo_ok(&root, &i.pkg, &args);
            // `tests/` Rattle'a girmez; Rust'taki boyutsuz biçimi çağırıyorsa (`&mut UninitSlice`, `Bytes == [u8]`)
            // Rattle özelliğiyle derlenmeyebilir. Kütüphane ve iç testleri derleniyorsa yeter, ama yazılır.
            if !ok && tests_too && extra.iter().any(|e| e.split(',').any(|f| f == "rattle")) {
                let mut inner = vec!["--lib", "--profile", "test"];
                inner.extend(extra.iter().copied());
                if cargo_ok(&root, &i.pkg, &inner) && cargo_ok(&root, &i.pkg, &extra) {
                    ok = true;
                    let note = "`tests/` klasörü Rattle biçiminde derlenmiyor (boyutsuz tipli API orada farklı)";
                    if !i.checked.iter().any(|c| c == note) {
                        i.checked.push(note.into());
                    }
                }
            }
            let what = if extra.is_empty() { "cargo check".to_string() } else { format!("cargo check {}", extra.join(" ")) };
            i.checked.push(format!("{what}: {}", if ok { "geçti" } else { "HATA" }));
            if !ok && i.out.is_none() {
                i.out = Some(if extra.is_empty() {
                    "kabuklamadan sonra derlenmedi".into()
                } else {
                    if extra.contains(&"rattle") {
                        "`rattle` özelliğiyle Rust'ta derlenmedi (Rattle'da kapatılan bir öğeyi crate kendisi kullanıyor)".into()
                    } else {
                        format!("köprü Rust'ta denenirken derlenmedi ({} öğe elle yazılmalı)", i.hand.len())
                    }
                });
            }
        }
    }
    exclude_dependents(&mut infos);
    gated.extend(crate::program::settle_rattle_main(&root));
    for i in infos.iter_mut().filter(|i| i.out.is_none() && crate::program::is_program(&i.dir)) {
        let (inside, total) = crate::program::core_lines(&i.dir);
        i.checked.push(format!("çekirdek: fonksiyon satırlarının %{}'i Rattle'da ({inside}/{total})", inside * 100 / total.max(1)));
    }
    gated.extend(crate::bagla::run(&root));

    esay!("6/6 Bazel dosyaları");
    let written = bazel(&root, &module_dir, &infos)?;
    print!("{}", crate::dil::out(&summary(&infos, &written, &gated)));
    Ok(())
}

/// Rattle'a girmeyen bir crate'e bağlı olan da giremez.
fn exclude_dependents(infos: &mut [Info]) {
    loop {
        let outs: HashSet<String> = infos.iter().filter(|i| i.out.is_some()).map(|i| i.name.clone()).collect();
        let known: HashSet<String> = infos.iter().map(|i| i.name.clone()).collect();
        let mut changed = false;
        for i in infos.iter_mut().filter(|i| i.out.is_none()) {
            if let Some(d) = i.path_deps.iter().find(|d| outs.contains(*d) || !known.contains(*d)) {
                i.out = Some(format!("`{d}`'e bağlı, o Rattle'a girmiyor"));
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn info(c: &Crate, root: &Path, workspace: &toml::Table, blockers: Option<usize>, rattle: &Path) -> Info {
    let doc: toml::Table = fs::read_to_string(c.dir.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    let ws_deps = workspace.get("workspace").and_then(|w| w.get("dependencies")).and_then(|d| d.as_table());
    let mut path_deps = vec![];
    let mut ext = vec![];
    let mut tables = vec![];
    if let Some(t) = doc.get("dependencies").and_then(|d| d.as_table()) {
        tables.push(t);
    }
    if let Some(t) = doc.get("target").and_then(|t| t.as_table()) {
        tables.extend(t.values().filter_map(|c| c.get("dependencies").and_then(|d| d.as_table())));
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
                    let mut all = t.get("features").and_then(|x| x.as_array()).cloned().unwrap_or_default();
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
                _ => spec.get("version").and_then(|v| v.as_str()).unwrap_or("*").to_string(),
            };
            ext.push(Ext {
                key: key.replace('-', "_"),
                package: spec.get("package").and_then(|p| p.as_str()).unwrap_or(key).to_string(),
                version,
                default_features: spec.get("default-features").and_then(|d| d.as_bool()).unwrap_or(true),
                features: spec.get("features").and_then(|f| f.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            });
        }
    }
    let package = doc.get("package");
    let edition = match package.and_then(|p| p.get("edition")) {
        Some(toml::Value::String(e)) => e.clone(),
        Some(t) if t.get("workspace").is_some() => {
            workspace.get("workspace").and_then(|w| w.get("package")).and_then(|p| p.get("edition")).and_then(|e| e.as_str()).unwrap_or("2021").to_string()
        }
        _ => "2021".into(),
    };
    let lib = doc.get("lib");
    let types: Vec<String> =
        lib.and_then(|l| l.get("crate-type")).and_then(|t| t.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let out = if !c.dir.join("src/lib.rs").exists() {
        Some("kütüphane değil (src/lib.rs yok); Rattle'a şimdilik kütüphaneler giriyor".into())
    } else if lib.and_then(|l| l.get("proc-macro")).and_then(|p| p.as_bool()) == Some(true) {
        Some("procedural macro: Rattle'da yok".into())
    } else if !types.is_empty() && !types.iter().any(|t| t == "lib" || t == "rlib") && (c.web || !exports_c(&c.dir)) {
        Some(format!("yalnız {} olarak derleniyor (tarayıcı ya da C kütüphanesi)", types.join(", ")))
    } else if let Some(e) = ext.iter().find(|e| {
        let d = rattle.join("kutuphaneler").join(&e.package);
        d.is_dir() && !d.join("BUILD.bazel").exists()
    }) {
        Some(format!("`{}` Rattle'a çevrildi ama henüz Rattle'da derlenmedi (rattle-tr kutuphaneler/{0}, BUILD.bazel yok)", e.package))
    } else if c.web && !crate::program::is_program(&c.dir) {
        Some("tarayıcıya yazılmış (web-sys / wasm-bindgen): Rust'ta kalır".into())
    } else {
        match blockers {
            Some(0) => None,
            Some(n) => Some(format!("uyum denetiminde {n} engel (`rust2rattle check` ayrıntıyı verir, `port --partial` onları Rattle'da kapatır)")),
            None => Some("uyum denetimi okuyamadı".into()),
        }
    };
    let rel = c.dir.strip_prefix(root).unwrap_or(&c.dir).to_string_lossy().replace('\\', "/");
    Info { name: c.name.clone(), pkg: c.pkg.clone(), dir: c.dir.clone(), rel, edition, path_deps, ext, out, bridged: false, hand: vec![], checked: vec![] }
}

/// `#[no_mangle] extern "C" fn`: C kütüphanesi (sculta-wasm); Rattle da böyle ad açar. Tarayıcı dosyası (wasm) üretmez.
fn exports_c(dir: &Path) -> bool {
    let mut files = vec![];
    crate::rust_files(&dir.join("src"), &Default::default(), &mut files);
    files.iter().any(|f| fs::read_to_string(f).is_ok_and(|t| t.contains("no_mangle") && t.contains("extern \"C\" fn")))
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

/// Rattle'ın henüz derlemediği `impl Trait for [T]` / `for str` bloklarını (başka crate'in trait'i ya da
/// ilişkili tipli) yalnız Rattle derlemesinde kapatır ve crate'e `rattle` özelliğini ekler. Kabuk
/// dosyalarına bakılmaz. Döner: "crate dosya:satır `impl ...`".
fn gate_slice_impls(root: &Path) -> (Vec<String>, HashMap<String, String>) {
    use syn::spanned::Spanned;
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    // Dizin tipi → dilim aralığı şablonu (`{}` yerine dizin ifadesi), kapatılan `index` gövdesinden.
    let mut templates: HashMap<String, String> = HashMap::new();
    for c in crates.iter().filter(|c| c.dir.join("src/lib.rs").exists()) {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let mut own = HashSet::new();
        let parsed: Vec<(PathBuf, String, syn::File)> = files
            .into_iter()
            .filter(|f| !is_shell(&f.display().to_string()))
            .filter_map(|f| {
                let t = fs::read_to_string(&f).ok()?;
                let a = syn::parse_file(&t).ok()?;
                own.extend(uyum::defined(&a));
                Some((f, t, a))
            })
            .collect();
        let mut touched = false;
        for (f, text, ast) in &parsed {
            let mut lines: Vec<usize> = vec![];
            // Satır içi modüllerdekiler de (quote'un `pub mod ext`'i).
            let mut items = vec![];
            crate::dilim::items_deep(&ast.items, &mut items);
            for item in items {
                let syn::Item::Impl(i) = item else { continue };
                let on_slice = match &*i.self_ty {
                    syn::Type::Slice(_) => true,
                    syn::Type::Path(p) => p.path.is_ident("str"),
                    _ => false,
                };
                let Some((_, t, _)) = &i.trait_ else { continue };
                let name = t.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
                let assoc = i.items.iter().any(|x| matches!(x, syn::ImplItem::Type(_)));
                let already = i.attrs.iter().any(|a| quote_tokens(a).replace(' ', "").contains("feature=\"rattle\""));
                if on_slice && !already && (assoc || !own.contains(&name)) {
                    if let Some((ty, tpl)) = index_template(i) {
                        templates.entry(ty).or_insert(tpl);
                    }
                    let at = i.attrs.first().map_or(i.span(), |a| a.span()).start().line;
                    lines.push(at);
                    out.push(format!(
                        "{} {}:{} `impl {name} for {}`",
                        c.name,
                        f.strip_prefix(root).unwrap_or(f).display(),
                        at,
                        quote::ToTokens::to_token_stream(&*i.self_ty).to_string().replace(' ', "")
                    ));
                }
            }
            if lines.is_empty() {
                continue;
            }
            let mut ls: Vec<String> = text.lines().map(String::from).collect();
            for at in lines.into_iter().rev() {
                let indent: String = ls[at - 1].chars().take_while(|c| c.is_whitespace()).collect();
                ls.insert(at - 1, format!("{indent}#[cfg(not(feature = \"rattle\"))] // rattle-tr: Rattle dilime/str'ye bu trait'i henüz uygulamıyor"));
            }
            let _ = fs::write(f, ls.join("\n") + "\n");
            touched = true;
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    (out, templates)
}

/// `impl Index<Ty> for [u8] { fn index(&self, i: Ty) -> .. { &self[RANGE] } }` → (`Ty`, RANGE'in `i` yerine
/// `{}` konmuş metni).
fn index_template(i: &syn::ItemImpl) -> Option<(String, String)> {
    let (_, path, _) = i.trait_.as_ref()?;
    let seg = path.segments.last()?;
    let syn::PathArguments::AngleBracketed(a) = &seg.arguments else {
        return None;
    };
    let syn::GenericArgument::Type(ty) = a.args.first()? else {
        return None;
    };
    let ty = quote::ToTokens::to_token_stream(ty).to_string().replace(' ', "");
    let f = i.items.iter().find_map(|x| match x {
        syn::ImplItem::Fn(f) if f.sig.ident == "index" || f.sig.ident == "index_mut" => Some(f),
        _ => None,
    })?;
    let param = f.sig.inputs.iter().find_map(|a| match a {
        syn::FnArg::Typed(p) => match &*p.pat {
            syn::Pat::Ident(id) => Some(id.ident.to_string()),
            _ => None,
        },
        _ => None,
    })?;
    let syn::Stmt::Expr(e, None) = f.block.stmts.last()? else {
        return None;
    };
    let e = match e {
        syn::Expr::Reference(r) => &*r.expr,
        e => e,
    };
    let syn::Expr::Index(ix) = e else { return None };
    let range = quote::ToTokens::to_token_stream(&*ix.index).to_string();
    // Belirteç dizisinde parametre adını yer tutucuyla değiştir (yalnız tam belirteçler).
    let tpl = range.split(' ').map(|t| if t == param { "{}" } else { t }).collect::<Vec<_>>().join(" ").replace(" . ", ".").replace(" .. ", "..").replace(" ..= ", "..=");
    Some((ty, tpl))
}

/// Kapatılan dilim uygulamalarını crate'in kendi kullandığı yerlere gömer: `cargo check --features rattle`
/// "cannot be indexed by `Ty`" dedikçe o dizin ifadesi şablonla değiştirilir. Döner: değiştirilen yer sayısı.
fn inline_index_uses(root: &Path, pkg: &str, templates: &HashMap<String, String>) -> usize {
    let mut done = 0;
    let spec = crate::pkg_spec(root, pkg);
    for _ in 0..6 {
        let out = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["check", "-q", "--tests", "--message-format=json", "-p", &spec, "--features", "rattle"])
            .current_dir(root)
            .stderr(std::process::Stdio::null())
            .output();
        let Ok(out) = out else { break };
        let mut edits: BTreeMap<PathBuf, Vec<(usize, usize, String)>> = BTreeMap::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let Some(m) = v.get("message") else { continue };
            let text = m.get("message").and_then(|x| x.as_str()).unwrap_or("");
            let Some(ty) = text.split("cannot be indexed by `").nth(1).and_then(|t| t.split('`').next()) else {
                continue;
            };
            // Hata tipi yoluyla yazabilir (`search::Span`); şablon kısa adla kayıtlı.
            let ty = ty.replace(' ', "");
            let Some(tpl) = templates.get(&ty).or_else(|| templates.get(ty.rsplit("::").next().unwrap_or(&ty))) else {
                continue;
            };
            let Some(span) = m.get("spans").and_then(|s| s.as_array()).and_then(|s| s.iter().find(|x| x.get("is_primary") == Some(&serde_json::Value::Bool(true)))) else {
                continue;
            };
            let (Some(file), Some(a), Some(b)) =
                (span.get("file_name").and_then(|x| x.as_str()), span.get("byte_start").and_then(|x| x.as_u64()), span.get("byte_end").and_then(|x| x.as_u64()))
            else {
                continue;
            };
            edits.entry(root.join(file)).or_default().push((a as usize, b as usize, tpl.clone()));
        }
        if edits.is_empty() {
            break;
        }
        for (file, mut es) in edits {
            let Ok(mut t) = fs::read_to_string(&file) else {
                continue;
            };
            es.sort();
            es.dedup();
            for (a, b, tpl) in es.into_iter().rev() {
                let expr = t[a..b].to_string();
                let simple = expr.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.');
                let expr = if simple { expr } else { format!("({expr})") };
                t.replace_range(a..b, &tpl.replace("{}", &expr));
                done += 1;
            }
            let _ = fs::write(&file, t);
        }
    }
    done
}

/// Cargo'nun varsayılan derlemesinde açık olan özellikler ve isteğe bağlı bağımlılıklar: `default`'tan
/// başlayıp `[features]` zinciri izlenir (`dep:x`, `x/y`, `x?/y` ve isteğe bağlı bağımlılığın örtük özelliği).
/// Rattle derlemesi aynı özelliklerle yapılır: varsayılan `alloc` kapalı kalırsa `Cow` gibi adlar kaybolur
/// (percent-encoding), varsayılan olmayan `serde` açılırsa serde_core'un ağır kanıtı gelir (toml_datetime).
/// Döner: (özellikler, açık isteğe bağlı bağımlılıkların paket adları, tüm isteğe bağlı paket adları).
/// `port --ozellikler a,b [--varsayilansiz]`: taşınan crate'in (kökün) Rattle'da hangi özelliklerle derleneceği.
/// Bir kütüphaneyi onu kullananın gördüğü biçimde taşımak için (rand, chacha20'yi `cipher`'sız, `rng` ile kullanır).
pub(crate) static FEATURES: std::sync::OnceLock<(PathBuf, bool, Vec<String>)> = std::sync::OnceLock::new();

/// `--ozellikler`/`--varsayilansiz` seçildiyse aynı seçimi yapan cargo argümanları (yalnız kök crate). Kuralların
/// deneme derlemeleri bunları da görmeli: yoksa seçilen özelliğin arkasındaki kod (log'un `std`'li
/// `set_boxed_logger`'ı) hiç derlenmeden "geçti" sayılır.
pub(crate) fn chosen_feature_args(root: &Path, pkg: &str) -> Vec<String> {
    let Some((r, no_default, extra)) = FEATURES.get() else { return vec![] };
    let root_pkg =
        fs::read_to_string(root.join("Cargo.toml")).ok().and_then(|m| m.parse::<toml::Table>().ok()).and_then(|t| Some(t.get("package")?.get("name")?.as_str()?.to_string()));
    if !fs::canonicalize(root).is_ok_and(|d| &d == r) || root_pkg.as_deref() != Some(pkg) {
        return vec![];
    }
    let mut v = vec![];
    if *no_default {
        v.push("--no-default-features".to_string());
    }
    if !extra.is_empty() {
        v.push("--features".to_string());
        v.push(extra.join(","));
    }
    v
}

pub(crate) fn default_features(dir: &Path) -> (Vec<String>, HashSet<String>, HashSet<String>) {
    let Some(doc) = fs::read_to_string(dir.join("Cargo.toml")).ok().and_then(|m| m.parse::<toml::Table>().ok()) else {
        return (vec![], HashSet::new(), HashSet::new());
    };
    // isteğe bağlı bağımlılık: anahtar → paket adı
    // `[dependencies]` ve hedefe özel `[target.'cfg(..)'.dependencies]` (hashbrown'ın `cfg(any())` serde'si).
    let mut dep_tables: Vec<&toml::Table> = doc.get("dependencies").and_then(|d| d.as_table()).into_iter().collect();
    if let Some(targets) = doc.get("target").and_then(|t| t.as_table()) {
        dep_tables.extend(targets.values().filter_map(|v| v.get("dependencies").and_then(|d| d.as_table())));
    }
    let optional: HashMap<String, String> = dep_tables
        .iter()
        .flat_map(|t| t.iter())
        .filter(|(_, v)| v.get("optional").and_then(|o| o.as_bool()) == Some(true))
        .map(|(k, v)| (k.clone(), v.get("package").and_then(|p| p.as_str()).unwrap_or(k).to_string()))
        .collect();
    let table = doc.get("features").and_then(|f| f.as_table());
    // Yalnız işlemciye özgü komut modülünü açan özellik Rattle'da açılmaz (base64'ün `simd-unsafe`'i).
    let arch = arch_only_features(dir);
    let mut features: Vec<String> = Vec::new();
    let mut deps: HashSet<String> = HashSet::new();
    let mut stack = vec!["default".to_string()];
    if let Some((root, no_default, extra)) = FEATURES.get()
        && fs::canonicalize(dir).is_ok_and(|d| &d == root)
    {
        if *no_default {
            stack.clear();
        }
        stack.extend(extra.iter().cloned());
    }
    let mut seen = HashSet::new();
    while let Some(f) = stack.pop() {
        if !seen.insert(f.clone()) {
            continue;
        }
        if let Some(d) = f.strip_prefix("dep:") {
            if let Some(p) = optional.get(d) {
                deps.insert(p.clone());
            }
            continue;
        }
        if let Some((d, _)) = f.split_once('/') {
            // `x/y` bağımlılığı açar, `x?/y` açmaz.
            if !d.ends_with('?')
                && let Some(p) = optional.get(d)
            {
                deps.insert(p.clone());
                if table.is_none_or(|t| !t.contains_key(d)) {
                    stack.push(d.to_string());
                }
            }
            continue;
        }
        // Derleyici eklentisi olmak (`extern crate proc_macro`) Rattle'da yok: proc-macro2, quote ve syn onsuz da çalışır.
        if arch.contains(&f) || f == "proc-macro" {
            continue;
        }
        if let Some(vals) = table.and_then(|t| t.get(&f)).and_then(|v| v.as_array()) {
            if f != "default" {
                features.push(f.clone());
            }
            stack.extend(vals.iter().filter_map(|v| v.as_str().map(String::from)));
        } else if let Some(p) = optional.get(&f) {
            // `dep:` ile anılmayan isteğe bağlı bağımlılığın örtük özelliği
            features.push(f.clone());
            deps.insert(p.clone());
        }
    }
    features.sort();
    (features, deps, optional.into_values().collect())
}

/// `[package.metadata.rust2rattle] kanitta-kapali = [..]`: kanıtlı hedefte açılmayan özellikler, onları açanlarla birlikte
/// (regex-automata'nın baştan kurulan DFA'sı: yalnız hızlandırır, tablosunu ham baytlardan okur).
pub(crate) fn closed_when_proved(dir: &Path) -> HashSet<String> {
    let Some(doc) = fs::read_to_string(dir.join("Cargo.toml")).ok().and_then(|m| m.parse::<toml::Table>().ok()) else { return HashSet::new() };
    let mut closed: HashSet<String> = (|| doc.get("package")?.get("metadata")?.get("rust2rattle")?.get("kanitta-kapali")?.as_array())()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    let table = doc.get("features").and_then(|f| f.as_table());
    while !closed.is_empty() {
        let more: Vec<String> = table
            .into_iter()
            .flatten()
            .filter(|(k, v)| !closed.contains(*k) && v.as_array().into_iter().flatten().any(|x| x.as_str().is_some_and(|x| closed.contains(x))))
            .map(|(k, _)| k.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        closed.extend(more);
    }
    closed
}

/// Kanıtlı hedefin özellikleriyle `cargo` argümanları.
pub(crate) fn proof_args(dir: &Path) -> Vec<String> {
    let proof = format!("rattle,{}", crate::soyut::PROOF_FEATURE);
    let closed = closed_when_proved(dir);
    if closed.is_empty() {
        return vec!["--features".into(), proof];
    }
    let mut on: Vec<String> = default_features(dir).0.into_iter().filter(|f| !closed.contains(f)).collect();
    on.push(proof);
    vec!["--no-default-features".into(), "--features".into(), on.join(",")]
}

/// `port --kanitta-kapali a,b`: seçimi crate'in `Cargo.toml`'una yazar.
pub(crate) fn close_when_proved(root: &Path, features: &str) {
    let toml = root.join("Cargo.toml");
    if let Ok(m) = fs::read_to_string(&toml)
        && !m.contains("kanitta-kapali")
    {
        let list = features.split(',').map(|f| format!("\"{}\"", f.trim())).collect::<Vec<_>>().join(", ");
        fs::write(&toml, format!("{}\n\n[package.metadata.rust2rattle]\nkanitta-kapali = [{list}]\n", m.trim_end())).ok();
    }
}

/// `cargo check -q -p <ad@sürüm> <ekler>` geçti mi.
pub(crate) fn cargo_ok(root: &Path, pkg: &str, extra: &[&str]) -> bool {
    std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["check", "-q", "-p", &crate::pkg_spec(root, pkg)])
        .args(extra)
        .current_dir(root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Rattle'da açık kalan bir `#[test]` var mı: hepsi kapandıysa (syn) test hedefi "has no tests" ile düşer.
fn has_open_test(text: &str) -> bool {
    let closed = "#[cfg(not(feature = \"rattle\"))]";
    text.match_indices("#[test]").any(|(at, _)| {
        // Belgede geçen `#[test]` (syn) test değildir: satır onunla başlamalı.
        if !text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at].trim().is_empty() {
            return false;
        }
        // Bir üst satır kapıysa ya da kapı makroya alınan öğenin önündeyse kapalı.
        let above = text[..at].trim_end();
        let above = above.strip_suffix("__r2r_oge! {").unwrap_or(above).trim_end();
        !above.ends_with(closed)
    })
}

/// Yalnız kanıtlı hedefi değiştiren kurallar (`rust2rattle kural kanit .`).
pub(crate) fn proof_twins(root: &Path) -> Vec<String> {
    let rules: [fn(&Path) -> Vec<String>; 20] = [
        crate::vektor::run,
        crate::bayt::run,
        crate::hucre::run,
        crate::bosyer::run,
        crate::birkez::run,
        crate::ayrik::run,
        crate::denetimli::weak_thread_impls,
        crate::hata::run,
        crate::parca::run,
        crate::baslik::run,
        crate::igne::proved_pins,
        crate::kilit::run,
        crate::havuz::run,
        crate::rastgele::run,
        crate::atomik::run,
        crate::sozdizim::run,
        crate::tipsayi::deep_in_tests,
        crate::kalip::run,
        crate::son::run,
        // Ötekiler ham kodu kapattıktan sonra geriye kalan ölü kod.
        crate::olu::run,
    ];
    rules.iter().flat_map(|r| r(root)).collect()
}

#[cfg(test)]
mod open_tests {
    #[test]
    fn acik_test() {
        assert!(!super::has_open_test("/// `#[test]`\nfn a() {}\n#[cfg(not(feature = \"rattle\"))]\n#[test]\nfn b() {}"));
        assert!(super::has_open_test("mod t {\n    #[test]\n    fn a() {}\n}"));
    }
}

fn has_rattle_feature(dir: &Path) -> bool {
    fs::read_to_string(dir.join("Cargo.toml")).ok().and_then(|m| m.parse::<toml::Table>().ok()).is_some_and(|d| d.get("features").and_then(|f| f.get("rattle")).is_some())
}

/// Crate ya da altındaki bir crate köprüden yabancı kod çağırıyor mu.
/// `name` ve altındaki köprülü crate'ler (her biri bir kez).
fn bridged_below(name: &str, by_name: &HashMap<&str, &Info>, out: &mut Vec<String>) {
    let i = by_name[name];
    if i.bridged && !out.contains(&i.name) {
        out.push(i.name.clone());
    }
    for d in &i.path_deps {
        bridged_below(d, by_name, out);
    }
}

fn foreign_below(name: &str, by_name: &HashMap<&str, &Info>) -> bool {
    let i = by_name[name];
    i.bridged || i.path_deps.iter().any(|d| foreign_below(d, by_name))
}

/// Kütüphane yine bütünüyle kanıtlanır; bir programın kararına yalnız programın ulaştığı parçaları girer.
const SLICED: &str = "    # std'nin kanıtsız `Box<dyn Any>::downcast`'ini içerir: onu çağırmayan program karar alabilsin.\n    sliced = True,\n";

/// `kutu.downcast::<T>()`: std'de kanıtsızdır (`T` kopyalanamıyorsa kanıtlı karşılığı yok). `downcast_ref`/`_mut` ve `Arc::downcast` değil.
fn takes_boxed_value(text: &str) -> bool {
    struct Find(bool);
    impl<'a> syn::visit::Visit<'a> for Find {
        fn visit_expr_method_call(&mut self, m: &'a syn::ExprMethodCall) {
            self.0 |= m.method == "downcast" && m.args.is_empty();
            syn::visit::visit_expr_method_call(self, m);
        }
    }
    let mut find = Find(false);
    if text.contains(".downcast")
        && let Ok(ast) = syn::parse_file(text)
    {
        syn::visit::Visit::visit_file(&mut find, &ast);
    }
    find.0
}

/// `@rattle_kutuphaneler//<paket>:<ad>.kanitli` dilimli mi?
fn is_sliced(registry: &Path, target: &str) -> bool {
    let Some((package, name)) = target.strip_prefix("@rattle_kutuphaneler//").and_then(|t| t.split_once(':')) else { return false };
    fs::read_to_string(registry.join(package).join("BUILD.bazel"))
        .is_ok_and(|t| t.split_once(&format!("name = \"{name}\"")).is_some_and(|(_, rest)| rest.split("\n)\n").next().is_some_and(|r| r.contains("sliced = True"))))
}

/// Programın kanıtlı hedefi: `main` ve altındaki bütün crate'ler kanıtlanır, ikili o kanıttan derlenir. `outside`: Rust'ta kalan
/// kapıları olan crate'ler; varsa karar koşulludur ve `<hedef>.verdict.axioms` neyin varsayıldığını listeler.
fn proved_program(n: &str, bag: bool, outside: &[String]) -> String {
    let features = if bag { format!("\"rattle\", \"{}\"", crate::bagla::FEATURE) } else { "\"rattle\"".to_string() };
    let foreign = match (bag, outside.is_empty()) {
        (true, _) => format!("    foreign_stack = 2097152,\n    rust_deps = [\":{n}_rust\"],\n    axioms = {},\n", list(outside)),
        (false, false) => format!("    cc_deps = [],\n    axioms = {},\n", list(outside)),
        (false, true) => String::new(),
    };
    let note = if outside.is_empty() { "Varsayım yok." } else { "Rust'ta kalan kapılar kanıtın dışındadır; varsayımlar `.verdict.axioms` dosyasında." };
    format!(
        "\n# Programın bütünü, kanıtlı: ikili kanıttan derlenir. {note}\nrattle_binary(\n    name = \"{n}_program.kanitli\",\n    crate_features = [{features}],\n    o3 = True,\n    whole_program = True,\n{foreign}    root = \"src/main.rs\",\n    deps = {},\n)\n",
        list(&["@rattle//library/std".to_string(), format!(":{n}.kanitli")])
    )
}

fn label(rel: &str, target: &str) -> String {
    format!("//{rel}:{target}")
}

fn list(items: &[String]) -> String {
    if items.is_empty() {
        return "[]".into();
    }
    format!("[\n{}    ]", items.iter().map(|i| format!("        \"{i}\",\n")).collect::<String>())
}

fn bazel(root: &Path, module_dir: &Path, infos: &[Info]) -> Result<Vec<String>, String> {
    let mut written = vec![];
    let ins: Vec<&Info> = infos.iter().filter(|i| i.out.is_none()).collect();
    if ins.is_empty() {
        return Ok(written);
    }
    let by_name: HashMap<&str, &Info> = ins.iter().map(|i| (i.name.as_str(), *i)).collect();

    // Rattle'ın kendi ayarları: rules_rust sürümü, Rust derleyicisi, Bazel sürümü.
    let rattle_module = fs::read_to_string(module_dir.join("MODULE.bazel")).map_err(|e| e.to_string())?;
    let rules_rust = rattle_module
        .lines()
        .find(|l| l.contains("name = \"rules_rust\"") && l.contains("version"))
        .and_then(|l| l.split("version = \"").nth(1))
        .and_then(|v| v.split('"').next())
        .unwrap_or("0.74.0")
        .to_string();
    let toolchain = match (rattle_module.find("rust = use_extension("), rattle_module.find("use_repo(rust, \"rust_toolchains\")")) {
        (Some(a), Some(b)) if a < b => rattle_module[a..b].to_string() + "use_repo(rust, \"rust_toolchains\")\n",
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
    let name = root.file_name().map(|n| n.to_string_lossy().to_lowercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_")).unwrap_or_else(|| "proje".into());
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
    let kutuphaneler = module_dir.parent().map(|r| r.join("kutuphaneler"));
    if let Some(k) = kutuphaneler.as_ref().filter(|k| ins.iter().flat_map(|i| &i.ext).any(|e| k.join(&e.package).join("BUILD.bazel").exists())) {
        let _ = write!(
            m,
            "\n# Rattle'a çevrilmiş kütüphaneler (rattle-tr `kutuphaneler/`).\nbazel_dep(name = \"rattle_kutuphaneler\")\nlocal_path_override(\n    module_name = \"rattle_kutuphaneler\",\n    path = \"{}\",\n)\n",
            kopru::relative(root, k)
        );
    }
    if !exts.is_empty() {
        m += "\n# Kabukların dış kütüphaneleri, Cargo.toml'lardaki sürüm ve özelliklerle.\ncrate = use_extension(\"@rules_rust//crate_universe:extensions.bzl\", \"crate\")\n";
        for e in &exts {
            let _ = writeln!(
                m,
                "crate.spec(\n    default_features = {},\n    features = [{}],\n    package = \"{}\",\n    version = \"{}\",\n)",
                if e.default_features { "True" } else { "False" },
                e.features.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(", "),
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
        (".bazelignore", format!("target\n{}\n{}\n", crate::bicim::DEPS, crate::getir::DIR)),
    ] {
        if f == ".bazelignore" {
            match fs::read_to_string(root.join(f)) {
                Err(_) => {
                    fs::write(root.join(f), t).map_err(|e| e.to_string())?;
                    written.push(format!("{f} yazıldı"));
                }
                // Rattle'a giren bir crate'in klasörü yok sayılıyorsa Bazel onun BUILD'ini görmez.
                Ok(old) => {
                    let hides = |l: &str| {
                        let l = l.trim().trim_matches('/');
                        !l.is_empty() && ins.iter().any(|i| i.rel == l || i.rel.starts_with(&format!("{l}/")))
                    };
                    if old.lines().any(hides) {
                        let kept: String = old.lines().filter(|l| !hides(l)).map(|l| format!("{l}\n")).collect();
                        fs::write(root.join(f), kept).map_err(|e| e.to_string())?;
                        written.push(format!("{f}: Rattle'a giren crate'lerin klasörleri çıkarıldı"));
                    }
                }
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
    // Bazel yalnız adı verilen dosyayı derlemeye gösterir; crate dizininin dışındakini paketi açmalı.
    let mut opened: HashMap<&str, BTreeSet<String>> = HashMap::new();
    let mut embeds: HashMap<&str, Vec<String>> = HashMap::new();
    for i in &ins {
        for (rel, file) in embedded_files(&i.dir).iter().filter_map(|f| package_of(f, root, &ins)) {
            let own = rel == i.rel;
            embeds.entry(&i.rel).or_default().push(if own { file.clone() } else { format!("//{rel}:{file}") });
            if !own {
                opened.entry(rel).or_default().insert(file);
            }
        }
    }
    if ins.iter().all(|i| !i.rel.is_empty()) {
        let top = root.join("BUILD.bazel");
        if opened.contains_key("") || !top.exists() {
            write_marked(&top, &format!("{MARK}.\n{}", exports(opened.get(""))), &mut written)?;
        }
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
        let (_, enabled, optional) = default_features(&i.dir);
        // Köprülü crate'te yalnız kabuğun kullandığı kütüphane (ör. serde_json) Rattle'a girmez:
        // Rattle derlemesinde kabuğun yerinde köprü durur.
        let rattle_text = if i.bridged {
            let mut fs_ = Vec::new();
            rust_files(&i.dir.join("src"), &HashSet::new(), &mut fs_);
            fs_.iter()
                .filter(|f| {
                    let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                    !stem.ends_with("_kopru") && !f.with_file_name(format!("rattle_{stem}.rs")).exists()
                })
                .filter_map(|f| fs::read_to_string(f).ok())
                .collect::<String>()
        } else {
            String::new()
        };
        // Rattle'da bulunmayan açık isteğe bağlı bağımlılıklar (hashbrown'ın `allocator-api2`'si): onları açan
        // özellikler Rattle derlemesinde kapanır.
        let mut missing_optional: Vec<String> = vec![];
        for e in &i.ext {
            // Varsayılan derlemede kapalı isteğe bağlı bağımlılık Rattle'a da girmez.
            if optional.contains(&e.package) && !enabled.contains(&e.package) {
                continue;
            }
            if optional.contains(&e.package) && !module_dir.parent().is_some_and(|r| r.join("kutuphaneler").join(&e.package).join("BUILD.bazel").exists()) {
                missing_optional.push(e.key.clone());
                continue;
            }
            // Rattle'a çevrilmiş kütüphane (rattle-tr `kutuphaneler/`): Rattle tarafı onu kullanır.
            let unused = crate::vektorsuz::only_in_closed_modules(&i.dir, &e.key);
            if !unused
                && (!i.bridged || rattle_text.contains(e.key.as_str()))
                && module_dir.parent().is_some_and(|r| r.join("kutuphaneler").join(&e.package).join("BUILD.bazel").exists())
            {
                let d = format!("@rattle_kutuphaneler//{}:{}", e.package, e.package.replace('-', "_"));
                if !deps.contains(&d) {
                    deps.push(d);
                }
            }
            let l = format!("@crates//:{}", e.package);
            // Hedefe özgü bağımlılıklar aynı paketi birçok kez verebilir (getrandom'ın 9 `libc`'i); Bazel tekrar istemez.
            if rdeps.contains(&l) {
                continue;
            }
            if e.key != e.package.replace('-', "_") {
                aliases.push(format!("        \"{l}\": \"{}\",\n", e.key));
            }
            rdeps.push(l);
        }
        let n = &i.name;
        let program = crate::program::runs_in_rattle(&i.dir);
        let mut b = format!(
            "{MARK}; elle değiştirirseniz bu satırı silin (silinmezse yeniden üretilir).\n\n\
             load(\"@rattle//bazel:rules.bzl\", {}\"rattle_library\", \"rattle_test\")\n\
             load(\"@rules_rust//rust:defs.bzl\", \"rust_library\")\n\n",
            if program { "\"rattle_binary\", " } else { "" }
        );
        // Yabancı kod çağıran bir crate'in test programı libc ile başlar: Rattle bunu açıkça ister.
        let test_cc = if foreign_below(&i.name, &by_name) { "    cc_deps = [],\n" } else { "" };
        let rattle_feature = "    crate_features = [\"rattle\"],\n".to_string();
        // Rattle, testi olmayan crate için test hedefini reddeder ("has no tests").
        let tests = {
            let mut fs_ = Vec::new();
            rust_files(&i.dir.join("src"), &HashSet::new(), &mut fs_);
            let has = fs_.iter().any(|f| fs::read_to_string(f).is_ok_and(|t| has_open_test(&t)));
            // Kütüphane denetimden geçtiyse ASCII olmayan adlar testlerdedir (bitflags: `const 一`):
            // Rattle onları okuyamaz, testler kurulmaz; kütüphane yine kurulur.
            let odd = fs_.iter().find_map(|f| fs::read_to_string(f).ok().and_then(|t| crate::uyum::non_ascii_ident(&t)).map(|x| (f.clone(), x)));
            if let (true, Some((f, x))) = (has, &odd) {
                println!("- `{}`: testleri Rattle'da kurulmadı: {} içinde ASCII olmayan ad `{x}` var, Rattle okuyamıyor", i.pkg, f.display());
            }
            has && odd.is_none()
        };
        let (features, rust_deps) = if i.bridged {
            (rattle_feature, format!("    rust_deps = [\":{n}_rust\"],\n"))
        } else if has_rattle_feature(&i.dir) {
            (rattle_feature, String::new())
        } else {
            (String::new(), String::new())
        };
        // İsteğe bağlı bir bağımlılık Rattle'a çevrilmişse onu açan özellik de açılır (ör. `serde`):
        // yoksa ona bağlı kod (açılmış serde türetmeleri gibi) Rattle'da hiç derlenmezdi.
        let features = {
            let mut names: Vec<String> = if features.is_empty() { vec![] } else { vec!["rattle".into()] };
            // Kodda anılmasa da açık olan isteğe bağlı bağımlılık (örtük özelliğiyle) Rattle'da yoksa o da kapanır.
            for p in &enabled {
                let present = module_dir.parent().is_some_and(|r| r.join("kutuphaneler").join(p).join("BUILD.bazel").exists());
                if !present && !missing_optional.contains(p) {
                    missing_optional.push(p.clone());
                }
            }
            let off = features_needing(&i.dir, &missing_optional);
            names.extend(default_features(&i.dir).0.into_iter().filter(|f| !off.contains(f)));
            if names.is_empty() { String::new() } else { format!("    crate_features = [{}],\n", names.iter().map(|f| format!("\"{f}\"")).collect::<Vec<_>>().join(", ")) }
        };
        // Sabitlenmiş derleme betiğinin `cargo:rustc-env` değerleri: `env!` bunları bulur.
        let features = {
            let mut env = crate::betik::build_env(&i.dir);
            env.extend(cargo_env(root, &i.dir));
            if env.is_empty() { features } else { format!("{features}    crate_env = {{{}}},\n", env.iter().map(|(k, v)| format!("{k:?}: {v:?}")).collect::<Vec<_>>().join(", ")) }
        };
        let _ = write!(
            b,
            "# Rattle'da, kanıtsız: derlenir{}.\n# const_eval: `thread_local!` gibi sabitler std'nin tiplerini derleme anında ister (fastrand).\nrattle_library(\n    name = \"{n}\",\n    const_eval = True,\n{features}    proved = False,\n    root = \"src/lib.rs\",\n{rust_deps}    visibility = [\"//visibility:public\"],\n    deps = {},\n)\n",
            if tests { " ve testleri çalışır" } else { " (kendi testi yok)" },
            list(&deps)
        );
        if tests {
            let _ = write!(b, "\nrattle_test(\n    name = \"{n}_test\",\n    size = \"large\",\n{test_cc}    crate = \":{n}\",\n    proved = False,\n)\n");
        }
        if program {
            let bag = crate::bagla::wired(&i.dir);
            let (note, on, foreign, cc) = if bag {
                // Dış kod (TLS, süreç açma) çağıranın yığınında çalışır; 100 KB yetmez.
                (
                    "programın Rust hâlinden (`_rust`) bağlanır.",
                    format!("\"rattle\", \"{}\"", crate::bagla::FEATURE),
                    "    foreign_stack = 2097152,\n",
                    format!("    rust_deps = [\":{n}_rust\"],\n"),
                )
            } else {
                ("burada bağlı değildir; onlara gelince program durur.", "\"rattle\"".to_string(), "", test_cc.to_string())
            };
            let _ = write!(
                b,
                "\n# Programın kendisi, Rattle'da derlenmiş hâliyle: `bazel run -c opt //..:{n}_program -- ..`. Rust'ta kalan işler\n# (kapılar) {note}\nrattle_binary(\n    name = \"{n}_program\",\n    crate_features = [{on}],\n{foreign}    o3 = True,\n{cc}    proved = False,\n    root = \"src/main.rs\",\n    deps = {},\n)\n",
                list(&["@rattle//library/std".to_string(), format!(":{n}")])
            );
        }
        // Köprülü crate de kanıtlanır: kabuğun fonksiyonları kanıtsız kabul edilir (`rust_deps`).
        {
            let kdeps: Vec<String> = deps.iter().map(|d| if d.starts_with("//") || d.starts_with("@rattle_kutuphaneler//") { format!("{d}.kanitli") } else { d.clone() }).collect();
            // Çevrilmiş kütüphanenin kanıtlı hedefi yoksa (ör. kanıtı elle sözleşme ister) bu da kanıtlanamaz.
            let libs_proved = kdeps.iter().filter(|d| d.starts_with("@rattle_kutuphaneler//")).all(|d| {
                let (pkg, name) = d["@rattle_kutuphaneler//".len()..].split_once(':').unwrap_or(("", ""));
                module_dir
                    .parent()
                    .is_some_and(|r| fs::read_to_string(r.join("kutuphaneler").join(pkg).join("BUILD.bazel")).is_ok_and(|t| t.contains(&format!("name = \"{name}\""))))
            });
            // `unsafe` kod (ham işaretçi, `unsafe impl Send/Sync`) kanıtlı derlemede elle kanıt (proofs/) ister; yoksa
            // kanıtlı hedef yazılmaz (temel ölçüm 21 Ara: lazy_static, scopeguard "no rule proves this statement").
            let closed = closed_when_proved(&i.dir);
            let needs_hand_proof = !i.dir.join("proofs").is_dir() && {
                let mut fs_ = Vec::new();
                crate::rust_files(&i.dir.join("src"), &HashSet::new(), &mut fs_);
                fs_.retain(|f| !crate::is_shell(&f.display().to_string()));
                let mut on: Vec<String> = features.split('"').skip(1).step_by(2).map(str::to_string).collect();
                on.retain(|f| !closed.contains(f));
                on.push(crate::soyut::PROOF_FEATURE.into());
                crate::guvenli::crate_needs_proof(&fs_, &on)
            };
            if needs_hand_proof {
                b.push_str("\n# Kanıtlı hedef yok: crate'te `unsafe` kod var, Rattle'ın kanıtı elle kanıt (proofs/) ister.\n");
            }
            if libs_proved && !needs_hand_proof {
                // Kanıtlanamayan hazır yöntemleri kapatan özellik yalnız burada açılır (rand_core'un `fork`'u).
                let mut srcs = Vec::new();
                crate::rust_files(&i.dir.join("src"), &HashSet::new(), &mut srcs);
                let features = if srcs.iter().any(|f| fs::read_to_string(f).is_ok_and(|t| t.contains(crate::soyut::PROOF_FEATURE))) {
                    features.replacen("[\"rattle\"", &format!("[\"rattle\", \"{}\"", crate::soyut::PROOF_FEATURE), 1)
                } else {
                    features.clone()
                };
                let features = closed.iter().fold(features, |all, f| all.replace(&format!("\"{f}\", "), "").replace(&format!(", \"{f}\"]"), "]"));
                // const_eval: kanıtlı derleme sabitleri (ör. `size_of::<T>()` ile dizi boyu) başka crate'in
                // düzenini bilerek hesaplar; kanıtsız derleme bunu istemiyor.
                // Dilimli kütüphane yalnız dilimlilere bağlanabilir ve dış kodu çağıramaz.
                let registry = module_dir.parent().map(|r| r.join("kutuphaneler"));
                let sliceable = !program
                    && i.path_deps.is_empty()
                    && !i.bridged
                    && kdeps.iter().all(|d| d.starts_with("@rattle//library/") || registry.as_deref().is_some_and(|r| is_sliced(r, d)));
                let sliced = if sliceable && srcs.iter().any(|f| fs::read_to_string(f).is_ok_and(|t| takes_boxed_value(&t))) { SLICED } else { "" };
                let _ = write!(
                    b,
                    "\n# Rattle'da, kanıtlı: tanımsız davranış olmadığı kanıtlanır (sözleşme gerekmez).\n# Adı noktalı: Rattle crate adını noktadan önceki kısımdan alır, bağlı crate'ler aynı adla `use` eder.\nrattle_library(\n    name = \"{n}.kanitli\",\n    const_eval = True,\n{features}{sliced}    root = \"src/lib.rs\",\n{rust_deps}    visibility = [\"//visibility:public\"],\n    deps = {},\n)\n",
                    list(&kdeps)
                );
                if program {
                    // Kapıların arkasındaki Rust kodu kanıtın dışındadır: sözleşmeleri `axioms` ile açıkça varsayılır.
                    let bag = crate::bagla::wired(&i.dir);
                    let mut names = vec![];
                    bridged_below(&i.name, &by_name, &mut names);
                    if bag {
                        names.push(format!("{n}_program"));
                    }
                    b.push_str(&proved_program(n, bag, &names));
                }
                if tests {
                    // Köprü çağıran crate'in kanıtlı testi, köprülerin (sözleşmesiz) dış fonksiyonlarını
                    // kanıtsız kabul eder: Rattle bunu `axioms` ile açıkça ister.
                    let axioms = if test_cc.is_empty() {
                        String::new()
                    } else {
                        let mut names = vec![];
                        bridged_below(&i.name, &by_name, &mut names);
                        format!("    axioms = [{}],\n", names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", "))
                    };
                    let _ = write!(b, "\nrattle_test(\n    name = \"{n}_kanitli_test\",\n    size = \"large\",\n{axioms}{test_cc}    crate = \":{n}.kanitli\",\n)\n");
                }
            }
        }
        // Rust tarafı da varsayılan özellikleriyle (http, `std`'siz derlenmiyor); kayıtta olmayan isteğe bağlı bağımlılığı açanlar hariç (flate2, `miniz_oxide`).
        let rust_features = if i.bridged {
            "    crate_features = [\"kopru\"],\n".to_string()
        } else {
            let mut on: Vec<String> = rattle_feature_names(i, kutuphaneler.as_deref().unwrap_or(Path::new("/yok"))).into_iter().filter(|f| f != "rattle").collect();
            if i.dir.join("src/r2r_bag.rs").exists() {
                on.push(crate::bagla::FEATURE.into());
            }
            if on.is_empty() { String::new() } else { format!("    crate_features = {},\n", list(&on)) }
        };
        let embedded = embeds.get(i.rel.as_str()).map_or(String::new(), |files| format!("    compile_data = {},\n", list(files)));
        let alias_text = if aliases.is_empty() { String::new() } else { format!("    aliases = {{\n{}    }},\n", aliases.concat()) };
        // Bazel proc-macro bağımlılığını `deps`'te istemez (thiserror'ın `thiserror-impl`'i): `proc_macro_deps`.
        let pms = crate::ayikla::proc_macro_deps(&i.dir);
        let (pm_deps, rdeps): (Vec<String>, Vec<String>) = rdeps.into_iter().partition(|l| l.strip_prefix("@crates//:").is_some_and(|p| pms.contains(&p.replace('-', "_"))));
        let pm_text = if pm_deps.is_empty() { String::new() } else { format!("    proc_macro_deps = {},\n", list(&pm_deps)) };
        // Hiçbir crate köprülü değilse Rust hedefi kimseye gerekmez; yalnız `bazel test //...`'ı düşürebilir.
        if !infos.iter().any(|x| x.bridged || x.dir.join("src/r2r_bag.rs").exists()) {
            b.push_str(&exports(opened.get(i.rel.as_str())));
            write_marked(&i.dir.join("BUILD.bazel"), &b, &mut written)?;
            continue;
        }
        let _ = write!(
            b,
            "\n# Rust'ta: {}\nrust_library(\n    name = \"{n}_rust\",\n    srcs = glob([\"src/**/*.rs\"]),\n{alias_text}{embedded}{rust_features}    crate_root = \"src/lib.rs\",\n    edition = \"{}\",\n    visibility = [\"//visibility:public\"],\n{pm_text}    deps = {},\n)\n",
            if i.bridged { "gerçek kabuk ve Rattle'ın çağırdığı köprü." } else { "köprülü bir crate buna bağlıysa onun Rust tarafı için." },
            i.edition,
            list(&rdeps)
        );
        b.push_str(&exports(opened.get(i.rel.as_str())));
        write_marked(&i.dir.join("BUILD.bazel"), &b, &mut written)?;
    }
    Ok(written)
}

/// `include_str!`/`include_bytes!` ile gömülen dosyaların tam yolları.
fn embedded_files(dir: &Path) -> BTreeSet<PathBuf> {
    let mut srcs = Vec::new();
    crate::rust_files(&dir.join("src"), &HashSet::new(), &mut srcs);
    let mut out = BTreeSet::new();
    for f in srcs {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        for (at, _) in text.match_indices("include_") {
            let Some(rest) = ["include_str!", "include_bytes!"].iter().find_map(|m| text[at..].strip_prefix(m)) else { continue };
            let arg = rest.trim_start().trim_start_matches(['(', '[', '{']).trim_start();
            let (base, arg) = match arg.strip_prefix("concat!(env!(\"CARGO_MANIFEST_DIR\"),") {
                Some(rest) => (dir, rest.trim_start()),
                None => (f.parent().unwrap_or(dir), arg),
            };
            let Some((name, _)) = arg.strip_prefix('"').and_then(|a| a.split_once('"')) else { continue };
            if let Ok(file) = base.join(name.trim_start_matches('/')).canonicalize() {
                out.insert(file);
            }
        }
    }
    out
}

/// Dosyanın Bazel paketi (onu saran en içteki crate, yoksa kök) ve paket içindeki yolu. Kökün dışındaki dosyanın adı olmaz.
fn package_of<'a>(file: &Path, root: &Path, crates: &'a [&Info]) -> Option<(&'a str, String)> {
    let inside = file.strip_prefix(root.canonicalize().ok()?).ok()?;
    let rel = crates.iter().map(|i| i.rel.as_str()).filter(|r| inside.starts_with(r)).max_by_key(|r| r.len()).unwrap_or("");
    Some((rel, inside.strip_prefix(rel).ok()?.display().to_string()))
}

/// Başka paketin gömdüğü dosyalar, onları taşıyan paketin BUILD'ünde açılır.
fn exports(files: Option<&BTreeSet<String>>) -> String {
    files.map_or(String::new(), |f| format!("\n# Başka crate'lerin gömdüğü dosyalar.\nexports_files({})\n", list(&f.iter().cloned().collect::<Vec<_>>())))
}

fn summary(infos: &[Info], written: &[String], gated: &[String]) -> String {
    let ins: Vec<&Info> = infos.iter().filter(|i| i.out.is_none()).collect();
    let mut s = format!("# Rattle'a çeviri\n\n{} crate'ten {}'i Rattle'a giriyor.\n\n| Crate | Rattle'da | Köprü | Sınama |\n|---|---|---|---|\n", infos.len(), ins.len());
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
            if i.checked.is_empty() { "-".into() } else { i.checked.join("; ") }
        );
    }
    let hand: Vec<&String> = ins.iter().flat_map(|i| &i.hand).collect();
    if !hand.is_empty() {
        s += "\n## Köprüde elle yazılacaklar\n\nRattle tarafında `unimplemented!` ile duruyorlar; derleme geçer, çağrılırsa durur.\n\n";
        for h in hand {
            let _ = writeln!(s, "- {h}");
        }
    }
    if !gated.is_empty() {
        s += "\n## Rattle için kaynakta yapılanlar\n\nProc makrolar (Rattle'da yok) aynı anlamdaki düz Rust'a açıldı. Dilim ya da `str` üzerine başka crate'in trait'i (Rattle henüz desteklemiyor) `#[cfg(not(feature = \"rattle\"))]` ile yalnız Rattle'da kapalı, Rust'ta duruyor.\n\n";
        for g in gated {
            let _ = writeln!(s, "- {g}");
        }
    }
    s += "\n## Dosyalar\n\n";
    for w in written {
        let _ = writeln!(s, "- {w}");
    }
    if !ins.is_empty() {
        s += "\n## Sonra\n\n```sh\nbazel build //...   # Rattle'da derle (Rattle'ın derleyicisi rattle/build'de olmalı)\nbazel test //...    # testler Rattle'da; `.kanitli` hedefleri kanıtı da yapar\n```\n\nRattle'ı derlemeden kanıtlamak için: rust2rattle deposundaki `scripts/prove.sh <klasör>`.\n";
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dilimli_kutuphane() {
        assert!(takes_boxed_value("fn f(b: Box<dyn Any>) -> Option<Box<u8>> { b.downcast::<u8>().ok() }"));
        assert!(!takes_boxed_value("fn f(b: &dyn Any) -> Option<&u8> { b.downcast_ref::<u8>() } // b.downcast()"));
        assert!(!takes_boxed_value("fn f(e: E) { e.downcast(1) }"));
        let dir = std::env::temp_dir().join(format!("r2r_dilimli_{}", std::process::id()));
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::write(dir.join("a/BUILD.bazel"), "l(\n    name = \"a\",\n)\nl(\n    name = \"a.kanitli\",\n    sliced = True,\n)\nl(\n    name = \"b.kanitli\",\n)\n").unwrap();
        let got = ["a", "a.kanitli", "b.kanitli"].map(|n| is_sliced(&dir, &format!("@rattle_kutuphaneler//a:{n}")));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, [false, true, false]);
    }

    #[test]
    fn kanitli_program_hedefi() {
        let kapili = proved_program("a", true, &["fizik".into(), "a_program".into()]);
        assert!(kapili.contains("rust_deps = [\":a_rust\"],\n    axioms = [\n        \"fizik\",\n        \"a_program\",\n    ],"));
        assert!(kapili.contains("\":a.kanitli\"") && !kapili.contains("proved = False"));
        let duz = proved_program("a", false, &[]);
        assert!(!duz.contains("axioms =") && !duz.contains("_deps") && duz.contains("whole_program = True"));
        assert!(proved_program("a", false, &["fizik".into()]).contains("cc_deps = [],\n    axioms = ["));
    }

    #[test]
    fn gomulu_dosyalar() {
        let dir = std::env::temp_dir().join(format!("r2r_gomulu_{}", std::process::id()));
        let put = |f: &str, t: &str| {
            fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            fs::write(dir.join(f), t).unwrap();
        };
        put("a/src/demo/x.glb", "");
        put("a/OKU.md", "");
        put("a/v.txt", "");
        put("dis.txt", "");
        put(
            "a/src/lib.rs",
            "const A: &[u8] = include_bytes!(\"demo/x.glb\");\nconst V: &str = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/v.txt\"));\nconst D: &str = include_str!(\"../../dis.txt\");",
        );
        put("a/src/m/b.rs", "const B: &str = include_str!(\n    \"../../OKU.md\"\n);\nconst Y: &str = include_str!(\"yok.txt\");");
        let got: Vec<_> = embedded_files(&dir.join("a")).iter().map(|f| f.strip_prefix(dir.canonicalize().unwrap()).unwrap().display().to_string()).collect();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, ["a/OKU.md", "a/src/demo/x.glb", "a/v.txt", "dis.txt"]);
    }

    #[test]
    fn dilim_dizini_sablonu() {
        let i: syn::ItemImpl =
            syn::parse_str("impl std::ops::Index<Match> for [u8] { type Output = [u8]; fn index(&self, index: Match) -> &[u8] { &self[index.start..index.end] } }").unwrap();
        let (ty, tpl) = index_template(&i).unwrap();
        assert_eq!(ty, "Match");
        assert_eq!(tpl, "{}.start..{}.end");
    }
}

/// `cfg`'sinde hem `feature = "F"` hem `target_arch` geçen ve dosyası `::arch::` (işlemci komutları) kullanan
/// bir `mod` bildirimi varsa F. Rattle bu komutları vermiyor; böyle bir özellik yalnız o modülü (ve ona bağlı
/// yeniden dışa aktarımları) açar, Rattle derlemesinde kapalı kalır. Kaynak değişmez.
pub(crate) fn arch_only_features(dir: &Path) -> HashSet<String> {
    use quote::ToTokens;
    let mut out = HashSet::new();
    let mut files = Vec::new();
    collect_rs(&dir.join("src"), &mut files);
    for f in &files {
        let Ok(text) = fs::read_to_string(f) else { continue };
        // Bu işlev her kural denemesinde çağrılır: aranan koşul metinde yoksa dosya ayrıştırılmaz.
        if !text.contains("target_arch") {
            continue;
        }
        let Ok(file) = syn::parse_file(&text) else { continue };
        let here = f.parent().unwrap_or(Path::new("."));
        let stem = f.file_stem().and_then(|x| x.to_str()).unwrap_or("");
        let base = if matches!(stem, "lib" | "main" | "mod") { here.to_path_buf() } else { here.join(stem) };
        for item in &file.items {
            let syn::Item::Mod(m) = item else { continue };
            let cfg: String = m.attrs.iter().filter(|a| a.path().is_ident("cfg")).map(|a| a.meta.to_token_stream().to_string()).collect();
            if !cfg.contains("target_arch") {
                continue;
            }
            let body = match &m.content {
                Some((_, items)) => items.iter().map(|i| i.to_token_stream().to_string()).collect::<String>(),
                None => {
                    let path_attr = m.attrs.iter().find_map(|a| match &a.meta {
                        syn::Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
                            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(here.join(s.value())),
                            _ => None,
                        },
                        _ => None,
                    });
                    let name = m.ident.to_string();
                    let candidates = match path_attr {
                        Some(p) => vec![p],
                        None => vec![base.join(format!("{name}.rs")), base.join(&name).join("mod.rs")],
                    };
                    candidates.iter().find_map(|c| fs::read_to_string(c).ok()).unwrap_or_default()
                }
            };
            if !(body.contains("::arch::") || body.contains(":: arch ::")) {
                continue;
            }
            // `feature = "F"` geçişleri (token dizisi: `feature = "F"`).
            let mut rest = cfg.as_str();
            while let Some(i) = rest.find("feature = \"") {
                rest = &rest[i + "feature = \"".len()..];
                if let Some(j) = rest.find('"') {
                    out.insert(rest[..j].to_string());
                    rest = &rest[j..];
                }
            }
        }
    }
    out.remove("rattle");
    if out.is_empty() {
        return out;
    }
    // Özelliğin başka bir kullanımı (`target_arch`'sız bir koşulda) varsa yalnız komut açmıyordur (chacha20'nin
    // `rng`'si AVX2 modülünü de açar ama asıl işi başka).
    // Kabuk dosyaları öznitelikleri boşluklu yazar (`# [cfg (..`); aynı biçime getirilir.
    let texts: Vec<String> =
        files.iter().filter_map(|f| fs::read_to_string(f).ok()).map(|t| t.replace("# ! [", "#![").replace("# [", "#[").replace("feature =\"", "feature = \"")).collect();
    out.retain(|f| {
        let pat = format!("feature = \"{f}\"");
        texts.iter().all(|t| {
            t.match_indices(&pat).all(|(i, _)| {
                let open = match (t[..i].rfind("#["), t[..i].rfind("#![")) {
                    (Some(a), Some(b)) => a.max(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => return false,
                };
                // Özniteliğin sonu: köşeli parantez dengesi.
                let mut depth = 0i32;
                let mut end = t.len();
                for (k, ch) in t[open + 1..].char_indices() {
                    match ch {
                        '[' => depth += 1,
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                end = open + 1 + k;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let attr = &t[open..end.min(t.len())];
                // Yalnız uyarı ayarı (`cfg_attr(feature = "x", deny(unsafe_code))`) davranışı değiştirmez.
                let lint_only = attr.contains("cfg_attr") && ["forbid(", "deny(", "allow(", "warn(", "expect("].iter().any(|l| attr.contains(l));
                // Özellik açıkken bile her zaman yanlış olan koşul (`all(feature = "x", any())`: hedef sabitlemesinin
                // kapattığı aarch64 kolu) kod açmaz.
                let never = attr
                    .trim_start_matches("#!")
                    .trim_start_matches('#')
                    .strip_prefix('[')
                    .and_then(|a| syn::parse_str::<syn::Meta>(a).ok())
                    .filter(|m| m.path().is_ident("cfg"))
                    .and_then(|m| m.require_list().ok().and_then(|l| l.parse_args::<syn::Meta>().ok()))
                    .and_then(|c| crate::cfg_value(&c, std::slice::from_ref(f)))
                    == Some(false);
                end > i && (attr.contains("target_arch") || attr.contains("target_feature") || lint_only || never)
            })
        })
    });
    out
}

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.ends_with(crate::getir::DIR) || p.is_symlink() {
            continue;
        }
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Verilen isteğe bağlı bağımlılıkları açan özellikler: bağımlılığın örtük özelliği (`allocator-api2`) ve
/// değerlerinde `dep:x`, `x` ya da `x/..` geçenler (dolaylı olarak açanlar da).
fn features_needing(dir: &Path, keys: &[String]) -> HashSet<String> {
    let mut off: HashSet<String> = keys.iter().cloned().collect();
    let Some(doc) = fs::read_to_string(dir.join("Cargo.toml")).ok().and_then(|m| m.parse::<toml::Table>().ok()) else {
        return off;
    };
    let Some(table) = doc.get("features").and_then(|f| f.as_table()) else { return off };
    loop {
        let before = off.len();
        for (f, vals) in table {
            if f == "default" || off.contains(f) {
                continue;
            }
            let needs = vals.as_array().is_some_and(|vs| {
                vs.iter().filter_map(|v| v.as_str()).any(|v| {
                    let d = v.strip_prefix("dep:").unwrap_or(v);
                    let d = d.split('/').next().unwrap_or(d);
                    !d.ends_with('?') && off.contains(d)
                })
            });
            if needs {
                off.insert(f.clone());
            }
        }
        if off.len() == before {
            break;
        }
    }
    off
}

/// Crate'in bağımlılıklarından istediği, ama `kutuphaneler`'deki hâlinde kapalı olan özellikler (toml → `toml_datetime/serde`).
fn library_feature_gaps(dir: &Path, on: &[String], kutuphaneler: &Path) -> Vec<String> {
    let read = |p: PathBuf| fs::read_to_string(p).ok();
    let Some(doc) = read(dir.join("Cargo.toml")).and_then(|t| t.parse::<toml::Table>().ok()) else { return vec![] };
    let table = doc.get("features").and_then(|f| f.as_table()).cloned().unwrap_or_default();
    let mut want: std::collections::BTreeSet<(String, String)> = Default::default();
    let (mut todo, mut seen): (Vec<String>, HashSet<String>) = (on.to_vec(), HashSet::new());
    while let Some(f) = todo.pop() {
        if !seen.insert(f.clone()) {
            continue;
        }
        if let Some((dep, feature)) = f.split_once('/') {
            want.insert((dep.trim_end_matches('?').to_string(), feature.to_string()));
        }
        todo.extend(table.get(&f).and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)));
    }
    let deps = doc.get("dependencies").and_then(|d| d.as_table()).cloned().unwrap_or_default();
    for (name, d) in &deps {
        // Kapalı bir isteğe bağlı bağımlılığın istekleri sayılmaz.
        if d.get("optional").and_then(|o| o.as_bool()) == Some(true) && !seen.contains(name) && !seen.contains(&format!("dep:{name}")) {
            continue;
        }
        for f in d.get("features").and_then(|f| f.as_array()).into_iter().flatten().filter_map(|f| f.as_str()) {
            want.insert((name.clone(), f.to_string()));
        }
    }
    let mut out = vec![];
    for (name, feature) in want {
        let pkg = deps.get(&name).and_then(|d| d.get("package")).and_then(|p| p.as_str()).unwrap_or(&name).to_string();
        if crate::vektorsuz::only_in_closed_modules(dir, &name.replace('-', "_")) {
            continue;
        }
        let lib = [pkg.clone(), pkg.replace('-', "_")].into_iter().map(|p| kutuphaneler.join(p)).find(|p| p.join("BUILD.bazel").exists());
        let Some(lib) = lib else { continue };
        let build = read(lib.join("BUILD.bazel")).unwrap_or_default();
        let open = build.lines().find(|l| l.trim_start().starts_with("crate_features")).unwrap_or("");
        let declared = read(lib.join("Cargo.toml")).and_then(|t| t.parse::<toml::Table>().ok()).is_some_and(|t| t.get("features").and_then(|f| f.get(&feature)).is_some());
        // `std` açıkken `alloc`'un kattığı bir şey yok (serde_core'da ayrı ayrı yazılı).
        let covered = feature == "alloc" && open.contains("\"std\"");
        // serde'nin türetmesi Rattle'a gitmez: `turet` onu düz koda açar, açılmayanı uyum denetimi engel sayar.
        let covered = covered || (pkg == "serde" && feature == "derive");
        if declared && !covered && !open.contains(&format!("\"{feature}\"")) {
            out.push(format!("`{pkg}` kütüphanesinin `{feature}` özelliği kutuphaneler'de kapalı"));
        }
    }
    out
}

/// Kaynağın `env!`/`option_env!` ile okuduğu `CARGO_PKG_..` değerleri: cargo bunları kendisi verir, Bazel vermez.
fn cargo_env(root: &Path, dir: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    rust_files_all(&dir.join("src"), &HashSet::new(), &mut files);
    let text: String = files.iter().filter_map(|f| fs::read_to_string(f).ok()).collect();
    let table = |p: &Path| -> toml::Table { fs::read_to_string(p.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default() };
    let (own, workspace) = (table(dir), table(root));
    let field = |k: &str| -> Option<String> {
        let v = own.get("package")?.get(k)?;
        let v = match v.get("workspace") {
            Some(_) => workspace.get("workspace")?.get("package")?.get(k)?,
            None => v,
        };
        match v {
            toml::Value::Array(a) => Some(a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(":")),
            v => v.as_str().map(String::from),
        }
    };
    let version = field("version").unwrap_or_default();
    let part = |n: usize| version.split(['.', '-', '+']).nth(n).map(String::from);
    [
        ("NAME", field("name")),
        ("VERSION", Some(version.clone())),
        ("VERSION_MAJOR", part(0)),
        ("VERSION_MINOR", part(1)),
        ("VERSION_PATCH", part(2)),
        ("AUTHORS", field("authors")),
        ("DESCRIPTION", field("description")),
        ("HOMEPAGE", field("homepage")),
        ("REPOSITORY", field("repository")),
        ("LICENSE", field("license")),
    ]
    .into_iter()
    .map(|(k, v)| (format!("CARGO_PKG_{k}"), v.unwrap_or_default()))
    .filter(|(k, _)| text.contains(&format!("env!(\"{k}\"")))
    .collect()
}

/// Rattle derlemesinin özellik listesi (BUILD'deki `crate_features`): `rattle`, varsayılanlar (ya da `--ozellikler`),
/// Rattle'da bulunmayan isteğe bağlı bağımlılıkları açanlar hariç. Rust'taki sınama da aynı listeyle yapılır.
fn rattle_feature_names(i: &Info, kutuphaneler: &Path) -> Vec<String> {
    let (_, enabled, optional) = default_features(&i.dir);
    let present = |p: &str| kutuphaneler.join(p).join("BUILD.bazel").exists();
    let mut missing: Vec<String> = vec![];
    for e in &i.ext {
        if optional.contains(&e.package) && enabled.contains(&e.package) && !present(&e.package) {
            missing.push(e.key.clone());
        }
    }
    for p in &enabled {
        if !present(p) && !missing.contains(p) {
            missing.push(p.clone());
        }
    }
    let off = features_needing(&i.dir, &missing);
    let mut names = vec!["rattle".to_string()];
    // Yalnız `[features]` tablosundaki adlar: `dep:x` ile açılan isteğe bağlı bağımlılığın örtük özelliği yok
    // (rand'in `getrandom`'ı `sys_rng` ile açılır; `--features getrandom` Cargo'da hata).
    let declared: HashSet<String> = fs::read_to_string(i.dir.join("Cargo.toml"))
        .ok()
        .and_then(|m| m.parse::<toml::Table>().ok())
        .and_then(|d| d.get("features").and_then(|f| f.as_table()).map(|t| t.keys().cloned().collect()))
        .unwrap_or_default();
    names.extend(default_features(&i.dir).0.into_iter().filter(|f| !off.contains(f) && declared.contains(f)));
    names
}
