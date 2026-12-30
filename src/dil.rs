//! Ekrana basılanın dili. Mesajlar kodda Türkçe durur; `dil_en.tsv` her birinin İngilizcesini verir.
//! Varsayılan İngilizce; `--tr` ya da `RUST2RATTLE_LANG=tr` ile Türkçe.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static TURKISH: AtomicBool = AtomicBool::new(false);

const TABLE: &str = include_str!("dil_en.tsv");

/// Bir satır basar, seçilen dilde.
macro_rules! say {
    ($($t:tt)*) => { println!("{}", crate::dil::out(&format!($($t)*))) };
}

/// Hata akışına bir satır basar, seçilen dilde.
macro_rules! esay {
    ($($t:tt)*) => { eprintln!("{}", crate::dil::out(&format!($($t)*))) };
}

/// Argümanlardan dil seçimini alır.
pub(crate) fn choose(args: &mut Vec<String>) {
    let mut turkish = std::env::var("RUST2RATTLE_LANG").is_ok_and(|v| v.starts_with("tr"));
    args.retain(|a| {
        let is_choice = a == "--tr" || a == "--en";
        if is_choice {
            turkish = a == "--tr";
        }
        !is_choice
    });
    TURKISH.store(turkish, Ordering::Relaxed);
}

struct Entry {
    parts: Vec<&'static str>,
    english: &'static str,
    letters: usize,
}

fn entries() -> &'static [Entry] {
    static ALL: OnceLock<Vec<Entry>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<Entry> = TABLE
            .lines()
            .filter(|l| !l.starts_with("# Türkçe kalıp"))
            .filter_map(|l| l.split_once('\t'))
            .map(|(turkish, english)| {
                let parts: Vec<&str> = turkish.split("{}").collect();
                Entry { letters: parts.iter().map(|p| p.len()).sum(), parts, english }
            })
            .collect();
        // En çok harfi tutan kalıp önce denenir.
        all.sort_by_key(|e| std::cmp::Reverse(e.letters));
        all
    })
}

/// Metnin kalıba uyuşu: değişen yerlerin karşılığı.
fn holes<'t>(parts: &[&str], text: &'t str) -> Option<Vec<&'t str>> {
    fn rest<'t>(parts: &[&str], text: &'t str, out: &mut Vec<&'t str>) -> bool {
        let [part, more @ ..] = parts else { return text.is_empty() };
        if more.is_empty() {
            let fits = text.ends_with(part);
            if fits {
                out.push(&text[..text.len() - part.len()]);
            }
            return fits;
        }
        for (at, _) in text.match_indices(part) {
            out.push(&text[..at]);
            if rest(more, &text[at + part.len()..], out) {
                return true;
            }
            out.pop();
        }
        false
    }
    let text = text.strip_prefix(parts[0])?;
    let mut out = Vec::new();
    rest(&parts[1..], text, &mut out).then_some(out)
}

fn fill(english: &str, holes: &[String]) -> String {
    let (mut out, mut left, mut next) = (String::new(), english, 0);
    while let Some(open) = left.find('{') {
        let Some(close) = left[open..].find('}').map(|c| open + c) else { break };
        let at = match &left[open + 1..close] {
            "" => {
                next += 1;
                Some(next - 1)
            }
            n => n.parse::<usize>().ok().map(|n| n - 1),
        };
        out += &left[..open];
        match at.and_then(|i| holes.get(i)) {
            Some(h) => out += h,
            None => out += &left[open..=close],
        }
        left = &left[close + 1..];
    }
    out + left
}

/// Kısa bir kalıp cümlenin ortasından tutmasın: baştaki değişen yer boşluk içeremez.
const SHORT: usize = 16;

fn phrase(text: &str) -> Option<String> {
    for e in entries() {
        if e.letters <= text.len()
            && let Some(found) = holes(&e.parts, text)
            && !(e.letters < SHORT && e.parts[0].is_empty() && found[0].contains(' '))
        {
            // Değişen yer de bir mesaj olabilir; metnin tamamı olamaz.
            let found: Vec<String> = found.iter().map(|h| if h.len() < text.len() { piece(h) } else { h.to_string() }).collect();
            return Some(fill(e.english, &found));
        }
    }
    None
}

fn piece(text: &str) -> String {
    if text.len() < 3 {
        return text.to_string();
    }
    if let Some(t) = phrase(text) {
        return t;
    }
    // `3 <yapılan>`: kaç yerde.
    if let Some((count, done)) = text.split_once(' ')
        && count.bytes().all(|b| b.is_ascii_digit())
        && let Some(done) = phrase(done)
    {
        return format!("{done} ({count} places)");
    }
    for joint in ["; ", " — ", ": ", ", "] {
        if let Some((left, right)) = text.split_once(joint) {
            let new = format!("{}{joint}{}", piece(left), piece(right));
            if new != text {
                return new;
            }
        }
    }
    text.to_string()
}

