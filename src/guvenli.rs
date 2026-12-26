//! Ham işaretçiye gerek duymayan `unsafe` kodun Rattle derlemesindeki güvenli karşılığı. Rattle'ın kanıtı güvenli kodu
//! kendi yapar, `unsafe`'te elle kanıt (proofs/) ister; bu yerler kalkınca crate kanıtlı hedef alır.
//!
//! - `unreachable_unchecked()` → Rattle'da `unreachable!()`: ulaşılırsa tanımsız davranış yerine durur.
//! - Bilinen gövdeler (`KNOWN`): kaynakta metin birebir aynıysa değişir, değilse dokunulmaz. Rust'ta kod olduğu gibi kalır;
//!   tek istisna, komut sayısı değişmeyen `skip_to_escape`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use syn::visit::Visit;

struct Known {
    krate: &'static str,
    /// Boşsa bütün dosyalar.
    file: &'static str,
    what: &'static str,
    /// (eski, yeni) çiftleri: her eskisi geçmeli, geçtiği her yer değişir.
    swaps: &'static [(&'static str, &'static str)],
}

const KNOWN: [Known; 19] = [
    Known {
        krate: "winnow",
        file: "",
        what: "denetimsiz dilim yöntemi Rattle'da kapalı (crate içinde çağıranı yok)",
        swaps: &[
            (" unsafe fn next_slice_unchecked(", " #[cfg(not(feature = \"rattle\"))] unsafe fn next_slice_unchecked("),
            (" unsafe fn peek_slice_unchecked(", " #[cfg(not(feature = \"rattle\"))] unsafe fn peek_slice_unchecked("),
        ],
    },
    Known {
        krate: "winnow",
        file: "src/stream/mod.rs",
        what: "`Bytes` ve `BStr` Rattle'da kapalı: dilimi kendi tipine `transmute` ile çeviriyorlar",
        swaps: &[
            ("mod bstr;", "#[cfg(not(feature = \"rattle\"))]\nmod bstr;"),
            ("mod bytes;", "#[cfg(not(feature = \"rattle\"))]\nmod bytes;"),
            ("pub use bstr::BStr;", "#[cfg(not(feature = \"rattle\"))]\npub use bstr::BStr;"),
            ("pub use bytes::Bytes;", "#[cfg(not(feature = \"rattle\"))]\npub use bytes::Bytes;"),
        ],
    },
    Known {
        krate: "winnow",
        file: "src/ascii/mod.rs",
        what: "`HexUint for u128` Rattle'da kapalı: `u128`'in kendisi kadar kaydırması (`Shl<u128>`) Rattle'da yok",
        swaps: &[("impl HexUint for u128 {", "#[cfg(not(feature = \"rattle\"))]\nimpl HexUint for u128 {")],
    },
    Known {
        krate: "winnow",
        file: "src/lib.rs",
        what: "`Bytes` ve `BStr`'ın dışa açılışı Rattle'da kapalı",
        swaps: &[
            ("pub use stream::BStr;", "#[cfg(not(feature = \"rattle\"))]\npub use stream::BStr;"),
            ("pub use stream::Bytes;", "#[cfg(not(feature = \"rattle\"))]\npub use stream::Bytes;"),
        ],
    },
    Known {
        krate: "zmij",
        file: "src/lib.rs",
        what: "ondalık sayı yazımı Rattle'da ham işaretçisiz (hesap aynı)",
        swaps: &[
            ("        let m = unsafe { *POW10_MINOR.as_ptr().add(((i + 10) % STRIDE) as usize) };", "        let m = POW10_MINOR[((i + 10) % STRIDE) as usize];"),
            ("        let h = unsafe { *POW10_MAJOR.as_ptr().add(((i + 10) / STRIDE) as usize) };", "        let h = POW10_MAJOR[((i + 10) / STRIDE) as usize];"),
            ("((unsafe { *POW10_FIXUPS.as_ptr().add((i >> 5) as usize) } >> (i & 31)) & 1)", "((POW10_FIXUPS[(i >> 5) as usize] >> (i & 31)) & 1)"),
            (
                "    #[inline]\n    unsafe fn get_unchecked(&self, dec_exp: i32) -> uint128 {",
                "    #[cfg(not(feature = \"rattle\"))]\n    #[inline]\n    fn at(&self, dec_exp: i32) -> uint128 {\n        unsafe { self.get_unchecked(dec_exp) }\n    }\n\n    #[cfg(feature = \"rattle\")]\n    #[inline]\n    fn at(&self, dec_exp: i32) -> uint128 {\n        let i = dec_exp + 293;\n        if Self::COMPRESS {\n            return Self::compute(i as u32);\n        }\n        let i = i as usize;\n        if Self::SPLIT_TABLES {\n            uint128 { hi: self.data[Self::NUM_POW10S - i - 1], lo: self.data[Self::NUM_POW10S * 2 - i - 1] }\n        } else {\n            uint128 { hi: self.data[i * 2], lo: self.data[i * 2 + 1] }\n        }\n    }\n\n    #[cfg(not(feature = \"rattle\"))]\n    #[inline]\n    unsafe fn get_unchecked(&self, dec_exp: i32) -> uint128 {",
            ),
            ("unsafe { d.pow10_significands.get_unchecked(-dec_exp - 1) }", "d.pow10_significands.at(-dec_exp - 1)"),
            ("        unsafe { self.get_unchecked(dec_exp) }\n    }\n}", "        self.at(dec_exp)\n    }\n}"),
            ("    unsafe fn get_entry(", "    #[cfg(not(feature = \"rattle\"))]\n    unsafe fn get_entry("),
            ("unsafe fn digits2(", "#[cfg(not(feature = \"rattle\"))]\nunsafe fn digits2("),
            ("unsafe fn write_exp_float_simd_32(", "#[cfg(not(feature = \"rattle\"))]\nunsafe fn write_exp_float_simd_32("),
            ("    unsafe fn write_exp_float_simd(", "    #[cfg(not(feature = \"rattle\"))]\n    unsafe fn write_exp_float_simd("),
            (
                "        *unsafe {\n            d.exp_shifts\n                .data\n                .get_unchecked((bin_exp + i64::from(f64::EXP_OFFSET)) as usize)\n        }\n",
                "        let at = (bin_exp + i64::from(f64::EXP_OFFSET)) as usize;\n        #[cfg(not(feature = \"rattle\"))]\n        {\n            *unsafe { d.exp_shifts.data.get_unchecked(at) }\n        }\n        #[cfg(feature = \"rattle\")]\n        {\n            d.exp_shifts.data[at]\n        }\n",
            ),
            (
                "    #[cfg(not(miri))]\n    #[allow(unused_unsafe)]\n    unsafe {\n        // Force 32-bit",
                "    #[cfg(all(not(miri), not(feature = \"rattle\")))]\n    #[allow(unused_unsafe)]\n    unsafe {\n        // Force 32-bit",
            ),
            (
                "unsafe fn write<Float>(value: Float, mut buffer: *mut u8) -> *mut u8\n",
                "#[cfg(not(feature = \"rattle\"))]\nunsafe fn write<Float>(value: Float, mut buffer: *mut u8) -> *mut u8\n",
            ),
            (
                "    bytes: [MaybeUninit<u8>; BUFFER_SIZE],\n",
                "    #[cfg(not(feature = \"rattle\"))]\n    bytes: [MaybeUninit<u8>; BUFFER_SIZE],\n    #[cfg(feature = \"rattle\")]\n    bytes: [u8; WIDE],\n",
            ),
            (
                "        let bytes = [MaybeUninit::<u8>::uninit(); BUFFER_SIZE];\n",
                "        #[cfg(not(feature = \"rattle\"))]\n        let bytes = [MaybeUninit::<u8>::uninit(); BUFFER_SIZE];\n        #[cfg(feature = \"rattle\")]\n        let bytes = [0; WIDE];\n",
            ),
            (
                "        unsafe {\n            let end = f.write",
                "        #[cfg(feature = \"rattle\")]\n        {\n            let len = f.write_to_zmij_buffer(&mut self.bytes);\n            match str::from_utf8(&self.bytes[..len]) {\n                Ok(text) => text,\n                Err(_) => unreachable!(),\n            }\n        }\n        #[cfg(not(feature = \"rattle\"))]\n        unsafe {\n            let end = f.write",
            ),
            (
                "        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8;",
                "        #[cfg(not(feature = \"rattle\"))]\n        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8;\n        #[cfg(feature = \"rattle\")]\n        fn write_to_zmij_buffer(self, buffer: &mut [u8; crate::WIDE]) -> usize;",
            ),
            (
                "        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8 {",
                "        #[cfg(feature = \"rattle\")]\n        fn write_to_zmij_buffer(self, buffer: &mut [u8; crate::WIDE]) -> usize {\n            crate::write(self, buffer)\n        }\n\n        #[cfg(not(feature = \"rattle\"))]\n        unsafe fn write_to_zmij_buffer(self, buffer: *mut u8) -> *mut u8 {",
            ),
            (
                "/// Safe API for formatting floating point numbers to text.\n",
                concat!(include_str!("guvenli/zmij_yaz.rs"), "/// Safe API for formatting floating point numbers to text.\n"),
            ),
        ],
    },
    Known {
        krate: "serde_json",
        file: "src/ser.rs",
        what: "`format_escaped_str_contents`: Rattle'da parçalar eldeki metinden kesilir, UTF-8 yeniden denetlenmez",
        swaps: &[
            ("    let mut bytes = value.as_bytes();\n", "    let mut bytes = value.as_bytes();\n    #[cfg(feature = \"rattle\")]\n    let mut text = value;\n"),
            (
                "        let string_run = unsafe { str::from_utf8_unchecked(string_run) };\n",
                "        #[cfg(not(feature = \"rattle\"))]\n        let string_run = unsafe { str::from_utf8_unchecked(string_run) };\n        #[cfg(feature = \"rattle\")]\n        let string_run = {\n            let (run, after) = text.split_at(string_run.len());\n            text = &after[1..];\n            run\n        };\n",
            ),
            (
                "    let string_run = unsafe { str::from_utf8_unchecked(bytes) };\n    if",
                "    #[cfg(not(feature = \"rattle\"))]\n    let string_run = unsafe { str::from_utf8_unchecked(bytes) };\n    #[cfg(feature = \"rattle\")]\n    let string_run = text;\n    if",
            ),
        ],
    },
    Known {
        krate: "zmij",
        file: "src/lib.rs",
        what: "32 bitten büyük sabit argümanı alandan çıktı (Rattle'ın kanıtı alanda desteklemiyor), değeri aynı",
        swaps: &[
            ("    threshold: AArch64Mem<1_000_000_000_000_000>,", "    #[cfg(not(feature = \"rattle\"))]\n    threshold: AArch64Mem<1_000_000_000_000_000>,"),
            ("    biased_half: AArch64Mem<{ (1 << 63) + 6 }>,", "    #[cfg(not(feature = \"rattle\"))]\n    biased_half: AArch64Mem<{ (1 << 63) + 6 }>,"),
            ("    threshold: AArch64Mem::new(),", "    #[cfg(not(feature = \"rattle\"))]\n    threshold: AArch64Mem::new(),"),
            ("    biased_half: AArch64Mem::new(),", "    #[cfg(not(feature = \"rattle\"))]\n    biased_half: AArch64Mem::new(),"),
            ("d.biased_half.get()", "biased_half(d)"),
            ("d.threshold.get()", "threshold(d)"),
            (
                "struct AArch64Mem<const VALUE: u64> {",
                "#[cfg(not(feature = \"rattle\"))]\nfn threshold(d: &Data) -> u64 {\n    d.threshold.get()\n}\n#[cfg(not(feature = \"rattle\"))]\nfn biased_half(d: &Data) -> u64 {\n    d.biased_half.get()\n}\n#[cfg(feature = \"rattle\")]\nfn threshold(_: &Data) -> u64 {\n    1_000_000_000_000_000\n}\n#[cfg(feature = \"rattle\")]\nfn biased_half(_: &Data) -> u64 {\n    (1 << 63) + 6\n}\n\n#[cfg(not(feature = \"rattle\"))]\nstruct AArch64Mem<const VALUE: u64> {",
            ),
            ("impl<const VALUE: u64> AArch64Mem<VALUE> {", "#[cfg(not(feature = \"rattle\"))]\nimpl<const VALUE: u64> AArch64Mem<VALUE> {"),
        ],
    },
    Known {
        krate: "toml_writer",
        file: "src/write.rs",
        what: "yazma trait'lerinin sınırı Rattle'da `core::fmt::Write`: `TomlWrite` zaten her `Write` için, ama ikisi birbirine dönüyor",
        swaps: &[(
            "impl<W> TomlWrite for W where W: core::fmt::Write {}",
            "#[cfg(not(feature = \"rattle\"))]\nimpl<W> TomlWrite for W where W: core::fmt::Write {}\n#[cfg(feature = \"rattle\")]\nimpl<W> TomlWrite for W where W: core::fmt::Write + ?Sized {}\n\n#[cfg(not(feature = \"rattle\"))]\npub(crate) use self::TomlWrite as Out;\n#[cfg(feature = \"rattle\")]\npub(crate) use core::fmt::Write as Out;",
        )],
    },
    Known { krate: "toml_writer", file: "src/key.rs", what: "sınır `write::Out`", swaps: &[("W: TomlWrite + ?Sized", "W: crate::write::Out + ?Sized")] },
    Known { krate: "toml_writer", file: "src/value.rs", what: "sınır `write::Out`", swaps: &[("W: TomlWrite + ?Sized", "W: crate::write::Out + ?Sized")] },
    Known { krate: "toml_writer", file: "src/integer.rs", what: "sınır `write::Out`", swaps: &[("W: crate::TomlWrite + ?Sized", "W: crate::write::Out + ?Sized")] },
    Known { krate: "toml_writer", file: "src/string.rs", what: "sınır `write::Out`", swaps: &[("W: crate::TomlWrite + ?Sized", "W: crate::write::Out + ?Sized")] },
    Known {
        krate: "serde_json",
        file: "src/read.rs",
        what: "`Reference` boyutlu tiplerle; metin okuma Rattle'da yer bildirir (tip parametresi `str`/dilim olamaz)",
        swaps: &[
            (
                "pub enum Reference<'b, 'c, T>\nwhere\n    T: ?Sized + 'static,\n{\n    Borrowed(&'b T),\n    Copied(&'c T),\n}",
                "pub enum Reference<B, C> {\n    Borrowed(B),\n    Copied(C),\n}",
            ),
            (
                "impl<'b, 'c, T> Deref for Reference<'b, 'c, T>\nwhere\n    T: ?Sized + 'static,\n{\n    type Target = T;\n\n    fn deref(&self) -> &Self::Target {\n        match *self {\n            Reference::Borrowed(b) => b,\n            Reference::Copied(c) => c,\n        }\n    }\n}",
                "impl<'b, 'c> Reference<&'b str, &'c str> {\n    pub fn as_str(&self) -> &str {\n        match *self {\n            Reference::Borrowed(b) => b,\n            Reference::Copied(c) => c,\n        }\n    }\n}",
            ),
            ("use core::ops::Deref;\n", ""),
            (
                "    fn parse_str_bytes<'s, T, F>(\n        &'s mut self,\n        scratch: &'s mut Vec<u8>,\n        validate: bool,\n        result: F,\n    ) -> Result<Reference<'a, 's, T>>\n",
                "#[cfg(feature = \"rattle\")]\n    /// Where the string is: a range of the input, or `None` if it had escapes and is in the scratch space.\n    fn find_str(&mut self, scratch: &mut Vec<u8>, validate: bool) -> Result<Option<(usize, usize)>> {\n        let mut start = self.index;\n        loop {\n            self.skip_to_escape(validate);\n            if self.index == self.slice.len() {\n                return error(self, ErrorCode::EofWhileParsingString);\n            }\n            match self.slice[self.index] {\n                b'\"' => {\n                    let end = self.index;\n                    self.index += 1;\n                    if scratch.is_empty() {\n                        return Ok(Some((start, end)));\n                    }\n                    scratch.extend_from_slice(&self.slice[start..end]);\n                    return Ok(None);\n                }\n                b'\\\\' => {\n                    scratch.extend_from_slice(&self.slice[start..self.index]);\n                    self.index += 1;\n                    tri!(parse_escape(self, validate, scratch));\n                    start = self.index;\n                }\n                _ => {\n                    self.index += 1;\n                    return error(self, ErrorCode::ControlCharacterWhileParsingString);\n                }\n            }\n        }\n    }\n\n    #[cfg(not(feature = \"rattle\"))]\n    fn parse_str_bytes<'s, T, F>(\n        &'s mut self,\n        scratch: &'s mut Vec<u8>,\n        validate: bool,\n        result: F,\n    ) -> Result<Reference<&'a T, &'s T>>\n",
            ),
            (
                "        self.parse_str_bytes(scratch, true, as_str)\n    }",
                "        #[cfg(not(feature = \"rattle\"))]\n        return self.parse_str_bytes(scratch, true, as_str);\n        #[cfg(feature = \"rattle\")]\n        match tri!(self.find_str(scratch, true)) {\n            Some((start, end)) => as_str(self, &self.slice[start..end]).map(Reference::Borrowed),\n            None => as_str(self, scratch).map(Reference::Copied),\n        }\n    }",
            ),
            (
                "        self.parse_str_bytes(scratch, false, |_, bytes| Ok(bytes))\n    }",
                "        #[cfg(not(feature = \"rattle\"))]\n        return self.parse_str_bytes(scratch, false, |_, bytes| Ok(bytes));\n        #[cfg(feature = \"rattle\")]\n        match tri!(self.find_str(scratch, false)) {\n            Some((start, end)) => Ok(Reference::Borrowed(&self.slice[start..end])),\n            None => Ok(Reference::Copied(scratch)),\n        }\n    }",
            ),
            (
                "        self.delegate.parse_str_bytes(scratch, true, |_, bytes| {",
                "        #[cfg(feature = \"rattle\")]\n        return match tri!(self.delegate.find_str(scratch, true)) {\n            Some((start, end)) => as_str(&self.delegate, &self.delegate.slice[start..end]).map(Reference::Borrowed),\n            None => as_str(&self.delegate, scratch).map(Reference::Copied),\n        };\n        #[cfg(not(feature = \"rattle\"))]\n        self.delegate.parse_str_bytes(scratch, true, |_, bytes| {",
            ),
            ("Reference<'de, 's, str>", "Reference<&'de str, &'s str>"),
            ("Reference<'de, 's, [u8]>", "Reference<&'de [u8], &'s [u8]>"),
            ("Reference<'a, 's, str>", "Reference<&'a str, &'s str>"),
            ("Reference<'a, 's, [u8]>", "Reference<&'a [u8], &'s [u8]>"),
        ],
    },
    Known { krate: "serde_json", file: "src/de.rs", what: "`Reference`'ın metni `as_str` ile", swaps: &[("Unexpected::Str(&s)", "Unexpected::Str(s.as_str())")] },
    Known {
        krate: "serde_json",
        file: "src/error.rs",
        what: "io hatası tek dalda taşınır (koşullu taşımayı Rattle izlemiyor)",
        swaps: &[(
            "        if let ErrorCode::Io(err) = j.err.code {\n            err\n        } else {\n            match j.classify() {\n                Category::Io => unreachable!(),\n                Category::Syntax | Category::Data => io::Error::new(ErrorKind::InvalidData, j),\n                Category::Eof => io::Error::new(ErrorKind::UnexpectedEof, j),\n            }\n        }",
            "        match j.classify() {\n            Category::Io => match j.err.code {\n                ErrorCode::Io(err) => err,\n                _ => unreachable!(),\n            },\n            Category::Syntax | Category::Data => io::Error::new(ErrorKind::InvalidData, j),\n            Category::Eof => io::Error::new(ErrorKind::UnexpectedEof, j),\n        }",
        )],
    },
    Known {
        krate: "serde_json",
        file: "src/value/mod.rs",
        what: "ödünç verilen varsayılan `const` yerine `static`",
        swaps: &[("const DEFAULT: Value = Value::Null;", "static DEFAULT: Value = Value::Null;")],
    },
    Known { krate: "toml_writer", file: "src/string.rs", what: "`newline` trait yoluyla", swaps: &[("writer.newline()", "crate::TomlWrite::newline(writer)")] },
    Known {
        krate: "serde_json",
        file: "src/read.rs",
        what: "`skip_to_escape`: işaretçi farkı yerine parça sırası",
        swaps: &[
            ("for chunk in rest.chunks_exact(STEP) {", "for (at, chunk) in rest.chunks_exact(STEP).enumerate() {"),
            (
                "// SAFETY: chunk is in-bounds for slice\n                self.index = unsafe { chunk.as_ptr().offset_from(self.slice.as_ptr()) } as usize\n                    + masked.trailing_zeros() as usize / 8;",
                "self.index += at * STEP + masked.trailing_zeros() as usize / 8;",
            ),
        ],
    },
    Known {
        krate: "serde_json",
        file: "src/read.rs",
        what: "`push_wtf8_codepoint`: Rattle'da baytlar `push` ile",
        swaps: &[(
            "#[inline]\nfn push_wtf8_codepoint(n: u32, scratch: &mut Vec<u8>) {",
            "#[cfg(feature = \"rattle\")]\n#[inline]\nfn push_wtf8_codepoint(n: u32, scratch: &mut Vec<u8>) {\n    let last = (n & 0b0011_1111) as u8 | 0b1000_0000;\n    let next = |shift: u32| ((n >> shift) & 0b0011_1111) as u8 | 0b1000_0000;\n    match n {\n        0..=0x7F => scratch.push(n as u8),\n        0x80..=0x7FF => {\n            scratch.push((n >> 6) as u8 | 0b1100_0000);\n            scratch.push(last);\n        }\n        0x800..=0xFFFF => {\n            scratch.push((n >> 12) as u8 | 0b1110_0000);\n            scratch.push(next(6));\n            scratch.push(last);\n        }\n        0x1_0000..=0x10_FFFF => {\n            scratch.push((n >> 18) as u8 | 0b1111_0000);\n            scratch.push(next(12));\n            scratch.push(next(6));\n            scratch.push(last);\n        }\n        0x11_0000.. => unreachable!(),\n    }\n}\n\n#[cfg(not(feature = \"rattle\"))]\n#[inline]\nfn push_wtf8_codepoint(n: u32, scratch: &mut Vec<u8>) {",
        )],
    },
];

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    crate::find_crates(root, &mut crates);
    let dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        crate::rust_files(&c.dir.join("src"), &dirs, &mut files);
        let mut touched = false;
        for f in files.iter().filter(|f| !crate::is_shell(&f.display().to_string())) {
            let Ok(old) = fs::read_to_string(f) else { continue };
            let (mut new, n) = unreachable(&old);
            let name = f.strip_prefix(&c.dir).unwrap_or(f);
            let mut notes = vec![];
            if n > 0 {
                notes.push(format!("{n} `unreachable_unchecked` Rattle'da denetimli"));
            }
            for k in KNOWN.iter().filter(|k| k.krate == c.name && (k.file.is_empty() || name == Path::new(k.file))) {
                if k.swaps.iter().all(|(a, _)| new.contains(a)) {
                    for (a, b) in k.swaps {
                        new = new.replace(a, b);
                    }
                    notes.push(k.what.to_string());
                }
            }
            if new != old && fs::write(f, new).is_ok() {
                touched = true;
                out.extend(notes.into_iter().map(|t| format!("{} {}: {t}", c.name, name.display())));
            }
        }
        if touched {
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
        }
    }
    out
}

