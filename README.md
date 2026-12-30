<p align="center">
  <img src="assets/logo.svg" alt="rust2rattle logo" width="160">
</p>

<h1 align="center">rust2rattle</h1>

<p align="center"><b>Take a Rust crate to <a href="https://github.com/anthropics/rattle">Rattle</a>, Anthropic's Rust-like language whose compiler also checks proofs.</b></p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-b34a1a?style=flat&colorA=111111" alt="License: Apache-2.0"></a>
  <img src="https://img.shields.io/badge/written_in-Rust-b34a1a?style=flat&colorA=111111" alt="Written in Rust">
  <a href="https://github.com/cykaan/rattle-tr"><img src="https://img.shields.io/badge/target-Rattle-b34a1a?style=flat&colorA=111111" alt="Target: Rattle"></a>
  <img src="https://img.shields.io/badge/status-experimental-b34a1a?style=flat&colorA=111111" alt="Status: experimental">
</p>

Rattle accepts a large subset of Rust, but not all of it: no procedural macros, no build scripts, no `union`,
a smaller standard library, and some type-system features its prover can't handle yet. Porting a crate by hand
means finding each of these, one compiler stage at a time. rust2rattle does the mechanical part, and keeps your
crate's Rust build exactly as it was: everything Rattle-specific sits behind `cfg(feature = "rattle")`, and the
tool runs `cargo check` after each step.