fn english(text: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| match line.strip_prefix("- ") {
            Some(item) => format!("- {}", piece(item)),
            None => phrase(line).unwrap_or_else(|| piece(line)),
        })
        .collect();
    lines.join("\n")
}

/// Metnin seçilen dildeki hâli.
pub(crate) fn out(text: &str) -> String {
    if TURKISH.load(Ordering::Relaxed) { text.to_string() } else { english(text) }
}

pub(crate) const HELP: &str = "\
rust2rattle: take a Rust crate to Rattle, Anthropic's Rust-like language with proofs.

Usage: rust2rattle <command> [options] <crate or project folder>

Look, without changing anything:
  rust2rattle <folder>            which functions can move as they are
  check  --rattle <checkout>      what Rattle will reject, and what to look at twice

Port. These edit the folder in place, so commit first:
  port   --rattle <checkout>      every step below, then the Bazel files Rattle builds with
      --auto                      --partial and --deps, and --no-shell if a bridge doesn't compile
      --partial                   switch off what Rattle rejects, and list it
      --no-shell                  leave code that calls other crates in place, and switch it off
      --deps                      port the libraries it uses that nobody has ported yet
      --features a,b              build with these features
      --no-default-features       build without the default ones
      --without-serde             leave the serde feature out
      --serde <folder>            the serde without proof cycles (rattle-tr/kutuphaneler)
      --closed-when-proved a,b    features to leave out of the proved build
      --no-thin                   skip `thin`, which needs rust-analyzer
  expand                          write out thiserror, serde and clap derives
  pin                             run the build script once and fix its answer
  cast   [--target <triple>]      write the type into `as *const _`
  shell  [--rattle <checkout>]    move code that calls other crates to *_kabuk.rs files
  thin   [--target <triple>]      take pure code back out of those files
  bridge <shell.rs>               write the Rattle side of a shell file
  close                           switch off what stands at each `file:line why` on its input

Options for every command:
  --ported a,b                    count these libraries as ported
  --tr                            reports in Turkish (or RUST2RATTLE_LANG=tr)
  -h, --help    -V, --version

A Rattle checkout is a clone of github.com/cykaan/rattle-tr or github.com/anthropics/rattle.
RATTLE_DIR can name it instead of --rattle.
";

pub(crate) const HELP_TR: &str = "\
rust2rattle: bir Rust crate'ini Rattle'a, Anthropic'in kanıt denetleyen Rust benzeri diline taşır.

Kullanım: rust2rattle <komut> [seçenekler] <crate ya da proje klasörü>

Yalnız bakar:
  rust2rattle <klasör>            hangi fonksiyonlar olduğu gibi taşınır
  check  --rattle <depo>          Rattle'ın reddedeceği yerler (uyum)

Taşır. Klasörü yerinde değiştirir, önce commit'leyin:
  port   --rattle <depo>          aşağıdakilerin hepsi, sonra Bazel dosyaları
      --auto                      --kismi ve --eksikler; köprü kurulamazsa --kabuksuz
      --kismi                     Rattle'ın reddettiğini kapatır ve listeler
      --kabuksuz                  dışa dokunan kodu taşımaz, yerinde kapatır
      --eksikler                  kayıtta olmayan kütüphanelerini de çevirir
      --ozellikler a,b            bu özelliklerle
      --varsayilansiz             varsayılan özellikler olmadan
      --serdesiz                  serde özelliği olmadan
      --serde <klasör>            döngüsü kesilmiş serde (rattle-tr/kutuphaneler)
      --kanitta-kapali a,b        kanıtlı hedefte kapalı özellikler
      --no-thin                   inceltmeyi atlar (rust-analyzer ister)
  expand (ac)                     thiserror, serde ve clap türetmelerini açar
  pin (betik)                     derleme betiğini bir kez çalıştırıp sabitler
  cast (tipyaz)  [--hedef ..]     `as *const _` dönüşümlerine tipi yazar
  shell (kabukla) [--rattle ..]   dışa dokunan kodu *_kabuk.rs dosyalarına taşır
  thin (incelt)  [--hedef ..]     saf kodu oradan geri alır
  bridge (kopru) <kabuk.rs>       kabuğun Rattle tarafını yazar
  close                           girdideki her `dosya:satır neden` yerindeki öğeyi kapatır