fn unreachable(text: &str) -> (String, usize) {
    let (mut new, mut n) = (text.to_string(), 0);
    for p in ["core::hint::", "std::hint::", "hint::", ""] {
        let from = format!("unsafe {{ {p}unreachable_unchecked() }}");
        let to = format!("{{ #[cfg(not(feature = \"rattle\"))] {{ unsafe {{ {p}unreachable_unchecked () }} }} #[cfg(feature = \"rattle\")] {{ unreachable!() }} }}");
        n += new.matches(&from).count();
        new = new.replace(&from, &to);
    }
    (new, n)
}

/// Kendisi `unsafe` istemeyen argüman: yol, alan, başvuru, dilim. `*x` ve çağrı içerenler sayılmaz.
fn plain(e: &syn::Expr) -> bool {
    match e {
        syn::Expr::Path(_) | syn::Expr::Lit(_) => true,
        syn::Expr::Field(f) => plain(&f.base),
        syn::Expr::Reference(r) => plain(&r.expr),
        syn::Expr::Index(i) => plain(&i.expr) && plain(&i.index),
        syn::Expr::Range(r) => r.start.iter().chain(&r.end).all(|e| plain(e)),
        _ => false,
    }
}

/// `#[cfg(..)]` Rattle derlemesinde kesin kapalı mı.
fn off(attrs: &[syn::Attribute], on: &[String]) -> bool {
    attrs.iter().filter(|a| a.path().is_ident("cfg")).any(|a| a.parse_args::<syn::Meta>().is_ok_and(|m| crate::cfg_value(&m, on) == Some(false)))
}

