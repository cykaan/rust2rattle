# Contributing to rust2rattle

Contributions are very welcome! The most wanted ones:

- **Patterns rust-analyzer gets wrong.** If `incelt` keeps trying an extraction that never
  compiles, a filter that skips it up front saves minutes on every run.
- **Rattle rules `uyum` misses.** Anything Rattle's compiler refuses that the check didn't flag,
  with the line and Rattle's message.
- **Projects it splits badly**, with the function and what you expected.
- **Turkish and English** that reads more naturally, in the messages and the guide.

Issues and pull requests can be written in English or Turkish. / *Türkçe de yazabilirsiniz.*

## Build & Test

```bash
cargo fmt --all                            # format
cargo clippy --all-targets -- -D warnings  # lint
cargo test --release                       # tests
cargo run --release -- tests/ornek         # the report on the small example project
python3 scripts/check_local_paths.py       # no paths from your own computer
python3 scripts/check_secrets.py           # no keys or tokens
```

CI runs all of these and scans every commit for secrets.

## Repo Layout

- `src/main.rs`: finding crates and functions, the rules, the report
- `src/kabukla.rs`: `kabukla`, which moves code into shell files
- `src/incelt.rs`: `incelt`, which talks to rust-analyzer, extracts pure code and checks it with cargo
- `src/uyum.rs`: `uyum`, Rattle's rules and library
- `src/dil.rs`, `src/dil_en.tsv`: the output's language. Messages are Turkish in the code, and the table has the
  English for each. A test fails if a new message isn't in it
- `scripts/prove.sh`: a proof with a prebuilt compiler
- `scripts/results.py`: writes `docs/RESULTS.md`; run it when a library is added or changed
- `tests/ornek/`: a small project with every case the report knows
- `docs/`: [the results](docs/RESULTS.md), [what `port` rewrites](docs/REWRITES.md), [the full guide](docs/REHBER.md) (Turkish)

## Five Rules to Keep in Mind

1. **Never leave a project broken.** Whatever a command changes must still build and pass the
   project's tests. If a step can't be sure, it leaves the code as it was.
2. **Same input, same output.** No clocks, no random choices.
3. **Say what you skipped.** A function that isn't moved or extracted gets a reason in the output.
4. **Rattle's own word first.** Rules come from Rattle's documentation and source, with a link.
5. **Small.** One program, no services, nothing to install but rust-analyzer for `incelt`.

## Sending Changes

- **Bug fix or small improvement?** Open a PR with a test that shows it.
- **New rule or filter?** Add the case to `tests/` and say what it changes on a real project.
- **Big new feature?** Open an issue first so we agree on the shape before you build it.
- **Sign off every commit** with `git commit -s` (the
  [Developer Certificate of Origin](https://developercertificate.org/)): it says you have the
  right to send the change under the project's licence. The copyright of your contribution stays
  with you.
- **AI-assisted work is welcome.** You sign off the commits in your own name, so read what you send.
- **Never commit access tokens, passwords or `.env` files.**
- **Third-party code:** say where it comes from and under which licence. It must be permissive
  (MIT, Apache-2.0, BSD, ISC, Zlib and the like), no GPL or AGPL.

## License

Apache-2.0 ([`LICENSE`](LICENSE)), with the credit in [`NOTICE`](NOTICE). Contributions are licensed
the same way. The rust2rattle name and logo are not licensed with the code
([`TRADEMARKS.md`](TRADEMARKS.md)).
