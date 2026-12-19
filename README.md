<p align="center">
  <img src="assets/logo.svg" alt="rust2rattle: a rattlesnake's rattle whose rings turn from rust to clean ivory" width="240">
</p>

<h1 align="center">rust2rattle</h1>

<p align="center"><em>Shed the shell, keep the core.<br>
Every rattle starts with a single ring.</em></p>

<p align="center"><strong>Your Rust project, ready for Rattle.</strong><br>
<b>Rust'tan Rattle'a, kabuğunu soyarak.</b> A small tool that gets a Rust project ready for
<a href="https://github.com/anthropics/rattle">Rattle</a>, Anthropic's Rust-like language whose
programs come with machine-checked proofs. The code that touches the outside world (other
libraries, the browser, the operating system) goes into a thin shell; the pure core stays plain
Rust that Rattle can compile and prove. It also tells you where Rattle will stop, before you have
even built Rattle's compiler.</p>

<p align="center">
  <a href="https://github.com/cykaan/rust2rattle/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/cykaan/rust2rattle/actions/workflows/ci.yml/badge.svg"></a>
  <a href="#license"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
  <a href="#made-in-türkiye"><img alt="Made in Türkiye" src="https://img.shields.io/badge/made%20in-T%C3%BCrkiye-e30a17"></a>
</p>

```sh
rust2rattle port --rattle rattle-tr oyunum/     # all of it in one go, ready for `bazel build`
rust2rattle shell oyunum/                       # move what touches the outside world into shells
rust2rattle thin oyunum/                        # pull the pure maths back out of the shells
rust2rattle check --rattle rattle-tr oyunum/    # what Rattle will refuse, before you build it
rust2rattle bridge oyunum/physics/src/kabuk.rs  # the bridge between a shell and Rattle
```

```text
| Crate   | Fonksiyon | Taşınabilir | Sınır | Dışa bağlı |
|---------|----------:|------------:|------:|-----------:|
| rr_nav  |        48 |          48 |     0 |          0 |
| rr_play |       502 |         494 |     8 |          0 |
| rr_thin |        75 |          40 |    35 |          0 |
```

Every function is either *taşınabilir* (ready for Rattle as it is), *sınır* (in a shell: Rattle
calls it as foreign code and takes its word for it), or *dışa bağlı* (still blocked). The commands
turn the last column into zeros and make the first column as large as it can be. Your code still
builds and behaves exactly as before.

## A real run

Measured on 19 December 2026 on Rustreal, a Rust game engine (11 crates, 40,700 lines, playing in
the browser), release build, two cloud CPU cores:

