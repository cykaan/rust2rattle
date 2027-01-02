<p align="center">
  <img src="assets/logo.svg" alt="rust2rattle logo" width="160">
</p>

<h1 align="center">rust2rattle</h1>

<p align="center"><b>Take a Rust crate to <a href="https://github.com/anthropics/rattle">Rattle</a>, Anthropic's Rust-like language whose compiler checks proofs.</b></p>

<p align="center">
  <a href="#prove-something">Prove something</a> ·
  <a href="#what-has-been-proved">Results</a> ·
  <a href="#port-your-crate">Port your crate</a> ·
  <a href="#before-you-trust-it">Before you trust it</a> ·
  <a href="docs/REWRITES.md">How it works</a>
</p>

Rattle takes a large part of Rust, and its prover can show that safe code has no undefined behaviour without you
writing a proof. But it has no procedural macros, build scripts or `union`, and a smaller standard library, so most
crates don't compile there as they are. rust2rattle makes the mechanical edits and leaves the Rust build alone:
what is only for Rattle sits behind `cfg(feature = "rattle")`.

It is an experiment on top of a research preview. Expect it to fail on some crates.

## Prove something

This needs x86-64 Linux, `git`, `curl`, `zstd` and `python3`. It downloads a prebuilt compiler (150 MB) into
`~/.cache/rust2rattle`, because building Rattle takes hours.

```console
$ git clone https://github.com/cykaan/rust2rattle && cd rust2rattle
$ scripts/prove.sh strsim
strsim: PROVED (26 s)
Proved means free of undefined behaviour. It says nothing about panics or right answers.
```

Now a function with an off-by-one, after `rust2rattle port`:

```rust
pub fn at(items: &[u32], index: usize) -> u32 {
    if index <= items.len() {
        unsafe { *items.as_ptr().add(index) }
    } else {
        0
    }
}
```

```console
$ scripts/prove.sh path/to/crate
crate: NOT proved (16 s)
  src/lib.rs:4:19 | no rule proves this statement: this makes or follows a raw pointer
```

With `<` it would be fine, and Rattle would still say no: a raw pointer needs a proof written by hand. With
`items[index]` it is proved.

## What has been proved

106 crates from crates.io have a proved build in
[rattle-tr/kutuphaneler](https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler). For more than half of them
that is **not the code you use today**: where the original relies on `unsafe`, the Rattle build often has something safer
and slower in its place.

| What was proved | Crates | Such as |
| --- | ---: | --- |
| The published code, no line added | 15 | `regex-syntax`, `png`, `rustc-hash`, `strsim`, `clap` |
| Small edits, up to 2% of the lines | 31 | `aho-corasick`, `itertools`, `quick-xml`, `log`, `base64` |
| Parts replaced | 60 | `bytes`, `serde`, `hashbrown`, `syn`, `once_cell` |

`bytes`, for one, is an `Arc<Vec<u8>>` and a range there, and hashbrown's table is a `Vec`. Their proofs say nothing about
the `unsafe` code in the originals. [docs/RESULTS.md](docs/RESULTS.md) has every crate, how many lines changed and what
is different. `scripts/results.py` makes it from the two sources, so you can check it.

With the compiler that `prove.sh` downloads, 90 of the 105 crates there at the time were proved again in one run, on a machine with 8 GB of
memory. The other 15 need `serde_core` or `typenum`, which are too big for it; they were proved earlier on bigger
machines.

## Port your crate

```sh
cargo install --git https://github.com/cykaan/rust2rattle
git clone --depth 1 https://github.com/cykaan/rattle-tr
```

```sh
rust2rattle port --auto --rattle rattle-tr my-crate   # edits the folder in place, so commit first
scripts/prove.sh --close my-crate
```

`port --auto` also downloads and ports the libraries your crate uses that aren't among the ones above; they go to
`my-crate/rattle-deps`. `prove.sh --close` then proves each of them and your crate. Where the prover gets stuck, it
switches that function off in the Rattle build, with whatever calls it, and goes on. It lists everything it switched
off, says how many functions are left, and fails if fewer than half are. Your Rust build keeps all of them.

**How well does it do?** On most crates, not well yet. We ran it once on 20 crates picked at random from the 2,000 most
downloaded, with no edit by hand and no fix to the tool in between: 3 were proved with their purpose intact. On an earlier 20,
whose problems we had fixed as we saw them, it was 10, among them `sea-query` (33,000 lines, 83% of its functions).
[docs/SAMPLE.md](docs/SAMPLE.md) has all 40, and why the rest failed. It works best on safe code. Containers and locks built on raw pointers mostly
end up switched off, and code that calls the operating system or C stays in Rust, assumed rather than proved.

To look before you port, or to choose the steps yourself, see `rust2rattle check` and `rust2rattle --help`.

`thin`, one of the steps, uses rust-analyzer: `rustup component add rust-analyzer rust-src`, or pass `--no-thin`.
`pin` and `port` run the crate's build script, and `cargo check` compiles its macros. Only port crates that you would
build anyway.

## Before you trust it

- **Proved is a narrow word.** It means no undefined behaviour, as long as callers are safe code. A proved crate can
  still panic or give a wrong answer.
- **The compiler is a fork.** [rattle-tr](https://github.com/cykaan/rattle-tr) changes about 9,000 lines of Rattle's
  compiler, logic and library, since many crates need more than the release accepts. The kernel that checks proofs is
  unchanged. The front end and the code that writes down what is to be proved did change, and
  [Rattle trusts those](https://github.com/anthropics/rattle/blob/main/rattle/docs/THREAT_MODEL.md#what-is-trusted).
- **Rattle isn't audited**, and its authors list known holes.
- **Nobody outside this project has reviewed it.** If you find a crate whose Rattle build behaves differently from the
  original in a way that RESULTS.md doesn't mention, please open an issue.
- The prebuilt compiler is a binary from us. `prove.sh` names the commit it was built from, if you would rather build it.

Other limits: it writes no contracts or proofs for raw pointers, code that calls an outside library stays in Rust behind a bridge, and
`check` matches names, not types, so it can be wrong both ways. serde_core's proof needs about 28 GB of memory; most
crates need 2 to 4.

## Contributing

The most useful report is a crate that fails: its name and version are enough. See [CONTRIBUTING.md](CONTRIBUTING.md).
There is a longer guide in Turkish, [docs/REHBER.md](docs/REHBER.md); `--tr` gives the reports in Turkish.

[Apache-2.0](LICENSE). The name and logo are covered by [TRADEMARKS.md](TRADEMARKS.md). Rattle is Anthropic's project;
this one is not made or endorsed by Anthropic.

<p align="center">
  Made by <a href="https://github.com/cykaan">Kaan</a> · built with cumo
</p>