/// `unsafe { { #[cfg(not(kanıt))] { oku(p, n) } #[cfg(kanıt)] { oku(p) } } }`: açık yazımı yalnız bir ad ya da düz işlev çağrısı olan
/// blok (`cyuz.rs`). Çağrılan `unsafe` işlev kendi yerinde ayrıca denetlenir.
fn switched(b: &syn::Block, on: &[String]) -> bool {
    fn open<'a>(b: &'a syn::Block, on: &[String], seen: &mut bool) -> Option<&'a syn::Expr> {
        let mut left = b.stmts.iter().filter(|s| {
            let closed = matches!(s, syn::Stmt::Expr(syn::Expr::Block(x), _) if off(&x.attrs, on));
            *seen |= closed;
            !closed
        });
        let (Some(syn::Stmt::Expr(e, None)), None) = (left.next(), left.next()) else { return None };
        if let syn::Expr::Block(x) = e { open(&x.block, on, seen) } else { Some(e) }
    }
    let mut seen = false;
    let empty = |e: &syn::Expr| matches!(e, syn::Expr::Reference(r) if matches!(&*r.expr, syn::Expr::Array(a) if a.elems.is_empty()));
    let ok = match open(b, on, &mut seen) {
        Some(syn::Expr::Path(_)) => true,
        Some(syn::Expr::Call(c)) => matches!(&*c.func, syn::Expr::Path(p) if p.path.get_ident().is_some()) && c.args.iter().all(|a| plain(a) || empty(a)),
        _ => false,
    };
    ok && seen
}