| What | Result |
| --- | --- |
| The report, all 821 functions | 646 ready for Rattle, 175 blocked, in **0.3 s** |
| `shell` | blocked **175 → 0**: 142 functions moved into shells, in **0.6 s** |
| `thin` | ready **679 → 772**, shell code 9,927 → 9,461 lines, in **46 s** (desktop crates) and **191 s** (browser crates) |
| After both | every crate builds with no warnings, all 229 tests pass, the game checker prints the same, byte for byte |
| In the browser | a 600-frame game (night, rain, a crowd, chasers, 60 falling boxes) on a frozen clock: every screenshot **pixel for pixel** the same as before, in both the WebGL and the wgpu player |
| `check` on the walking crate (2,200 lines) | nothing that Rattle refuses; 15 trig calls whose last bit may differ in Rattle |
| **In Rattle itself** | three of the engine's crates built by Rattle's own compiler: pathfinding and file formats compiled, tested and **proved free of undefined behaviour** with no contracts written; physics compiled and its tests passed through the generated bridge to Rapier; animation compiled and tested on the ported `glam` |
| `port` on the engine (11 crates) | 4 go into Rattle (pathfinding, file formats, physics with its bridge, and animation on the ported `glam`), 7 stay in Rust with the reason (browser players, programs); Bazel builds the Rust side from scratch. In **23 s**, the second run changes nothing |
| On other people's code | `shell --rattle`, then their own tests: **semver** 38/38, **pathfinding** 361/361, **ripgrep** 1,389/1,389 pass, no new warnings. Blocked functions 33 → 0, 105 → 0, 410 → 2; Rattle blockers left 2, 0, 2 (two build scripts, one `repr(C)`, one call inside a macro) |
| Ported libraries | `memchr`, `num-traits`, `glam`, `unicode-ident` and `rustc-hash` changed just enough for Rattle (SIMD and build scripts out, `union` → `enum`, raw-pointer paths swapped for slice-index code under a `rattle` feature), plus a small safe `indexmap` written for Rattle on std's `HashMap`. Their own tests pass in Rust both ways. In Rattle all of them compile, all but unicode-ident (no tests of its own) pass their tests, and **memchr, num-traits, glam, indexmap and rustc-hash are proved free of undefined behaviour**. `port` links them into Bazel by itself |
| **regex** in Rattle | The full regex stack is about 156,000 lines with 200+ `unsafe` in aho-corasick, so the port is regex-lite (same authors, same API, no dependencies, no `unsafe`) under the name `regex`, given to a project with `[patch.crates-io]`. It compiles, its tests pass and it is **proved free of undefined behaviour** in Rattle. Rattle can't index `Captures` by `str` yet, so `port` rewrites a crate's `&caps[1]` and `&caps["name"]` into `caps.get(1)` / `caps.name("name")`, which both regexes have. env_filter (env_logger's filter) passes 51/51 on it. No `regex::bytes`, no `RegexSet`, no `\p{..}` classes |
| ripgrep's `grep_matcher` in Rattle | `port` closes its `Index` impls on `[u8]` for Rattle and rewrites the crate's own uses; on the ported memchr it compiles, its tests pass, and it is **proved free of undefined behaviour** |
| **pathfinding** (a popular crate, 361 tests) | `port` opens its two proc macros, gives one `const fn` a twin, skips one test module that needs itertools, and puts it into Rattle **whole, with no shell and no bridge**. Two functions got a hand-written loop version for Rattle. In Rattle it compiles and its tests pass; the proof goes through everything except 5 calls into one module whose `impl` has `for<'a>` bounds, which `check` now flags. In Rust: 361/361, and 357/357 in the Rattle-like build |
| `bridge` on the physics shell (Rapier) | 10 functions bridged, none left to write by hand; 300 steps of 60 falling boxes come out **bit for bit** the same through the bridge |

## What it does

- **Tells you where you stand.** For every function: does it call another library, use a macro
  Rattle doesn't have, or call something that does? Libraries you have already
  ported (`--var glam`) don't count.
- **Puts the outside world in a shell.** `shell` moves each function, type and `impl` that
  touches another library into `<file>_kabuk.rs` beside it, with its comments. Callers stay where
  they are and become ready for Rattle. The two files see each other as before, so the project
  builds unchanged. In Rattle the shell is foreign code whose contract is taken as given.
- **Takes the maths back.** `thin` finds the pure lines inside the shell's functions (runs of
  statements, loop and `match` bodies, long expressions in a call) and has
  [rust-analyzer](https://rust-analyzer.github.io) extract them into functions of their own, so
  the types are right. Each one that is truly pure goes back to the main file.
- **Never leaves you broken.** After each crate it runs `cargo check` with default and with all
  features. If an extracted piece doesn't compile, the error is traced to that piece, the piece is
  left out, and the crate is thinned again. What is left always builds. Pieces under `#[cfg]` take
  the guard with them.
- **Reads Rattle's own rules.** `check` reads what Rattle's documentation says it lacks
  (`static mut`, `union`, `repr(C)`, `asm!`, `include_bytes!`, procedural macros, `build.rs`,
  starting processes) and every method name against Rattle's library, 4,000 functions and more. It
  also notes where Rattle's maths rounds differently from Rust's, and what will compile but need a
  hand-written proof: raw pointers, `for<'a>` bounds and the hidden one in `Fn(&T)`.
- **Opens procedural macros.** Rattle has none. `expand` (and `port`) turns `thiserror`'s
  `#[derive(Error)]` into the `Display`, `Error` and `From` impls it would generate, and
  `#[deprecate_until]` into `#[deprecated]`, then drops the two dependencies. The result is plain
  Rust, the same in both builds.
- **Closes for Rattle only what Rattle can't do yet.** Under a `rattle` feature, so the Rust build
  is untouched: a `const fn` that calls something Rattle's library doesn't have as `const` gets a
  non-`const` twin; a test module that needs a test-only library Rattle doesn't have (such as
  itertools) is skipped; an impl of another crate's trait on a slice is closed and the crate's own
  uses are rewritten.
- **One command.** `port` runs every step in order: shell, thin, check, bridge, then
  `cargo check` on each bridged crate (normal and through the bridge), and writes the Bazel files
  Rattle builds with: a `MODULE.bazel` that points at your Rattle checkout and fetches the shells'
  crates.io libraries, and a `BUILD.bazel` per crate with a Rattle library, its tests, a proved
  variant for crates with no shell, and the Rust side for the shells. Crates that can't go into
  Rattle yet stay in Rust, each with the reason. Run it twice, nothing changes; Bazel files you
  wrote by hand are never overwritten.
- **Knows what Rattle knows.** With `--rattle` (and always in `port`), a method or function that
  is neither in your project nor in Rattle's library counts as outside code, so a call like
  `map.get_index(i)` on another library's type goes into the shell too, even though the tool
  reads names and not types.
