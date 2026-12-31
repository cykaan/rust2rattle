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

## A second twenty, with the tool left alone

On 31 December we took the next 20 crates of the same shuffled list, wrote the list and the rule down first, and ran
`port --auto` and `prove.sh --close` once with the tool as it was (`bc8d98e`). Nothing was fixed in between, so **this is
the number to expect for a crate that we haven't seen**:

- **3 of 20 are proved with their purpose intact:** gix-features, hex-literal and unicode-ccc.
- 2 more pass our rule (at most half switched off), but what people use them for is among the parts that are off.
- 1 is proved itself, but a library under it isn't.
- 14 are not proved.

| Crate | Result | Off |
| --- | --- | ---: |
| gix-features 0.50.0 | proved, with `gix-trace`; code that calls the system is assumed | 2 of 117 |
| hex-literal 1.1.0 | proved | 0 of 4 |
| unicode-ccc 0.4.0 | proved | 0 of 1 |
| munge 0.4.7 | proved in name only: its helpers are, but the `munge!` macro is off | 15 of 40 |
| tikv-jemallocator 0.8.0 | proved in name only: the allocator itself is off | 6 of 20 |
| graphql-parser 0.4.1 | itself proved, but `combine`, which it is built on, is mostly off | 64 of 175 |
| rustybuzz 0.20.1 | not finished: its seven new libraries are proved, but it needs `serde_core`, too big for 8 GB of memory | |
| fallible-iterator 0.3.0 | not finished: no answer within an hour | |
| google-cloud-gax 1.16.0 | not finished: porting its 24 libraries took over 40 minutes | |
| value-bag-sval2 1.14.1 | no: it only re-exports `sval`, which is mostly off | 0 of 0 |
| cmake 0.1.58 | no: over half is off, since Rattle has no `Command` | 35 of 52 |
| same-file 1.0.6 | no: our bug, on trait objects written without `dyn` | |
| rustc-demangle 0.1.28 | no: our bug, an edit that broke a macro | |
| block 0.1.6 | no: our bug, the published crate names a test crate that isn't published | |
| cranelift-codegen-shared 0.139.1 | no: needs Rust 1.98, and we had 1.97 | |
| dbus 0.9.12 | no: needs the C library `dbus-1`, which we didn't have | |
| memmap2 0.9.12 | no: maps memory through the system | |
| polling 3.12.0 | no: waits for events through the system | |
| psm 0.1.32 | no: assembly, built by a build script | |
| smithay-clipboard 0.7.3 | no: talks to Wayland | |

If we fix those bugs, this table stays as it is.