/// `on`: Rattle derlemesinde açık özellikler. Crate'in o derlemeye giren dosyalarında elle kanıt isteyen `unsafe` var mı.
pub(crate) fn crate_needs_proof(files: &[PathBuf], on: &[String]) -> bool {
    let texts: Vec<(&PathBuf, String)> = files.iter().filter_map(|f| Some((f, fs::read_to_string(f).ok()?))).collect();
    // Kapalı `mod x;`'in dosyası ya da klasörü (zmij'in x86 komutları).
    let mut closed: Vec<PathBuf> = vec![];
    for (f, t) in &texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let dir = f.parent().unwrap_or(Path::new("."));
        let stem = f.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let base = if matches!(stem, "lib" | "main" | "mod") { dir.to_path_buf() } else { dir.join(stem) };
        for i in &ast.items {
            if let syn::Item::Mod(m) = i
                && m.content.is_none()
                && off(&m.attrs, on)
                && !m.attrs.iter().any(|a| a.path().is_ident("path"))
            {
                closed.push(base.join(format!("{}.rs", m.ident)));
                closed.push(base.join(m.ident.to_string()));
            }
        }
    }
    texts.iter().any(|(f, t)| !closed.iter().any(|c| *f == c || f.starts_with(c)) && needs_proof(t, on))
}