- **Builds the bridge.** Rattle keeps the shell in Rust and calls it across a foreign-function
  boundary that takes only numbers, slices, text and opaque types. `bridge` reads the shell and
  writes all three sides: the Rust functions Rattle calls, their `extern "Rust"` declaration, and a
  Rattle-side file with the shell's own interface, so the core doesn't change. Arrays become slices,
  returned arrays and tuples become output slices, `Result` becomes an opaque result, `Copy`
  handles become numbers. Anything else is marked for a hand-written version and still builds.
- **Same input, same output.** Run it twice, get the same files.

## Commands

```text
rust2rattle port --rattle <rattle checkout> <project>       everything below, then the Bazel files
rust2rattle <project>                                       the report, as Markdown
rust2rattle shell <project>                                 move what touches the outside into shells
rust2rattle thin <project>                                  pull pure code back (desktop crates)
rust2rattle thin --target wasm32-unknown-unknown <project>  the same, for browser crates
rust2rattle check --rattle <rattle checkout> <project>      what Rattle will refuse
rust2rattle bridge <shell.rs>                               the bridge between that shell and Rattle
rust2rattle expand <project>                                open thiserror and deprecate-until into plain Rust
```

Every command also answers to its Turkish name: `çevir`, `kabukla`, `incelt`, `uyum`, `kopru`, `aç`
(and `--hedef`, `--var`, `--inceltme` for `--no-thin`). `--ported glam,...` names libraries already ported to Rattle. Every rule, option and number is in
[the full guide](docs/REHBER.md) (Turkish).

## What it won't do

- **It doesn't compile to Rattle or write proofs.** It gets your code ready; Rattle's compiler and
  its proof assistant, AnTT, do the rest.
- **It doesn't redesign your code.** It splits code where it already is. The same engine split by
  hand, with a few types redesigned, reached 884 ready functions; the tool reaches 772.
- **The report and `check` go by names.** They don't know which type a method is called on, so a
  method of the same name elsewhere can hide one. Rattle's compiler has the final word.
- **It doesn't enter closures** and leaves a line that holds a value of another library's type.
- **Rattle itself is a research preview.** It runs on x86-64 Linux and needs 16 GB of memory to
  build. See [its README](https://github.com/anthropics/rattle).

If it splits something wrong in your project, [open an issue](https://github.com/cykaan/rust2rattle/issues/new)
with the function. Patterns that rust-analyzer gets wrong, and Rattle rules that `check` misses,
are the most welcome contributions of all ([CONTRIBUTING.md](CONTRIBUTING.md)).

## Install

```sh
cargo install --git https://github.com/cykaan/rust2rattle
```

`thin` also needs rust-analyzer and the standard library's source:
`rustup component add rust-analyzer rust-src`. `check` needs a checkout of
[Rattle](https://github.com/anthropics/rattle) or [rattle-tr](https://github.com/cykaan/rattle-tr).
Everything else is one small program, about 5 MB.

## Standing on

[Rattle](https://github.com/anthropics/rattle) by Anthropic, the reason this exists.
[rust-analyzer](https://rust-analyzer.github.io), which does the hard part of `thin`, and
[syn](https://github.com/dtolnay/syn), which reads the code. [C2Rust](https://github.com/immunant/c2rust)
and [Charon](https://github.com/AeneasVerif/charon) with [Aeneas](https://github.com/AeneasVerif/aeneas),
which showed that moving real code into a safer world can be a tool, one step at a time. And the
old idea of a functional core in an imperative shell, which is all a shell here is.

## Made in Türkiye

Made in Türkiye 🇹🇷 by [Kaan](https://github.com/cykaan) ([@themightybok](https://x.com/themightybok)),
who also makes [Fl0wers](https://github.com/cykaan/fl0wers) (real cities as game levels),
[kımıltı](https://github.com/cykaan/kimilti) (motion for `.glb` scenes) and
[Sculta-TR](https://github.com/cykaan/sculta-tr) (3D modelling for agents, Turkish first).

The code it rewrites stays yours. Unlike Fl0wers and kımıltı, **credit is required** when you
ship rust2rattle itself or a work made from its code: keep the line in [NOTICE](NOTICE)
("rust2rattle, created by Kaan, github.com/cykaan") in your NOTICE file, your documentation or
your about screen.

## License

[Apache-2.0](LICENSE), with the credit in [NOTICE](NOTICE) that section 4(d) asks every
redistribution to keep. Use it in any project, open or closed. The rust2rattle name and logo are
not licensed with the code ([TRADEMARKS.md](TRADEMARKS.md)).

© 2026 Kaan and the rust2rattle contributors.
