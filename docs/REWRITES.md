# What `port` rewrites

Every change sits behind `cfg(feature = "rattle")` or means the same in Rust, and `port` runs `cargo check` after each
step. A change that breaks it is put back. [RESULTS.md](RESULTS.md) says how much of this each library needed.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/how-it-works-dark.svg">
    <img src="assets/how-it-works-light.svg" width="880" alt="check, then expand and pin, then cast and shell, then port, then Rattle compiles, tests and proves; cargo check runs after every step">
  </picture>
</p>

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

## Single rules and scripts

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
`rust2rattle kural esanli` runs `#[tokio::test]` functions in Rattle as plain tests, on a small polling loop with the
few `futures_util` helpers that they use. `rust2rattle kural son` marks a trait's provided methods `final` in Rattle
when a blanket impl means that nothing can override them, since the prover needs that for a bound like `F: Future`.
http-body-util is proved with its tests this way and is in the registry, and so is a crate that uses it. A method that
rewrites `self` through raw memory (itertools' `insert_left`) stays out of the proved target, with its callers.

`rust2rattle kural karma` swaps hashbrown's raw memory table, in Rattle only, for a table in safe code
(`src/sablon/karma_tablo.rs`), and rewrites each place where `map`, `set`, `table` and `raw_entry` reach into it. The Rust
code stays. The safe table also compiles as Rust, so hashbrown's own tests run on it. hashbrown is proved this way, which
says nothing of the original table's `unsafe` code.

`indexmap` is the published crate, ported by these rules with `port --kismi`:

- `kural zarf`: `Slice` wraps `[Bucket<K, V>]` in an unsized struct, which Rattle doesn't have. Calls that the crate makes
  through it go to the element type instead; the `Slice` API itself is off.
- `kural cikar`: `get_disjoint_mut` splits the slice in order and `extract_if` takes the tail out with `split_off`, both
  without raw pointers. 800,000 random operations gave the same results as the original.
- `kural arama`: tests write `map.get(&"x")`, since a type parameter can't be `str`.
- A `clone` written with `clone_from` keeps calling the crate's own version. Rattle's default `clone_from` calls `clone`,
  so without this rule the two would call each other until the stack ran out.

`scripts/kayit-dene.sh <rattle-tr> <list> <out>` ports every crate in a list (`scripts/kayit-listesi.txt`) and runs
`bazel test //...` in real Rattle, then writes a summary (`ozet.txt`) and the first errors with locations
(`hatalar.txt`). Rust checks don't see everything Rattle rejects, so a crate goes into the rattle-tr registry only
after this passes. `scripts/sunucu-baslat.sh` is what a build server runs at boot.