/// Rattle derlemesinde açık kalan ve elle kanıt isteyen `unsafe` var mı. `cfg` ile Rattle'da kapalı kod ve yalnız
/// denetimli UTF-8 yardımcısını çağıran blok sayılmaz.
fn needs_proof(text: &str, on: &[String]) -> bool {
    struct V<'o>(bool, &'o [String], bool);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_item(&mut self, i: &'a syn::Item) {
            let attrs = match i {
                syn::Item::Fn(x) => &x.attrs,
                syn::Item::Impl(x) => &x.attrs,
                syn::Item::Mod(x) => &x.attrs,
                syn::Item::Trait(x) => &x.attrs,
                syn::Item::Macro(x) => &x.attrs,
                syn::Item::Const(x) => &x.attrs,
                syn::Item::Static(x) => &x.attrs,
                _ => return syn::visit::visit_item(self, i),
            };
            if !off(attrs, self.1) {
                syn::visit::visit_item(self, i);
            }
        }
        fn visit_impl_item_fn(&mut self, i: &'a syn::ImplItemFn) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_impl_item_fn(self, i);
            }
        }
        fn visit_trait_item_fn(&mut self, i: &'a syn::TraitItemFn) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_trait_item_fn(self, i);
            }
        }
        fn visit_local(&mut self, i: &'a syn::Local) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_local(self, i);
            }
        }
        fn visit_field_value(&mut self, i: &'a syn::FieldValue) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_field_value(self, i);
            }
        }
        fn visit_stmt_macro(&mut self, i: &'a syn::StmtMacro) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_stmt_macro(self, i);
            }
        }
        fn visit_expr_block(&mut self, i: &'a syn::ExprBlock) {
            if !off(&i.attrs, self.1) {
                syn::visit::visit_expr_block(self, i);
            }
        }
        fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
            self.0 |= i.unsafety.is_some();
            syn::visit::visit_item_impl(self, i);
        }
        fn visit_signature(&mut self, s: &'a syn::Signature) {
            // C'ye açılan ve ham adresi kanıtlı hedefte dilime dönen işlev (`cyuz.rs`): `unsafe` yalnız adında kaldı.
            let edge = s.inputs.iter().any(|a| matches!(a, syn::FnArg::Typed(a) if off(&a.attrs, self.1)));
            self.0 |= s.unsafety.is_some() && !edge && !(s.abi.is_some() && self.2);
            syn::visit::visit_signature(self, s);
        }
        fn visit_expr_unsafe(&mut self, e: &'a syn::ExprUnsafe) {
            if off(&e.attrs, self.1) {
                return;
            }
            let checked = match e.block.stmts.as_slice() {
                [syn::Stmt::Expr(syn::Expr::Call(c), None)] => {
                    matches!(&*c.func, syn::Expr::Path(p) if p.path.segments.iter().any(|s| s.ident == crate::ayikla::MOD)) && c.args.iter().all(plain)
                }
                _ => false,
            } || switched(&e.block, self.1);
            self.0 |= !checked;
            syn::visit::visit_expr_unsafe(self, e);
        }
        fn visit_macro(&mut self, m: &'a syn::Macro) {
            // `assert!(unsafe { .. })`: değerleri virgülle ayrılan makronun içi de okunur.
            if let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
                args.iter().for_each(|e| self.visit_expr(e));
                return;
            }
            // Öbür makrolar çözümlenmez: `unsafe` geçiyorsa sayılır.
            fn has(ts: proc_macro2::TokenStream) -> bool {
                // `$unsafe:tt` makronun değişkeninin adıdır (anyhow'un `ensure!`'i).
                let mut named = false;
                ts.into_iter().any(|t| {
                    let after = std::mem::replace(&mut named, matches!(&t, proc_macro2::TokenTree::Punct(p) if p.as_char() == '$'));
                    match t {
                        proc_macro2::TokenTree::Ident(i) => i == "unsafe" && !after,
                        proc_macro2::TokenTree::Group(g) => has(g.stream()),
                        _ => false,
                    }
                })
            }
            // `macro_rules!`'da `=>`'nin solu yalnız aranan yazıdır; kod sağındadır.
            let code: proc_macro2::TokenStream = if m.path.is_ident("macro_rules") {
                let all: Vec<_> = m.tokens.clone().into_iter().collect();
                let left = |i: usize| matches!(all.get(i + 1), Some(proc_macro2::TokenTree::Punct(p)) if p.as_char() == '=');
                all.iter().enumerate().filter(|(i, _)| !left(*i)).map(|(_, t)| t.clone()).collect()
            } else {
                m.tokens.clone()
            };
            self.0 |= has(code);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return text.contains("unsafe") };
    // `#![cfg(..)]` ile kapalı dosya.
    if off(&ast.attrs, on) {
        return false;
    }
    let mut v = V(false, on, text.contains(crate::soyut::PROOF_FEATURE));
    v.visit_file(&ast);
    v.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchecked_becomes_checked_only_in_rattle() {
        let (t, n) = unreachable("fn f(x: u8) -> u8 { match x { 0 => 1, _ => unsafe { hint::unreachable_unchecked() }, } }");
        assert_eq!(n, 1);
        assert!(syn::parse_file(&t).is_ok(), "{t}");
        assert!(!needs_proof(&t, &[]), "{t}");
    }

    #[test]
    fn what_still_needs_a_proof() {
        assert!(needs_proof("fn f(p: *const u8) -> u8 { unsafe { *p } }", &[]));
        assert!(needs_proof("unsafe impl Send for A {}", &[]));
        let gated = "fn f() { #[cfg(feature = \"unsafe\")] unsafe { x() } }";
        assert!(!needs_proof(gated, &[]) && needs_proof(gated, &["unsafe".to_string()]));
        assert!(needs_proof("macro_rules! m { () => { unsafe { x() } } }", &[]));
        assert!(!needs_proof("macro_rules! m { (unsafe $b:block) => { m!($b) }; (x) => {} }", &[]));
        assert!(needs_proof("macro_rules! m { (a) => { b() }; (unsafe $b:block) => { unsafe $b } }", &[]));
        assert!(!needs_proof("macro_rules! m { ($unsafe:tt $b:block) => { m!($unsafe $b) } }", &[]));
        assert!(!needs_proof("#[cfg(not(feature = \"rattle\"))] unsafe fn f() {} fn g() {}", &[]));
        assert!(needs_proof("#[cfg(feature = \"rattle\")] unsafe fn f() {}", &[]));
        assert!(!needs_proof("fn f(b: &[u8]) -> &str { unsafe { crate::__r2r_utf8::str_(b) } }", &[]));
        assert!(needs_proof("fn f(b: *const [u8]) -> &str { unsafe { crate::__r2r_utf8::str_(&*b); } }", &[]));
        // Argümanı da `unsafe` isteyen çağrı güvenli sayılmaz.
        assert!(needs_proof("fn f(b: *const [u8]) -> &str { unsafe { crate::__r2r_utf8::str_(&*b) } }", &[]));
        assert!(!needs_proof("// unsafe {\nfn f() {}", &[]));
    }

    /// sculta-wasm: ham adres kanıtlı hedefte dilim; kalan `unsafe` yalnız ad. Aynı dosyada gerçek ham erişim varsa sayılır.
    #[test]
    fn switched_edges() {
        let on = ["rattle".to_string(), "r2r_kanit".to_string()];
        let t = r#"
unsafe fn read(#[cfg(not(feature = "r2r_kanit"))] p: *const u8, #[cfg(not(feature = "r2r_kanit"))] n: usize, #[cfg(feature = "r2r_kanit")] p: &[u8]) -> &[u8] {
    unsafe { { #[cfg(not(feature = "r2r_kanit"))] { std::slice::from_raw_parts(p, n) } #[cfg(feature = "r2r_kanit")] { p } } }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn put(p: *mut u8) { #[cfg(not(feature = "r2r_kanit"))] { unsafe { drop(Vec::from_raw_parts(p, 0, 1)) } } #[cfg(feature = "r2r_kanit")] { forget(p) } }
"#;
        assert!(!needs_proof(t, &on));
        assert!(needs_proof(t, &on[..1]));
        assert!(needs_proof(&format!("{t}\nfn g(p: *const u8) -> u8 {{ unsafe {{ *p }} }}"), &on));
    }
}
