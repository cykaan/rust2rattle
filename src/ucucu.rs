//! `ptr::read_volatile(&x)`: derleyici hesabı silmesin ya da kısaltmasın diye yapılan okuma (libm'in `force_eval!`'i,
//! siphasher'ın sabit süreli `==`'i). Rattle'da yok; değeri `*x` ile aynıdır, orada düz okunur. Ham adresten okuma
//! (donanım yazmacı) bu değildir, ona dokunulmaz.

use crate::kalici::RUST;
use crate::metinsi::with_helper;
use crate::soyut::{Edit, each_crate};
use std::path::Path;

const HELPER: &str = r#"
// rust2rattle: Rattle'da `read_volatile` yok, aynı değer düz okunur (derleyici okumayı orada kaldırabilir).
#[doc(hidden)]
#[allow(dead_code)]
pub(crate) mod __r2r_oku {
    @RUST
    #[inline(always)]
    pub(crate) fn read_volatile<T: Copy>(at: &T) -> T {
        // SAFETY: geçerli bir ödünçten okunur.
        unsafe { ::core::ptr::read_volatile(at) }
    }
    @RATTLE
    #[inline(always)]
    pub(crate) fn read_volatile<T: Copy>(at: &T) -> T {
        *at
    }
    @RUST
    #[inline(always)]
    pub(crate) fn write_volatile<T: Copy>(at: &mut T, value: T) {
        // SAFETY: geçerli bir `&mut`'a yazılır.
        unsafe { ::core::ptr::write_volatile(at, value) }
    }
    @RATTLE
    #[inline(always)]
    pub(crate) fn write_volatile<T: Copy>(at: &mut T, value: T) {
        *at = value;
    }
}
"#;

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, |b, li, a| with_helper(b, li, a, places, HELPER, "`read_volatile(&x)` Rattle'da düz okuma (süre sabitliği orada garanti değil)"))
}

fn places(text: &str) -> Vec<Edit> {
    let mut out: Vec<Edit> = vec![];
    for (call, borrow) in [("read_volatile(", "&"), ("write_volatile(", "&mut ")] {
        for (at, _) in text.match_indices(call) {
            let arg = text[at + call.len()..].trim_start();
            let head = text[..at].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':'));
            if !arg.starts_with(borrow) || arg.starts_with("&raw") || call.starts_with("read") && arg.starts_with("&mut") || head.trim_end().ends_with("fn") {
                continue;
            }
            let end = at + call.len() - 1;
            out.push((head.len()..end, format!("crate::__r2r_oku::{}", &call[..call.len() - 1])));
            // Blokta başka işlem yoksa `unsafe` da kalkar; yoksa kanıtlı derleme onu ham kod sayardı.
            if let Some(before) = head.trim_end().strip_suffix('{').map(str::trim_end).and_then(|h| h.strip_suffix("unsafe"))
                && let Some(close) = closing(text, end)
                && let Some((rest, _)) = text[close + 1..].split_once('}')
                && !rest.contains(['(', '*', '{'])
            {
                out.push((before.len()..before.len() + "unsafe".len(), String::new()));
            }
        }
    }
    if !out.is_empty() {
        let mut at = 0;
        for l in text.split_inclusive('\n') {
            if l.trim_start().starts_with("use ") && ["::read_volatile;", "::write_volatile;"].iter().any(|e| l.trim_end().ends_with(e)) {
                out.push((at..at, format!("{RUST}\n")));
            }
            at += l.len();
        }
    }
    out.sort_by_key(|e| e.0.start);
    out
}

/// `open`'daki parantezin kapandığı yer.
fn closing(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in text[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(open + i);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duz_okuma() {
        let apply = |t: &str| {
            let mut s = t.to_string();
            for (r, n) in places(t).into_iter().rev() {
                s.replace_range(r, &n);
            }
            s
        };
        assert_eq!(apply("unsafe { core::ptr::read_volatile(&x) == 0 }"), " { crate::__r2r_oku::read_volatile(&x) == 0 }");
        assert_eq!(apply("unsafe { ::core::ptr::read_volatile(&$e) };"), " { crate::__r2r_oku::read_volatile(&$e) };");
        assert_eq!(apply("unsafe { read_volatile(&a) + f(b) }"), "unsafe { crate::__r2r_oku::read_volatile(&a) + f(b) }");
        let raw = "unsafe { ptr::read_volatile(p) }";
        assert_eq!(apply(raw), raw);
    }
}