**Status: experimental.** Rattle itself is a research preview. The crates this tool has been tried on are listed
under [Results](#results), with what was and wasn't verified. Expect it to fail on yours; when it does, an issue
with the crate name helps.

<table>
  <tr>
    <td width="33%" valign="top">
      <b>check</b><br>
      What Rattle will reject, found before you spend hours building Rattle's compiler.
    </td>
    <td width="33%" valign="top">
      <b>port</b><br>
      Every rewrite below, then the Bazel files Rattle builds with. One command per crate.
    </td>
    <td width="33%" valign="top">
      <b>shell</b> · <b>bridge</b><br>
      Code that needs another crate or the OS goes to a <code>*_kabuk.rs</code> file Rattle treats as foreign; the rest gets proved.
    </td>
  </tr>
</table>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#will-my-crate-port">Will my crate port?</a> ·
  <a href="#where-should-i-start">Where to start</a> ·
  <a href="#results">Results</a> ·
  <a href="#case-studies">Case studies</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#limits">Limits</a> ·
  <a href="#safety">Safety</a>
</p>

## Install

```sh
cargo install --git https://github.com/cykaan/rust2rattle
```

`thin` also needs `rustup component add rust-analyzer rust-src`. `check` and `port` need a checkout of
[Rattle](https://github.com/anthropics/rattle) or [rattle-tr](https://github.com/cykaan/rattle-tr); the checkout
alone is enough, the compiler doesn't have to be built yet.

`shell`, `thin`, `expand`, `cast`, `pin` and `port` edit the crate in place. Commit first, so `git diff` shows
exactly what changed and `git checkout .` undoes it.

## Will my crate port?

Point it at the crate's folder. This is strsim 0.11.1, straight from crates.io:

```sh
rust2rattle check --rattle ../rattle strsim-0.11.1
```

```text
| Crate  | Engel | Not |
|--------|------:|----:|
| strsim |     0 |   0 |
```

*Engel* is a blocker Rattle rejects, *Not* is a note: it compiles, but look twice. (The reports are in Turkish;
the guide [docs/REHBER.md](docs/REHBER.md) explains every field.) Without `check`, the plain report counts the
functions that can move as they are:

```sh
rust2rattle strsim-0.11.1
```

```text
| Crate   | Fonksiyon | Taşınabilir | Sınır | Dışa bağlı |
|---------|----------:|------------:|------:|-----------:|
| strsim  |        29 |          29 |     0 |          0 |
```

29 functions, all portable (*Taşınabilir*), none at the boundary to foreign code (*Sınır*), none that depend on
another crate (*Dışa bağlı*). Then:

```sh
rust2rattle port --rattle ../rattle strsim-0.11.1
```

That took 5 seconds. strsim needed no source change, so `port` only added the build files:

```text
?? .bazelignore
?? .bazelrc
?? .bazelversion
?? BUILD.bazel
?? MODULE.bazel
```

`BUILD.bazel` has two Rattle targets per crate: `strsim`, compiled and tested, and `strsim.kanitli`, which is also
proved free of undefined behaviour. Build them with Rattle's compiler in place:

```sh
bazel build //...
bazel test //...    # the .kanitli targets run the proof too
```

Running `port` a second time changes nothing. A `BUILD.bazel` you wrote yourself (its first line isn't
`# rust2rattle port üretti`) is left alone.

### What changes in your source

Most crates do need edits. num-traits 0.2.19 has a build script that asks the compiler one question, whether
`f64::total_cmp` exists, and turns on `has_total_cmp` if it does. Rattle runs no build scripts and treats an
unknown cfg as off, so it would quietly compile the crate's own backported fallback instead. `pin` runs the script once and writes its
answer next to each use:

```diff
-            #[cfg(has_total_cmp)]
+            #[cfg(any(has_total_cmp, feature = "rattle"))]
             fn total_cmp(&self, other: &Self) -> Ordering {
 ...
-            #[cfg(not(has_total_cmp))]
+            #[cfg(not(any(has_total_cmp, feature = "rattle")))]
             fn total_cmp(&self, other: &Self) -> Ordering {
```

`cargo build` without the `rattle` feature reads exactly what it read before. `Cargo.toml` gains the empty
`rattle` feature and a `[package.metadata.rust2rattle]` note that the script is pinned.

## Where should I start?

| Your situation | First step |
| --- | --- |
| I want to know if it's worth trying | `rust2rattle check --rattle <checkout> <crate>`: blockers and notes, in seconds. |
| My crate has a `build.rs` | `rust2rattle pin <crate>` runs it once and ties the cfgs it sets to the `rattle` feature. |
| It uses `serde` or `thiserror` derives | `rust2rattle expand <crate>` writes out what the derives generate. |
| It calls another crate or the OS | `rust2rattle shell <crate>`, then `thin` to pull pure code back out of the shells. |
| A few items will never port | `rust2rattle port --kismi <crate>` switches them off for Rattle and lists the smaller API. |
| I only need some of its features | `rust2rattle port --ozellikler a,b [--varsayilansiz] <crate>`. |

## Results

Built with the Rattle compiler from [rattle-tr](https://github.com/cykaan/rattle-tr) (a fork with a few small
library additions) on a Hetzner CPX42, December 2026. **Proved** means Rattle's proved build, which is free of
undefined behaviour, went through with no hand-written contracts.

| Crate | Compiles | Own tests pass | Proved | Notes |
| --- | --- | --- | --- | --- |
| memchr | yes | yes | yes | SIMD paths replaced by safe slice code under `rattle` |
| num-traits | yes | yes | yes | |
| glam | yes | yes | yes | SIMD and pointer casts gated |
| rustc-hash | yes | yes | yes | unchanged |
| indexmap | yes | yes | yes | a small safe reimplementation on `HashMap`, not the real crate |
| log 0.4.35, aho-corasick 1.1.5 | yes | yes (21 and 130) | yes | ported with no hand edits; proved 26 Dec 2026, tests included. Internal code that the proved build never calls (aho-corasick's SIMD search) is closed there; rustc's `dead_code` lint finds it. log is built with its `std` feature |
| regex 1.13.2, regex-automata 0.4.19 | yes | yes (7 and 197) | yes | ported with no hand edits; proved 26 Dec 2026, tests included, with regex-syntax, aho-corasick and memchr below them. regex's own suite (56 tests with their data files) gives the same results in plain Rust with the proved build's settings. The proved regex-automata leaves out the DFAs built ahead of time (`--kanitta-kapali dfa-build,dfa-search`): `meta::Regex` uses them only for speed. SIMD search is off under `rattle`. `caps["name"]` can't be written there (`Index` can't return `str`): use `caps.name("name")` |
| grep_matcher (ripgrep) | yes | yes | yes | |
| pathfinding | yes | yes | yes | 5 calls into a generic impl with a `for<'a>` bound are routed to concrete copies under `rattle` |
| serde_core 1.0.230, serde 1.0.230, serde_json 1.0.157, serde_spanned 1.1.3, toml_datetime 1.1.3, toml 1.2.3 | yes | yes (serde_core, toml) | yes | ported with no hand edits from a serde whose reader and writer traits have no proof cycles (`--serde`); measured 24 Dec 2026 on a 32 GB machine. serde_core's theorem takes about 95 minutes, each of the others 1 to 6. A program that reads and writes JSON gives the same answers and error texts as with upstream serde_json |
| rand_core | yes | — | yes | ported with no hand edits; `SeedableRng::fork`/`try_fork` are left out of the proved build only: the prover can't yet pass on a bound that may outlive its type. There `TryRng::Error` is bound by `Debug + Display`, not `Error` |
| rand_xoshiro | yes | yes | yes, without the `serde` feature (proof and its tests) | with `serde` it hasn't been tried since serde was proved |
| hashbrown 0.17.2, rand 0.10.5 | yes | yes | not yet | ported with no hand edits; measured 22 Dec 2026. In hashbrown a lookup key can't have the type `str` under `rattle`: write `map[&"x"]`, not `map["x"]` |
| heck 0.5.0 | yes | yes | yes | ported with no hand edits; measured 22 Dec 2026 |
| bytes 1.12.2 | yes | yes | yes | ported with no hand edits; proved 25 Dec 2026. In the proved build `Bytes` is an `Arc<Vec<u8>>` and a range, `BytesMut` a `Vec` and a start, and `BufMut` writes the bytes itself instead of lending unwritten memory. So `chunk_mut`, `advance_mut`, `set_len` and `spare_capacity_mut` aren't there, a split `BytesMut` copies its half unless it takes everything, and `from_owner` copies the bytes. Of the crate's own `tests/`, 1027 pass on the proved target; 17 fail, which check addresses, sizes, exact capacities, sharing after `split` or how many slices `Take::chunks_vectored` gives |
| http 1.6.0, http-body 1.1.0 | yes | yes (http 133, http-body 2) | yes | ported with no hand edits; proved 25 Dec 2026, with bytes below them. In the proved build the header map's iterators borrow its two lists separately and take each extra value once, and `Body` for `Request<B>` and `Response<B>` needs `B: Unpin`. Of http's own `tests/`, 48 pass there; two fail, which go on after a panic |
| futures-core, futures-channel, futures-sink, futures-io 0.3.34 | yes | yes (futures-channel 1; the others have none) | yes | ported with no hand edits; proved 25 Dec 2026. In the proved build the hand-made locks (`AtomicWaker`, the channel's queue and its try-lock) are a standard `Mutex`, and pinned values are opened with `Unpin`. The channel's own `tests/` (48) pass in Rust with the proved settings; they weren't run in Rattle |
| proc-macro2 1.0.107, quote 1.0.47, anstyle-parse 1.0.1 | yes | anstyle-parse (2); none to run in the others | yes | ported with no hand edits; proved 24 Dec 2026. The `proc-macro` feature stays off, since Rattle has no compiler plugins |
| url 2.5.9, idna 1.1.0, utf8_iter 1.1.0, utf_types 1.0.0 | yes | yes (url 1, utf8_iter 2, utf_types 6) | yes | ported with no hand edits; proved 24 Dec 2026, with everything below them. The proved url gives the same answer as the original on 23 addresses (IDN, IPv4, IPv6, broken and very long ones). In the proved build of utf_types a sequence also stores its bytes, so its size differs. `url[..]` can't be written under `rattle`: use `as_str()` and the part getters |
| smallvec 1.16.7 | yes | yes (53) | yes | ported with no hand edits; proved 24 Dec 2026. The proved build keeps its items in a `Vec`, so it always allocates; it passes 52 of the 53 tests, and the other one (`drain_forget`) checks what a leaked `Drain` leaves behind, which smallvec leaves unspecified. The `serde` feature is in the proved build too (25 Dec 2026) |
| once_cell 1.21.4, lazy_static 1.5.1, slab 0.4.12, scopeguard 1.2.0 | yes | yes | yes | ported with no hand edits; proved 24 Dec 2026. The proved once_cell and lazy_static keep their values in the standard library's proved `OnceCell` and `OnceLock`, so a cell is bigger and `lazy_static!` also needs `T: Send`; the proved `ScopeGuard` is `Sync` only if its closure is. The crates' own `tests/` were run with the proved builds too: once_cell 64, slab 43 and lazy_static 9 pass (tests that go on after a panic, start a process, or ask for more memory than there is can't pass there) |
| anyhow 1.0.105 | yes | yes (3, and 64 of its own `tests/`) | yes | ported with no hand edits; proved 24 Dec 2026. The proved `Error` holds a `Box<dyn ..>`, not a thin pointer, so it is two words wide; an error made from a `Box<dyn Error>` can't be asked for as that box type, which a proved program can't write anyway |
| itertools 0.16.0, either 1.19.0, earcutr 0.5.0 | yes | yes (4, 7 and 27, and 110 of itertools' own `tests/`) | yes | ported with no hand edits; proved 24 Dec 2026. Some methods exist only in the build that isn't proved: in itertools those whose `where` clause bounds `Self` (`map_ok`, `while_some`, `peeking_take_while`, ..) and `EitherOrBoth::insert_left`/`insert_right`, in either `as_pin_ref`, `as_pin_mut` and `Future` |
| anstream 1.0.1 | yes | not run | yes | proved 24 Dec 2026. It can't write to a `dyn Write` under `rattle`, so its test doesn't build there |
| futures-core 0.3.34, futures-sink 0.3.34, pin-project-lite 0.2.19 | yes | not run | not yet | ported with no hand edits; measured 22 Dec 2026. The `proc-macro` feature stays off, since Rattle has no compiler plugins |
| adler2 2.0.1, crc32fast 1.5.6, base64 0.23.1, bitflags 2.13.2, regex-syntax 0.8.12, rustc-hash 2.1.5 | yes | yes | yes | measured again with the current compiler on 23 Dec 2026 |
| tinyvec 1.13.3, unicode-normalization 0.1.26, percent-encoding 2.3.2, anstyle 1.0.15, anstyle-query 1.1.6, colorchoice 1.0.6, strsim 0.11.1 | yes | yes | yes | ported with no hand edits; proved 23 Dec 2026 on a small machine, with no server. In tinyvec's proved build `count`, `last` and `nth` are the trait's own versions instead of the crate's faster ones, and the `tiny_vec!` macro is not available |
| quick-xml 0.42.0, simd-adler32 0.3.10, nanomp3 0.2.0, nanomp3-core 0.2.0, jpeg-decoder 0.3.2, sys-locale 0.3.2 | yes | yes | yes | ported with no hand edits; measured and proved 23 Dec 2026 (245, 7, 3, 4, 5 and 3 tests). quick-xml has no `serde` feature under `rattle` (`port --serdesiz`), and jpeg-decoder runs without `rayon` |
| png 0.18.1, flate2 1.1.11, miniz_oxide 0.9.1 | yes | yes (22, 31 and 29) | yes | ported with no hand edits; proved 24 Dec 2026, with everything below them. The proved builds pass the same tests. They are slower where the original writes into uninitialized memory: flate2 fills that room with zeros first |
| unicode-ident 1.0.27, fdeflate 0.3.7, zune-core 0.4.12, utf8parse 0.2.2, clap_lex 1.1.2, form_urlencoded 1.2.3, is_terminal_polyfill 1.70.2, chacha20 0.10.2, thiserror 2.0.21, itoa 1.0.19, zmij, equivalent 1.0.3 | yes | none to run in Rattle | yes | ported with no hand edits; proved 23 Dec 2026 |
| semver 1.0.28 | yes | none of its own | yes | ported with no hand edits; proved 25 Dec 2026. In the proved build an `Identifier` keeps a `String` instead of packing its text into a pointer. Its `tests/` (34) pass in Rust with the proved settings; they weren't run in Rattle |
| foldhash 0.2.0, fastrand 2.5.0, cpufeatures 0.3.2 | yes | not run | not yet | measured 23 Dec 2026 |
| crossbeam-utils 0.8.23 | yes | yes | not yet | ported with no hand edits; measured 23 Dec 2026 |
| syn 3.0.10 | yes | — | yes | ported with no hand edits; proved 26 Dec 2026. In the proved build `Cursor` is a slice and an index instead of raw pointers, token buffers are never freed, and `token.span` on one-character tokens is `token.spans[0]`; `proc-macro` and `full` are off. In Rust, with the proved build's settings, 433 thousand lines of output match the original's |
| typenum 1.20.1 | yes | yes | yes | ported with no hand edits; proved 26 Dec 2026 (3 GB; the old table of constants needed over 47). In Rattle a generic number's value is a function, `N::to_usize()` for `N::USIZE`; named numbers keep `USIZE`. Two test lines with numbers over 12 bits deep are off in the proved tests |
| rand 0.10.5 | yes | yes | yes | ported with no hand edits; proved 26 Dec 2026. In the proved build `fill` reads numbers from a separate byte buffer, and each thread's generator is a `&'static RefCell` that is never freed |
| zune-jpeg 0.4.21, unicode-joining-type 1.0.0 | yes | yes (4, 2) | yes | ported with no hand edits; proved 24 Dec 2026. zune-jpeg runs without its vector code |
| idna_adapter 1.1.0, idna_mapping 1.1.0, unicode-bidi 0.3.18 | yes | not run | yes | proved 24 Dec 2026. unicode-bidi is a partial port (`--kismi`): the class tables, which idna uses, and not the paragraph algorithm; its proved build also leaves out `Level::from_slice_unchecked`. The prover takes constants of at most 10,000 elements, so the big tables of idna_mapping and unicode-joining-type are split in the proved build only; the split tables gave the same answer as the original for every one of the 1,112,064 characters (checked in Rust) |
| clap 4.6.10, clap_builder 4.6.10 | yes | yes (76) | yes | ported with no hand edits; proved 24 Dec 2026, with everything below them, with the `cargo`, `env` and `string` features. In the proved build `AsRef<Path>` for `Str` and `OsStr` is closed. `port` writes out `#[derive(Parser, Args, Subcommand, ValueEnum)]`, so a program's command line code runs in Rattle too: brug built as a Rattle program prints the same help, errors and suggestions as its Rust build, byte for byte, on 16 command lines |
| lock_api, errno | no | | | lock_api needs the address of a `?Sized` value, which Rattle doesn't have yet. errno is only calls into libc. |
| rand_chacha 0.10.1 | yes | yes | yes | ported with no hand edits; proved 26 Dec 2026. In Rattle the ChaCha core runs on plain `u32`s instead of ppv-lite86's vector types: the same numbers (13 tests, known vectors included), slower |
| getrandom 0.4.4 | yes | — | yes | ported with no hand edits; proved 26 Dec 2026. The proved build fills the caller's slice through Rattle's checked `std::os::linux::getrandom` and has no `fill_uninit` |
| foldhash 0.2.0 | yes | — | yes | ported with no hand edits; proved 26 Dec 2026. The proved build takes its seeds from Rattle's std `RandomState` instead of a stack address |
| crossbeam-utils 0.8.23 | yes | — | yes | ported with no hand edits; proved 26 Dec 2026. In the proved build `AtomicCell` is a `Mutex` (`is_lock_free` says `false`, no `as_ptr`, `into_inner` is not `const`), `ShardedLock` is one `RwLock`, and `thread::scope` and the raw-pointer conversions of `Parker` are absent; the crate's own tests for the rest pass (atomic_cell 18 of 20: the two others assert `is_lock_free`) |

The ported libraries, 102 crates so far, live in
[rattle-tr/kutuphaneler](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler); each has a short note on
what was changed. log, foldhash, hashbrown, scopeguard, lazy_static, getrandom and serde_core were written by hand
at first and now port with no hand edits (serde_core: serde_json output identical to upstream serde on 22 cases).

## Case studies

- **The real regex.** Until December the table's `regex` was regex-lite under another name. aho-corasick 1.1.5,
  regex-syntax 0.8.12, regex-automata 0.4.19 and regex 1.13.2 now port with no bridge and no edits to regex's
  own source; their Rust tests pass unchanged after the port (163, 149, 208 and 7), and since 23 December all
  four compile and pass their tests in Rattle too.
- **serde_core.** Rattle has no single generic `Cow<T>` or `Box<T>`, only one type per form (`CowStr`,
  `CowSlice`, `BoxPath` and so on), and serde writes its impls with a macro. `port` opens the crate's own
  `macro_rules!` and splits each generic impl into those forms. The result writes and reads JSON exactly like
  upstream serde through serde_json on 22 cases. Its proof took three changes: a `Visitor` and `Deserializer` that
  no longer call each other in a circle, a compiler that checks a contract with many generic methods in parts, and
  signatures that name each lifetime as the trait does. Since 24 December serde_core, serde, serde_json and toml are
  proved in Rattle.

## How it works

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/how-it-works-dark.svg">
    <img src="docs/assets/how-it-works-light.svg" width="880" alt="check, then expand and pin, then cast and shell, then port, then Rattle compiles, tests and proves; cargo check runs after every step">
  </picture>
</p>

`port` runs `expand`, `pin`, `cast` and `shell`, closes the few remaining spots behind the `rattle` cargo
feature, writes the Bazel files, and checks the Rust build after every change. A change that breaks
`cargo check` is put back.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/split-dark.svg">
    <img src="docs/assets/split-light.svg" width="880" alt="Your crate splits into pure code that Rattle proves and *_kabuk.rs files it treats as foreign; the Cargo build stays unchanged">
  </picture>
</p>

<details>
<summary>Every rewrite it makes</summary>

- `check` lists what Rattle will reject before you build Rattle's compiler (which takes hours).
- `shell` moves code that depends on other crates or the OS into a separate `*_kabuk.rs` file.
  Rattle treats that file as foreign code; the rest stays plain Rust that Rattle can compile and prove.
- `expand` replaces `thiserror`, `serde` and `clap` derives with the code they generate, since Rattle has no proc macros.
- `cast` writes the target type into `x as *const _` and `x as *mut _`, which Rattle rejects when the
  type is settled later. rust-analyzer supplies the type; a cast that then fails `cargo check` is put
  back. On five popular crates it typed 16 of 27 casts (all of them in itertools and bytes, whose
  tests still pass); most of the rest sit in Windows/Redox code or inside macros.
- `pin` handles build scripts, which Rattle doesn't have. Most of them only probe the compiler and
  print `cargo:rustc-cfg=...`; Rattle treats every cfg name it doesn't know as off. `pin` runs the
  script once through Cargo and rewrites each cfg it turned on, `cfg(X)` → `cfg(any(X, feature = "rattle"))`,
  so the Rust build is unchanged and Rattle sees this machine's answer. `rustc-env` values go to
  Bazel's `crate_env`. A script that links a native library or generates code into `OUT_DIR` is left
  alone. Of 14 popular crates with a build script it pinned 10 (num-traits passes 250/250 both ways;
  proc-macro2 the same as before); serde, serde_json, thiserror and cpufeatures generate code.
- `port` runs all of the above, closes the few remaining spots behind a `rattle` cargo feature, and
  writes the Bazel files Rattle builds with.
  Two of those spots are routine: `from_utf8_unchecked` calls go through a small module that is the same
  call in Rust and the checked `from_utf8` under `rattle` (Rattle's prover wants a hand proof for the
  unchecked one), and test code with non-ASCII names, which Rattle can't read, is cut down to the
  definitions and lines that use them (bitflags keeps 54 of its tests). A hand-written `clone_from` is
  closed under `rattle` too (Rattle's is `final`; the default does the same), and so is a raw pointer to an unsized
  type that only feeds a `debug_assert!` (percent-encoding, form_urlencoded); impls a crate's own macro makes with
  `str`/`Path`/`OsStr`/`CStr` as a trait's argument (`AsRef<str>`) are closed as well (either). A plain `#[repr(packed)]` (not `repr(C, packed)`) is dropped under `rattle`:
  it only saves memory, and Rust already forbids references into packed fields (aho-corasick).
- A `macro_rules!` defined inside a function body counts as the crate's own macro, not an outside one
  (regex-automata's `next_unchecked!`). An optional dependency that the default features leave off (regex-automata's
  `log`, behind `logging`) is not an outside library: code that touches it is cut by `cfg` in the default build.
  With these two, regex-automata and regex 1.x port with no bridge.
- A default feature that only turns on a module of CPU instructions (a `mod` whose `cfg` names `target_arch` and
  whose code uses `::arch::`, like base64's `simd-unsafe`) is left off in the Rattle build: Rattle has no such
  instructions. The source is not changed. Modules switched off by `cfg(all(..))`, `any`, `not` or with a
  `#[path = ..]` file are skipped as well (once_cell's `parking_lot` branch).
- A `#[cfg(test)]` module that uses a crate found only in `dev-dependencies` (`rand`, `rstest`, `quickcheck` …),
  or that uses such a module by path, becomes `#[cfg(all(test, not(feature = "rattle")))]`: the Rust tests run as
  before, and Rattle's test target builds without them (base64, regex-automata).
- A `cfg_select!` that can pick a module of CPU instructions gets a first arm `feature = "rattle" => {..}` with the
  fallback arm's body (hashbrown's `control::group` uses its `generic` scan). Tests that check `clone_from` under
  `panic = "unwind"` are switched off with the written `clone_from`s.
- Optional dependencies under `[target.'cfg(..)'.dependencies]` count as optional. An optional dependency that is on
  by default but has no Rattle build yet (hashbrown's `allocator-api2`) is left off, with every feature that needs it.
- `rust2rattle check` skips a module or function that is switched off for Rattle.
- `cfg` is read for Rattle's fixed target: `unix`, `target_os = "linux"`, `target_arch = "x86_64"`, 64-bit,
  little-endian, `panic = "abort"` are true; `windows` and other systems are false. A module switched off that way
  (with its whole folder, for a `#[path = "x/mod.rs"]`) is not scanned (parking_lot_core's Windows parker).
- An item-level `cfg_select!` is opened into plain `#[cfg(..)]` items, each arm guarded by "this condition and none
  before it": Rattle doesn't know the macro, and Rust picks the same arm.
- A build script that writes code to `OUT_DIR` for an `include!(concat!(env!("OUT_DIR"), "/x.rs"))` is run once; the
  file is copied next to the source and the Rattle build includes it by a fixed path (serde_json, thiserror).
- `impl Trait for OsStr` (or `Path`, `CStr`) gets a Rattle twin for `&'a OsStr` with the same body, when the body
  uses `Self` only as `Self::X` (clap_lex, thiserror, proc-macro2).
- `self as *mut _` / `self as *const _` names `Self` as the target (smallvec).
- A trait method that is `final` in Rattle's library but that the crate writes itself (hashbrown's `Iterator::fold`) is
  closed under `rattle`; the trait's own gives the same result. The list is read from Rattle's library.
- A trait default constant that depends only on `Self`, in a trait implemented for every type (hashbrown's
  `const IS_ZERO_SIZED: bool = size_of::<Self>() == 0`), becomes an associated function in both builds; its uses call
  it. Only for constants the crate doesn't export and no impl overrides.
- `NonNull<[u8]>` (an allocator's pointer and length) goes through a small `Bytes` type: `NonNull<[u8]>` in Rust, a
  pointer and a length in Rattle, which has no pointers to unsized types (hashbrown).
- A function's address turned into a number (`let f = some_fn; .. f as usize`, foldhash's seed) is a fixed number
  derived from the function's path in the Rattle build, when the variable is used for nothing else.
- Items that name `core::arch` types (`__m128i`, `__m256i`) are closed under `rattle`, which has no `core::arch`
  (rand's SIMD distributions).
- A proc-macro crate's re-export (`pub use thiserror_impl::*;`) is closed under `rattle`: the derives were already
  expanded, and Rattle has no proc macros. In the Rust target, proc-macro dependencies go to `proc_macro_deps`.
- An impl for `dyn Trait + 'a` gets its twin as above; when a blanket impl for every type already covers it
  (thiserror's `AsDynError`), the `dyn` impl is only closed under `rattle`.
- A `compile_error!` message with unescaped quotes inside it (chacha20), which Rust reads as three tokens, is
  rewritten as one string in both builds.
- `port --kismi` (partial port): each item that the check refuses is switched off for Rattle, and so is every item
  that then fails `cargo check --features rattle` (library, its unit tests too). A trait loses only the provided method;
  a `Drop` impl is never switched off alone (that would silently skip clean-up): its type goes, and its users fail
  loudly. The crate enters Rattle with a smaller API, listed in the report (itertools without `next_array`,
  crossbeam-utils without `AtomicCell::into_inner`). Where the core is hit (getrandom's `fill`, bytes' `BufMut`) it
  is the wrong tool.
- `port --ozellikler a,b [--varsayilansiz]` ports a crate with the features its user needs (chacha20 as rand uses
  it: `rng`, without `cipher`).
- A "software backend" switch that is normally given by `RUSTFLAGS` (`x_backend = "soft"`, `x_force_soft`) is on in
  the Rattle build (chacha20's `soft` backend instead of SSE2/AVX2).
- `cfg_if!` is opened like `cfg_select!`, nested ones too (each nested arm adds the outer condition).
- The shell step also drops items whose `cfg` is false on Rattle's target.
- `static mut X: T = e` becomes, in the Rattle build only, `static X__R2R: Mutex<T>`; its uses go through a small
  macro that is `X` in Rust and `(*X__R2R.lock().unwrap())` in Rattle (same place, same value). Skipped when a use
  takes its address, appears twice in one statement (the lock would wait on itself) or lives in another file; checked
  by `cargo check --features rattle`, undone if it fails (log).
- Unaligned integer reads through a raw pointer (`b.as_ptr().add(o).cast::<u64>().read_unaligned()`) go through a
  helper that is the same read in Rust and a bounds-checked `from_ne_bytes` in Rattle (foldhash).
- `&e as *const _` / `&mut e as *mut _` become `core::ptr::from_ref(&e)` / `from_mut(&mut e)` (same meaning; the
  type can be inferred).
- The Rust-side check also runs with exactly the Rattle build's feature list; test-only items that don't compile
  with it are switched off for Rattle (hashbrown's `AllocError` imports).

- `ManuallyDrop` + `ptr::read(&*x)`: in the Rattle build `ManuallyDrop` is a safe slot (`Option` inside, its content
  is forgotten, never dropped, on its own drop — as with the real one) and `ptr::read(&*x)` takes the value out of
  the slot. Only in files that don't cast pointers, transmute or use unions (the slot's layout differs); undone if
  it doesn't build (scopeguard).
- Tests that check what happens after a panic (`catch_unwind`, `#[should_panic]`) are off for Rattle, where a panic
  ends the program.

- `cfg` values match Rattle's table exactly (`conditions.rt`): `target_env = ""`, `target_has_atomic` up to 64,
  and every cfg Rattle doesn't know (`target_feature`, custom ones like `getrandom_backend`) is false.
- `target_env = "x"` is pinned to Rattle's value (`""` → `all()`, others → `any()`), so the Rust check builds the
  same backend Rattle will (getrandom's `linux_raw`, not the libc one).
- A module is off when every declaration of it is off, and so is everything only it declares (getrandom's
  `utils/sys_fill_exact.rs`, reached only from off backends). `#[path = "../x.rs"]` paths are normalised.
- A generic-dependent constant (`impl<T> Lazy<T> { const INIT: Self = .. }`) becomes, in the Rattle build, a
  `const fn __r2r_INIT() -> Self`; every `Type::INIT` / `Self::INIT`, macro bodies included, calls it (lazy_static).
- Slice pointer casts (`&*(s as *const [T] as *const [U])`) become `slice::from_raw_parts(s.as_ptr().cast(), s.len())`
  (no pointer to an unsized type).
- A function that makes a Linux system call with `asm!` (`"syscall"`, `__NR_<name>`, arguments in `rdi`, `rsi`, …)
  gets a Rattle twin that calls the same call through Rattle's std wrapper (`std::os::linux::getrandom(&mut [u8],
  u32)`); a pointer + length pair becomes a slice. The Rust checks run with `--cfg r2r_rustc` and keep the `asm!`.

- A generic `impl<'a, T: ?Sized + ..> Tr for Cow<'a, T>` (or `Box<T>`) is split, in the Rattle build, into one impl
  per Rattle form: `str`, `[U]`, sized `T`, `Path`, `OsStr`, `CStr` (Rattle has `CowStr`, `CowSlice`, `BoxPath` …,
  not one generic type). `T::Owned` becomes the owner (`String`, `Vec<U>` …). If that doesn't build, only the
  core forms are tried, then nothing.
- `impl Tr for dyn X + '_` gets a Rattle twin for `&(dyn X + '_)`.
- The crate's own `macro_rules!` are opened at port time when they define modules (serde_core's `crate_root!()`;
  Rattle doesn't read modules a macro defines) or write a generic `Cow`/`Box` impl (serde's `deref_impl!`). A small
  interpreter does it: fragments, repetitions with separators, `$crate`, nested macros left as they are.
- Members that are off on Rattle's target (`#[cfg(windows)] fn ..`) no longer count as blockers or get shelled.
- A test module is switched off for a dev-only crate only if that crate is used by code that is on in the default
  build (smallvec's `bincode1` test is behind `feature = "serde"`).

</details>

## Commands

<details>
<summary>Show the command reference</summary>

| Command | What it does |
| --- | --- |
| `rust2rattle port --rattle <checkout> <project>` | All steps, then the Bazel files |
| `rust2rattle <project>` | Report: which functions are ready, which are blocked |
| `rust2rattle check --rattle <checkout> <project>` | What Rattle will reject |
| `rust2rattle shell <project>` | Move code that uses other crates into `*_kabuk.rs` |
| `rust2rattle thin <project>` | Move pure code back out of the shells (uses rust-analyzer) |
| `rust2rattle bridge <shell.rs>` | The FFI layer between a shell and Rattle |
| `rust2rattle wire <project>` | Link the code left in Rust into the Rattle program (`port` does this) |
| `rust2rattle expand <project>` | Expand `thiserror` / `serde` derives into plain Rust |
| `rust2rattle bicim --serde <cycle-free serde> <project>` | Connect every crate that writes its own serde format (toml, serde_json, csv, ...), the project's and its dependencies', to a serde without proof cycles. `port --serde <dir>` does the same on the way |
| `rust2rattle cast <project>` | Write the target type into `as *const _` / `as *mut _` |
| `rust2rattle pin <project>` | Run `build.rs` once and tie the cfgs it sets to the `rattle` feature |

Each command also has a Turkish name (`çevir`, `uyum`, `kabukla`, `incelt`, `kopru`, `aç`, `tipyaz`, `betik`).
The detailed guide is [docs/REHBER.md](docs/REHBER.md) (Turkish).

`scripts/yerel-rattle.py <ported crate> --test` checks one crate with the real Rattle compiler, links its tests and
runs them, with no Bazel and no server: it takes seconds on two cores. It needs the archive that
`scripts/derleyici-paketi.sh` makes from a Rattle build. With `--kanit` it checks the crate's proof instead: run
`scripts/yerel-mantik.py` once first (about two and a half minutes), then a crate takes from ten seconds to three
minutes in 8 GB of RAM. `--kanit --zorla` also tries a crate that has no proved target, and `--yaz` writes the target
when the proof passes. typenum, serde_core and what depends on them need more memory than that.

`scripts/sarma-kaniti.py <ported crate>` writes the proofs that `rust2rattle kural boylu` leaves open: the casts between
`&U::ArrayType<T>` and `&Array<T, U>` in hybrid-array, and their slices. It asks the compiler for each function's name and
the place of each premise, fills the templates in `scripts/sarma/` and checks the result. hybrid-array is proved
so, and is in the registry with 147 sizes in Rattle: 0-128 and the common ones up to 8192. All 553 at once overflow a fixed
limit of the proof checker; the Rust build keeps them all.

`rust2rattle kural tampon` turns block-buffer's uninitialized byte buffer into slices in Rattle. block-buffer
is proved as the tool writes it, and is in the registry. The rest of the
chain, crypto-common, digest and sha2, is proved on it with no change and is in the registry too.

`rust2rattle kural dongu` opens a bound that leads back to itself (ppv-lite86: `trait u32x4x2<M: Machine>` and
`type u32x4x2: u32x4x2<Self>`): in Rattle such a trait takes only the one type it uses of `Machine`. ppv-lite86 is proved
with its tests and is in the registry.

`rust2rattle kural pinmakro` gives pin-project-lite's `pin_project!` a Rattle twin that uses the language's own `pin` fields,
with no `unsafe`. Code that calls the macro stays as it is. pin-project-lite is proved with its tests, and so is a crate that
writes its futures with it. `project_replace` on an enum stays `unsafe`, and its caller has to prove it.

`rust2rattle kural izdusum` does the same for a pin projection written out by hand (http-body-util's `Either`).
`rust2rattle kural esanli` runs `#[tokio::test]` functions in Rattle as plain tests, on a small polling loop with the few
`futures_util` helpers that they use; each `.await` is polled to its end in place. `rust2rattle kural pinkutu` reaches the
`&self` methods of a `Pin<Box<dyn Trait>>` field through a small safe trait, at the price of a second box.
`rust2rattle kural son` marks a trait's provided methods `final` in Rattle when a blanket impl means that nothing can override
them, since the prover needs that for a bound like `F: Future`. http-body-util is proved with its tests this way and is in the
registry, and so is a crate that uses it.

`rust2rattle kural karma` swaps hashbrown's raw memory table, in Rattle only, for a table in safe code
(`src/sablon/karma_tablo.rs`), and rewrites each place where `map`, `set`, `table` and `raw_entry` reach into it. The Rust
code stays. The safe table also compiles as Rust, so hashbrown's own tests run on it. hashbrown is proved this way, which
says nothing of the original table's `unsafe` code.

`scripts/kayit-dene.sh <rattle-tr> <list> <out>` ports every crate in a list (`scripts/kayit-listesi.txt`) and runs
`bazel test //...` in real Rattle, then writes a summary (`ozet.txt`) and the first errors with locations
(`hatalar.txt`). Rust checks don't see everything Rattle rejects, so a crate goes into the rattle-tr registry only
after this passes. `scripts/sunucu-baslat.sh` is what a build server runs at boot.

</details>

## Limits

- A program is split into a library and a thin `main`. Code that touches the network or a library Rattle doesn't have
  stays in Rust, behind function pointers with the same signatures, and the rest enters Rattle. `port` also builds the
  program itself in Rattle and links that Rust code in as foreign code, so requests and child processes work; five
  applications run this way and matched their Rust builds in our comparisons, except where the math library rounds
  differently (16 of 50 kımıltı examples, 14 of 295 Sculta-TR scripts). The generated Bazel target for it is untested; we linked with
  `scripts/yerel-ikili.py`. A function that takes a closure or a generic stays unlinked. In five applications
  (sixteen crates) 88 to 100% of the function lines are in the core, not counting one crate that is mostly a bridge. All
  sixteen compile in Rattle itself, without proofs, and every one that has unit tests passes them there, the two that call
  Rust through the bridge included. Tests that need the network or a Rust-only library are off there.
- It doesn't write proofs or contracts. Safe code often needs none: five of Tellforge's seven parts (about 17,000 function
  lines) are proved free of undefined behaviour as converted. That says nothing about panics or correct results.
- `check` and the report match names, not types, so they can be wrong in both directions. The
  Rattle compiler has the final word.
- Safe stand-ins for known `unsafe` code are matched by exact text (serde_json 1.0.157, zmij 1.0.23, winnow 1.0.5). Another version is left
  as it is and gets no proved target. The stand-ins are only on in the Rattle build; under rustc they pass the same tests, and
  zmij's prints every `f32` like upstream. All three compile in Rattle and are proved too.
- `bicim` checks its work with rustc: the converted crates pass their own tests and write the same bytes. Of the
  formats, serde_json and toml are compiled and proved in Rattle; the others haven't been tried there. Serializers that hold a borrow and are passed by value (toml's
  `ValueSerializer<'d>`) stay on the slower `dyn` path.
- Proc macros other than `thiserror`, `serde` and `deprecate-until` are not expanded.
- Some things are closed under `rattle` rather than ported (listed per crate in the table above),
  so the Rattle build of a crate can have less API than the Rust build.
- Rattle needs x86-64 Linux and about 16 GB of RAM to build. Proving a crate the size of serde_core needs
  about 28 GB (a 32 GB machine; 16 GB with 16 GB swap is not enough).

## Safety

`pin` and `port` run the crate's build script, and every `cargo check` the tool runs compiles the crate's
build scripts and procedural macros. That is code from the crate, running on your machine with your rights.
Port crates you would build anyway, or do it in a container.

rust2rattle itself sends nothing anywhere: no telemetry, no account. What reaches the network is Cargo
fetching the crate's dependencies, as in any build.

## Contributing

Bug reports with a crate that fails are the most useful thing: the crate name and version are enough to
reproduce it. See [CONTRIBUTING.md](CONTRIBUTING.md).

`cargo test` runs the tool's own tests; `tests/ornek` is a small project with an example of each rule.

## License

[Apache-2.0](LICENSE). Redistributions keep the credit line in [NOTICE](NOTICE), as section 4(d) of the license
asks. The name and logo are covered by [TRADEMARKS.md](TRADEMARKS.md). Rattle is Anthropic's project; rust2rattle
is not made or endorsed by Anthropic.

<p align="center">
  Made by <a href="https://github.com/cykaan">Kaan</a> · built with cumo
</p>
