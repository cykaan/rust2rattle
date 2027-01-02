# Results

106 published crates have a proved build in [rattle-tr/kutuphaneler](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler). **Proved** means that Rattle's
checker accepted a proof that the crate has no undefined behaviour, as long as its callers are safe code. It says nothing
about panics or right answers, and nobody outside this project has reviewed the ports.

The proved build isn't always the code on crates.io. Rattle lacks some of Rust, and raw pointers need proofs written by
hand, so many crates have parts switched off or replaced there. `cargo build` without the `rattle` feature doesn't see
those parts. This page sorts the crates by how much of `src/` changed:

| | Crates |
| --- | ---: |
| [The published code](#the-published-code): no line of code added | 15 |
| [Small edits](#small-edits): up to 2% of the lines added or gone | 31 |
| [Parts replaced](#parts-replaced): more than that, or most of the crate is off | 60 |

*Lines* are lines of code in the published `src/`, tests included. *Added* and *gone* count the lines that only one side
has, so an edited line counts in both. *`cfg` lines* are attributes, which mostly switch code off. `scripts/results.py`
makes these tables; each folder's `BENIOKU.md` (Turkish) says which tests ran. `scripts/prove.sh <crate>` runs a proof.

On 31 December 2026, 90 of the 105 crates were proved in one run with the compiler that `prove.sh` downloads, half of them in 30 seconds
or less, on a machine with 8 GB of memory. The other 15 need `serde_core` or `typenum`, which don't fit there: block-buffer,
crypto-common, digest, hybrid-array, idna, serde, serde_core, serde_json, serde_spanned, sha2, smallvec, toml,
toml_datetime, typenum and url. Those were proved earlier on bigger machines, some with older versions of the fork.

## The published code

| Crate | Version | Lines | Added | Gone | `cfg` lines | What differs in the proved build |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| [adler2](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/adler2) | 2.0.1 | 147 | 0 | 0 | 0 |  |
| [anstyle-query](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/anstyle-query) | 1.1.6 | 85 | 0 | 0 | 0 |  |
| [bitflags](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/bitflags) | 2.13.2 | 2,814 | 0 | 13 | 0 |  |
| [cfg-if](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/cfg-if) | 1.0.5 | 87 | 0 | 0 | 0 |  |
| [clap](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/clap) | 4.6.10 | 119 | 0 | 0 | 0 |  |
| [colorchoice](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/colorchoice) | 1.0.6 | 58 | 0 | 0 | 0 |  |
| [idna_adapter](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/idna_adapter) | 1.1.0 | 94 | 0 | 0 | 0 |  |
| [is_terminal_polyfill](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/is_terminal_polyfill) | 1.70.2 | 18 | 0 | 0 | 0 |  |
| [nanomp3](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/nanomp3) | 0.2.0 | 1,053 | 0 | 0 | 0 |  |
| [png](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/png) | 0.18.1 | 6,924 | 0 | 0 | 3 |  |
| [regex-syntax](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/regex-syntax) | 0.8.12 | 41,212 | 0 | 0 | 0 |  |
| [rustc-hash](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/rustc-hash) | 2.1.5 | 282 | 0 | 0 | 0 |  |
| [strsim](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/strsim) | 0.11.1 | 645 | 0 | 0 | 0 |  |
| [sys-locale](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/sys-locale) | 0.3.2 | 390 | 0 | 0 | 0 |  |
| [tower-service](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/tower-service) | 0.3.3 | 32 | 0 | 0 | 0 |  |

## Small edits

| Crate | Version | Lines | Added | Gone | `cfg` lines | What differs in the proved build |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| [aho-corasick](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/aho-corasick) | 1.1.5 | 8,190 | 108 | 50 | 118 | SIMD search is off under `rattle`, and the proved build leaves out internal code it never calls |
| [anstream](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/anstream) | 1.0.1 | 1,218 | 22 | 5 | 37 | can't write to a `dyn Write` under `rattle` |
| [anstyle](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/anstyle) | 1.0.15 | 688 | 8 | 1 | 6 |  |
| [anstyle-parse](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/anstyle-parse) | 1.0.1 | 703 | 12 | 5 | 5 |  |
| [base64](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/base64) | 0.23.1 | 4,457 | 21 | 21 | 14 | the SIMD feature is off |
| [clap_builder](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/clap_builder) | 4.6.10 | 11,262 | 211 | 52 | 78 | `AsRef<Path>` for `Str` and `OsStr` is off |
| [clap_lex](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/clap_lex) | 1.1.2 | 232 | 3 | 0 | 6 |  |
| [crc32fast](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/crc32fast) | 1.5.6 | 1,351 | 12 | 18 | 47 |  |
| [crypto-common](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/crypto-common) | 0.2.2 | 431 | 6 | 6 | 0 | aliases are written out |
| [digest](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/digest) | 0.11.3 | 1,426 | 4 | 2 | 6 |  |
| [earcutr](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/earcutr) | 0.5.0 | 1,416 | 2 | 1 | 0 |  |
| [fdeflate](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/fdeflate) | 0.3.7 | 1,452 | 9 | 3 | 15 |  |
| [flate2](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/flate2) | 1.1.11 | 3,644 | 36 | 4 | 17 | fills spare room with zeros first, so it is slower |
| [heck](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/heck) | 0.5.0 | 379 | 4 | 4 | 0 |  |
| [itertools](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/itertools) | 0.16.0 | 6,371 | 91 | 22 | 118 | `take_while_ref`, `set_from`, `EitherOrBoth::insert_left`, `insert_right` and their four callers are off |
| [jpeg-decoder](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/jpeg-decoder) | 0.3.2 | 3,293 | 17 | 17 | 25 | runs without `rayon` |
| [log](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/log) | 0.4.35 | 2,269 | 36 | 6 | 23 | its `std` feature is on |
| [nanomp3-core](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/nanomp3-core) | 0.2.0 | 5,337 | 3 | 1 | 5 |  |
| [num-traits](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/num-traits) | 0.2.19 | 2,736 | 14 | 3 | 10 | `ConstZero` and `ConstOne` for `Wrapping<T>` are off |
| [proc-macro2](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/proc-macro2) | 1.0.107 | 2,970 | 3 | 0 | 2 |  |
| [quick-xml](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/quick-xml) | 0.42.0 | 15,615 | 34 | 0 | 60 | no `serde` feature |
| [quote](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/quote) | 1.0.47 | 1,008 | 9 | 0 | 8 |  |
| [regex-automata](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/regex-automata) | 0.4.19 | 20,604 | 198 | 49 | 163 | DFAs built ahead of time are off; `meta::Regex` uses them only for speed |
| [regex-lite](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/regex-lite) | 0.1.9 | 3,475 | 1 | 0 | 11 | renamed to `regex`, for crates that ask for it; `caps[..]` is off |
| [serde_spanned](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/serde_spanned) | 1.1.3 | 171 | 1 | 1 | 0 |  |
| [tinyvec](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/tinyvec) | 1.13.3 | 2,294 | 35 | 29 | 32 | `count`, `last` and `nth` are the trait's own; no `tiny_vec!` |
| [toml_parser](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/toml_parser) | 1.1.7 | 4,596 | 2 | 2 | 2 |  |
| [tower-layer](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/tower-layer) | 0.3.3 | 323 | 4 | 0 | 3 |  |
| [unicode-normalization](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/unicode-normalization) | 0.1.26 | 23,678 | 28 | 6 | 13 |  |
| [zune-core](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/zune-core) | 0.4.12 | 790 | 7 | 0 | 13 |  |
| [zune-jpeg](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/zune-jpeg) | 0.4.21 | 3,638 | 1 | 1 | 21 | vector code is off |

## Parts replaced

What you get here is a crate with the same interface, not a proof of the original's `unsafe` code.

| Crate | Version | Lines | Added | Gone | `cfg` lines | What differs in the proved build |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| [winnow](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/winnow) | 1.0.5 | 17,470 | 0 | 18 | 32 | **only the `stream` module**: `parser`, `ascii` and `binary` don't compile in Rattle |
| [unicode-bidi](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/unicode-bidi) | 0.3.18 | 3,027 | 64 | 1 | 54 | the class tables only (what idna uses), not the paragraph algorithm |
| [syn](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/syn) | 3.0.10 | 27,810 | 602 | 20 | 62 | `Cursor` is a slice and an index, token buffers are never freed; `proc-macro` and `full` are off. Same output as the original on 433,000 lines |
| [regex](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/regex) | 1.13.2 | 1,544 | 34 | 10 | 18 | its own suite gives the same results in Rust with the proved build's settings; `caps["name"]` is `caps.name("name")` |
| [chacha20](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/chacha20) | 0.10.2 | 1,322 | 14 | 31 | 35 | SIMD backends are off |
| [idna](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/idna) | 1.1.0 | 1,380 | 47 | 34 | 10 |  |
| [unicode-ident](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/unicode-ident) | 1.0.27 | 688 | 24 | 2 | 13 |  |
| [simd-adler32](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/simd-adler32) | 0.3.10 | 1,068 | 39 | 39 | 23 | SIMD is off |
| [indexmap](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/indexmap) | 2.15.0 | 6,514 | 263 | 6 | 215 | no `Slice` type (its last field is unsized), so no `as_slice` or `get_range`; look up with `&"x"`, not `"x"` |
| [shlex](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/shlex) | 2.0.1 | 367 | 16 | 4 | 4 |  |
| [futures-channel](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/futures-channel) | 0.3.34 | 884 | 44 | 0 | 29 | the hand-made locks are a std `Mutex` |
| [sha2](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/sha2) | 0.11.3 | 2,191 | 120 | 17 | 20 | aliases are written out; only the software backend |
| [equivalent](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/equivalent) | 1.0.3 | 18 | 1 | 0 | 0 |  |
| [percent-encoding](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/percent-encoding) | 2.3.2 | 313 | 19 | 7 | 12 |  |
| [foldhash](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/foldhash) | 0.2.0 | 448 | 32 | 7 | 15 | seeds come from std's `RandomState` instead of a stack address |
| [thiserror](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/thiserror) | 2.0.21 | 96 | 7 | 1 | 18 |  |
| [form_urlencoded](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/form_urlencoded) | 1.2.3 | 203 | 15 | 2 | 12 |  |
| [utf8_iter](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/utf8_iter) | 1.1.0 | 504 | 42 | 7 | 32 | slices instead of raw pointers |
| [url](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/url) | 2.5.9 | 2,936 | 245 | 5 | 56 | `url[..]` is off: use `as_str()`. Same answers as the original on 23 addresses |
| [getrandom](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/getrandom) | 0.4.4 | 1,232 | 44 | 110 | 120 | fills the slice through Rattle's checked `getrandom`; no `fill_uninit` |
| [toml_writer](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/toml_writer) | 1.2.0 | 621 | 56 | 47 | 7 | writes through `core::fmt::Write` |
| [smallvec](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/smallvec) | 1.16.7 | 2,149 | 199 | 32 | 190 | keeps its items in a `Vec`, so it always allocates. 52 of its 53 tests pass; the other checks what a leaked `Drain` leaves |
| [semver](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/semver) | 1.0.28 | 965 | 93 | 6 | 49 | an `Identifier` is a `String` instead of text packed into a pointer |
| [http](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/http) | 1.6.0 | 5,422 | 572 | 55 | 216 | the header map's iterators borrow its two lists separately. Two of its own `tests/` fail: they go on after a panic |
| [hashbrown](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/hashbrown) | 0.17.2 | 7,591 | 802 | 25 | 217 | the raw table is a table over `Vec`; no custom allocator; a key can't have the type `str` |
| [typenum](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/typenum) | 1.20.1 | 11,825 | 1,358 | 108 | 253 | a generic number's value is a function, `N::to_usize()` for `N::USIZE`; named numbers keep `USIZE` |
| [toml_datetime](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/toml_datetime) | 1.1.3 | 761 | 92 | 3 | 47 | follows serde_core's new traits |
| [slab](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/slab) | 0.4.12 | 525 | 66 | 2 | 20 | `get_disjoint_mut` splits the slice instead of using raw pointers |
| [lazy_static](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/lazy_static) | 1.5.1 | 68 | 9 | 3 | 11 | values sit in std's `OnceLock`, so `lazy_static!` needs `T: Send` |
| [rand_core](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/rand_core) | 0.10.1 | 276 | 37 | 7 | 29 | `SeedableRng::fork` and `try_fork` are off; `TryRng::Error` is `Debug + Display`, not `Error` |
| [once_cell](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/once_cell) | 1.21.4 | 759 | 119 | 16 | 119 | cells are std's `OnceCell` and `OnceLock`, so they are bigger |
| [zmij](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/zmij) | 1.0.23 | 1,175 | 188 | 55 | 129 | digits go into a zeroed buffer; prints every `f32` like the original |
| [crossbeam-utils](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/crossbeam-utils) | 0.8.23 | 1,232 | 216 | 13 | 38 | `AtomicCell` is a `Mutex` (`is_lock_free` says `false`), `ShardedLock` one `RwLock`. No `thread::scope`, no raw-pointer conversions of `Parker` |
| [rand](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/rand) | 0.10.5 | 4,466 | 784 | 16 | 244 | `fill` reads numbers from a separate buffer; a thread's generator is a `RefCell` that is never freed |
| [bytes](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/bytes) | 1.12.2 | 2,743 | 499 | 56 | 353 | `Bytes` is an `Arc<Vec<u8>>` and a range, `BytesMut` a `Vec` and a start. No `chunk_mut`, `advance_mut`, `set_len` or `spare_capacity_mut`; a split `BytesMut` copies. 1027 of its own `tests/` pass on the proved target and 17 fail: they check addresses, sizes, capacities or sharing |
| [rand_chacha](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/rand_chacha) | 0.10.1 | 494 | 104 | 18 | 5 | the core runs on plain `u32`s instead of vector types: same numbers, slower |
| [serde_json](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/serde_json) | 1.0.157 | 9,085 | 2,001 | 395 | 653 | number formatting and string slices are safe code; follows serde_core's new traits |
| [utf8parse](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/utf8parse) | 0.2.2 | 115 | 26 | 2 | 17 |  |
| [hybrid-array](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/hybrid-array) | 0.4.16 | 1,999 | 462 | 7 | 220 | 147 array sizes instead of 700; uninitialised arrays are arrays of `Option` |
| [toml](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/toml) | 1.2.3 | 5,245 | 1,354 | 210 | 401 | follows serde_core's new traits |
| [scopeguard](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/scopeguard) | 1.2.0 | 163 | 45 | 2 | 15 | `ScopeGuard` is `Sync` only if its closure is |
| [either](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/either) | 1.19.0 | 864 | 240 | 2 | 107 | `as_pin_ref`, `as_pin_mut` and `Future` are off |
| [memchr](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/memchr) | 2.8.3 | 5,798 | 310 | 1,726 | 95 | SIMD search is off; the fallback is safe slice code |
| [anyhow](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/anyhow) | 1.0.105 | 1,464 | 446 | 52 | 143 | `Error` holds a `Box<dyn ..>` instead of a thin pointer, so it is two words wide |
| [http-body-util](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/http-body-util) | 0.1.5 | 1,585 | 509 | 19 | 134 | `Default` for `BoxBody` needs `E: 'static` |
| [miniz_oxide](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/miniz_oxide) | 0.9.1 | 3,806 | 1,475 | 1 | 106 | the C-style interface keeps what it lends in a list; large tables are written another way |
| [serde](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/serde) | 1.0.230 | 7,836 | 3,117 | 1,260 | 533 | the derive's output and the reader and writer traits are rewritten to have no proof cycles; same JSON and error texts |
| [itoa](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/itoa) | 1.0.19 | 234 | 96 | 0 | 9 | **a safe rewrite** with the same interface |
| [utf_types](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/utf_types) | 1.0.0 | 1,236 | 518 | 8 | 49 | a sequence also stores its bytes, so its size differs |
| [http-body](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/http-body) | 1.1.0 | 244 | 105 | 3 | 32 | `Body` for `Request<B>` and `Response<B>` needs `B: Unpin` |
| [serde_core](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/serde_core) | 1.0.230 | 4,765 | 2,103 | 233 | 433 | the reader and writer traits are rewritten to have no proof cycles; same JSON and error texts |
| [futures-core](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/futures-core) | 0.3.34 | 201 | 100 | 2 | 43 | `AtomicWaker` is a std `Mutex`; pinned values are opened with `Unpin` |
| [block-buffer](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/block-buffer) | 0.12.3 | 318 | 168 | 16 | 67 | uninitialised bytes start as zeros |
| [pin-project-lite](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/pin-project-lite) | 0.2.19 | 729 | 409 | 1 | 94 | projections use the language's own `pin` fields |
| [ppv-lite86](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/ppv-lite86) | 0.2.21 | 2,263 | 192 | 1,331 | 40 | the SIMD code was deleted from the copy; plain `u32`s remain |
| [futures-io](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/futures-io) | 0.3.34 | 208 | 147 | 9 | 40 | pinned values are opened with `Unpin` |
| [glam](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/glam) | 0.33.12 | 97,809 | 27 | 86,565 | 29 | `f32` types and scalar code only; the rest was deleted from the copy |
| [idna_mapping](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/idna_mapping) | 1.1.0 | 15,458 | 15,371 | 1 | 7 | its table is split, since the prover takes constants of at most 10,000 elements. Checked in Rust against the original on every `char` |
| [futures-sink](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/futures-sink) | 0.3.34 | 82 | 98 | 6 | 31 | pinned values are opened with `Unpin` |
| [unicode-joining-type](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler/unicode-joining-type) | 1.0.0 | 1,327 | 9,294 | 2 | 7 | its table is split, since the prover takes constants of at most 10,000 elements. Checked in Rust against the original on every `char` |

## Not counted

- **lock_api** needs the address of a `?Sized` value, and **errno** is only calls into libc. Neither compiles in Rattle.
- **fastrand** and **cpufeatures** compile there and have no proof.