Her komutta:
  --var a,b                       bu kütüphaneler taşınmış sayılır
  --tr                            Türkçe (ya da RUST2RATTLE_LANG=tr)
  -h, --help    -V, --version
";

pub(crate) fn help() -> &'static str {
    if TURKISH.load(Ordering::Relaxed) { HELP_TR } else { HELP }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proc_macro2::{TokenStream, TokenTree};

    #[test]
    fn a_line_and_the_messages_in_it() {
        for (turkish, wanted) in [
            ("| **Toplam** | **3** | **2** | **0** | **1** |", "| **Total** | **3** | **2** | **0** | **1** |"),
            ("- `a`: derleme betiği yerel kütüphane bağlıyor, sabitlenmedi", "- `a`: the build script links a native library, so it isn't pinned"),
            ("- a.rs:3 — `derive(X)`: prosedürel makro, Rattle'da yok", "- a.rs:3 — `derive(X)`: a procedural macro, which Rattle lacks"),
            ("1 crate'ten 0'i Rattle'a giriyor.", "0 of 1 crates enter Rattle."),
            ("- num_traits: 2 genel impl'e üst trait'i sınır olarak yazıldı", "- num_traits: a generic impl has the supertrait written as a bound (2 places)"),
            ("bazel build //x", "bazel build //x"),
        ] {
            assert_eq!(english(turkish), wanted);
        }
    }

    /// Mesaj olmayan metin: üretilen kod, kod içindeki açıklama.
    fn is_code(line: &str) -> bool {
        // BUILD.bazel'in açıklamaları.
        let build = ["Varsayım yok.", "Rust'ta kalan kapılar", " ve testleri çalışır", "programın Rust hâlinden", "burada bağlı değildir", "gerçek kabuk ve", "köprülü bir crate"];
        if line.trim_start().starts_with("# ") || build.iter().any(|b| line.starts_with(b)) {
            return true;
        }
        if line.contains("//!") || line.contains("bkz. rust2rattle") || line.chars().count() <= 5 {
            return true;
        }
        ["//", "#[", "{{", "fn ", "impl<", "impl ", "panic!", "expect(", "rust2rattle port üretti", "# rust2rattle: `r2r_rustc`"].iter().any(|c| line.contains(c))
            && !line.contains("Rattle'da")
            || line.trim_start().starts_with("//")
            || line.trim_start().starts_with("#[")
            || line.contains("// ")
            || line.contains("{{")
    }

    fn texts(tokens: TokenStream, out: &mut Vec<String>) {
        for t in tokens {
            match t {
                TokenTree::Group(g) => {
                    // Belge yorumu (`#[doc = ".."]`) basılmaz.
                    if !g.stream().into_iter().next().is_some_and(|t| t.to_string() == "doc") {
                        texts(g.stream(), out);
                    }
                }
                TokenTree::Literal(l) => {
                    if !l.to_string().starts_with('r')
                        && let Ok(s) = syn::parse_str::<syn::LitStr>(&l.to_string())
                    {
                        out.push(s.value());
                    }
                }
                _ => {}
            }
        }
    }

    /// Yeni bir mesaj yazıldıysa İngilizcesi `dil_en.tsv`'ye eklenir.
    #[test]
    fn every_message_has_english() {
        let turkish = |s: &str| s.chars().any(|c| "çğıöşüÇĞİÖŞÜ".contains(c));
        let mut missing = Vec::new();
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with(".rs") || name == "dil.rs" {
                continue;
            }
            let file = syn::parse_file(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let mut found = Vec::new();
            for item in file.items {
                if !matches!(&item, syn::Item::Mod(m) if m.ident == "tests") {
                    texts(quote::ToTokens::to_token_stream(&item), &mut found);
                }
            }
            for literal in found.iter().filter(|l| turkish(l) && !is_code(l)) {
                for line in literal.split('\n').filter(|l| turkish(l)) {
                    // `{n}` ve `{:?}` de tabloda `{}` diye durur.
                    let mut plain = String::new();
                    let mut rest = line.trim_end();
                    while let Some((before, after)) = rest.split_once('{') {
                        plain += before;
                        match after.split_once('}') {
                            Some((inside, more)) if inside.chars().all(|c| c.is_alphanumeric() || "_:?".contains(c)) => {
                                plain += "{}";
                                rest = more;
                            }
                            _ => {
                                plain.push('{');
                                rest = after;
                            }
                        }
                    }
                    plain += rest;
                    let bare = plain.strip_prefix("- ").unwrap_or(&plain);
                    if english(bare) == bare {
                        missing.push(format!("{name}: {plain}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "dil_en.tsv'de yok:\n{}", missing.join("\n"));
    }
}
