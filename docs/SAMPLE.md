# Twenty crates that we hadn't touched

On 30 December 2026 we took the 2,000 most downloaded crates on crates.io, shuffled them with a fixed seed, and kept the
first 20 that weren't in rattle-tr already, weren't procedural macros and didn't link a C library. Then we ran

```sh
rust2rattle port --partial --deps --rattle rattle-tr <crate>
scripts/prove.sh --close <crate>
```

on each, with no edit by hand. The first time, before `--deps` and `--close` existed, 3 of the 20 were proved. We fixed
what we saw go wrong and ran them again, so **the tool has been tuned on this sample**: expect it to do worse on yours. On 31 December
`emath` and `maybe-owned` were run again after two more fixes.

*Off* counts the functions that are switched off in the Rattle build, tests and other platforms left out. Functions that a
macro makes aren't counted. "Proved" says that what is left has no undefined behaviour, and nothing about what is off.

| Crate | Result | Off |
| --- | --- | ---: |
| built 0.9.0 | proved | 0 of 45 |
| byte-tools 0.3.1 | proved; its three `unsafe` blocks became checked slice operations under Rattle | 0 of 3 |
| fs_extra 1.3.0 | proved | 0 of 49 |
| humansize 2.1.3 | proved, with `libm` | 0 of 26 |
| nohash-hasher 0.2.0 | proved | 0 of 30 |
| emath 0.38.1 | proved | 0 of 399 |
| swc_visit 3.0.0 | proved | 3 of 36 |
| maybe-owned 0.3.4 | proved; the 2 have a version for Rattle, also proved, that asks for `Clone` instead of `ToOwned<Owned = T>` | 2 of 14 |
| sea-query 1.0.2 | proved | 256 of 1540 |
| thread-id 5.1.0 | proved, but all it does is one call to the system, and that call is assumed | 1 of 5 |
| wezterm-color-types 0.3.0 | itself proved (4 of 76 off), but two of the eight libraries it uses kept under half of their functions | |
| prodash 31.0.1 | no: over half is off, mostly for `parking_lot` | 199 of 359 |
| rusticata-macros 5.0.0 | no: over half of `nom` is off (a limit of the prover on generic members of traits) | 10 of 17 |
| servo_arc 0.7.0 | no: an `Arc` made of raw pointers | 76 of 83 |
| aws-smithy-types 1.10.1 | no: over half is off; four of the nine libraries that ported kept under half as well | 451 of 859 |
| core-graphics-types 0.2.0 | no: only for macOS | |
| rfd 0.18.0 | no: opens windows through the system | |
| safetensors 0.8.0 | not tried: needs serde | |
| typetag 0.2.23 | not tried: needs serde | |
| wezterm-input-types 0.1.0 | ported; proof not tried: needs serde | |
