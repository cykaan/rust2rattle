#!/bin/bash
# Prove a crate in Rattle without building Rattle's compiler, which takes hours.
#
#   scripts/prove.sh strsim           a library from rattle-tr/kutuphaneler
#   scripts/prove.sh path/to/crate    a crate that `rust2rattle port` has converted
#   scripts/prove.sh --tests strsim   its unit tests are proved too
#   scripts/prove.sh --close path     switch off what can't be proved, one round after another, and prove the rest
#
# It downloads a prebuilt compiler (150 MB), checks its SHA-256, and fetches the library's sources from GitHub. All of
# it goes to ~/.cache/rust2rattle (RUST2RATTLE_CACHE): 2 GB, and about 0.5 GB more for each dependency while a proof
# runs. Needs x86-64 Linux, git, curl, zstd and python3.
# On two cores the first proof took half a minute, download included. Most crates need 2 to 4 GB of memory; serde_core needs about 28.
set -euo pipefail

NAME=prover-2026-12-30
REPO=cykaan/rattle-tr
COMMIT=5fd9d57929e190dc74830052f1aaf3fb83b5c5e6
SHA=aadc27139b9ebd4e7d6a6ab271c046ec83e5278663954ef78a52b9b5ed58f665

tests=()
close=
while :; do
  case "${1:-}" in
    --tests) tests=(--testli) ;;
    --close) close=1 ;;
    *) break ;;
  esac
  shift
done
if [ $# -ne 1 ] || [ "$1" = -h ] || [ "$1" = --help ]; then
  sed -n '2,/^set /{/^set /!s/^# \{0,1\}//p}' "$0"
  exit 2
fi
if [ "$(uname -sm)" != "Linux x86_64" ]; then
  echo "prove.sh: Rattle runs only on x86-64 Linux" >&2
  exit 2
fi
for tool in git curl zstd python3 sha256sum; do
  command -v "$tool" > /dev/null || { echo "prove.sh: needs $tool" >&2; exit 2; }
done

here=$(cd "$(dirname "$0")" && pwd)
if [ -n "$close" ]; then
  tool=${RUST2RATTLE:-$here/../target/release/rust2rattle}
  [ -x "$tool" ] || tool=$(command -v rust2rattle) || { echo "prove.sh: --close needs rust2rattle (cargo install --path $here/..)" >&2; exit 2; }
fi
# The checksum is in the name, so that a new package doesn't go on using what an older one left. Older ones can be deleted.
cache=${RUST2RATTLE_CACHE:-$HOME/.cache/rust2rattle}/$NAME-${SHA:0:12}
mkdir -p "$cache"
if [ "$(df -Pk "$cache" | awk 'NR == 2 { print $4 }')" -lt 5000000 ]; then
  echo "prove.sh: under 5 GB free in $cache; a proof that runs out of space fails" >&2
fi

if [ ! -e "$cache/ready" ]; then
  package=${RATTLE_PROVER:-$cache/rattle-prover.tar.zst}
  if [ ! -e "$package" ]; then
    echo "downloading the compiler ..."
    raw=https://raw.githubusercontent.com/$REPO/$NAME/rattle-prover.tar.zst
    curl -fL --progress-bar "$raw.0" "$raw.1" > "$package.part"
    mv "$package.part" "$package"
  fi
  echo "$SHA  $package" | sha256sum --check --quiet || { echo "prove.sh: $package is damaged; delete it and run this again" >&2; exit 1; }
  zstd -dqc "$package" | tar x -C "$cache"

  echo "fetching the sources ..."
  rm -rf "$cache/rattle-tr"
  git init -q "$cache/rattle-tr"
  (
    cd "$cache/rattle-tr"
    git remote add origin "https://github.com/$REPO"
    git sparse-checkout set rattle/library rattle/logic rattle/third_party rattle/antt antt/lib antt/port antt/third_party kutuphaneler
    git fetch -q --depth 1 --filter=blob:none origin "$COMMIT"
    git -c advice.detachedHead=false checkout -q FETCH_HEAD
  )
  sed -i "s|@CACHE@|$cache|" "$cache/rattle-prover/kanit/secenekler"
  touch "$cache/ready"
  [ -n "${RATTLE_PROVER:-}" ] || rm -f "$package"
fi

registry=$cache/rattle-tr/kutuphaneler
crate=$1
if [ ! -d "$crate" ] && [ -d "$registry/$crate" ]; then
  crate=$registry/$crate
fi
if [ ! -e "$crate/BUILD.bazel" ]; then
  echo "prove.sh: no library called \`$1\`, and no converted crate there (run \`rust2rattle port\` on it first)" >&2
  exit 2
fi
if ! grep -q '\.kanitli"' "$crate/BUILD.bazel"; then
  # `port` writes no proved target for a crate with raw pointers, whose proof has to be written by hand.
  tests+=(--zorla)
fi
export TMPDIR=${TMPDIR:-/tmp}
# What a proof leaves behind, about 0.5 GB for each library, takes only seconds to make again.
trap 'rm -rf "$cache/rattle-prover/onbellek" "$cache/registry"' EXIT

prove() {
  if [ -z "$close" ]; then
    attempt "$@"
    return
  fi
  local out places
  for _ in $(seq 40); do
    if out=$(attempt "$@"); then
      local off all left
      left=$("$tool" close "$1" --count || true)
      IFS='/ ' read -r off all _ <<< "$left"
      if [ "$off" -gt 0 ] && [ $((off * 2)) -gt "$all" ]; then
        echo "$(basename "$1"): NOT proved in any useful sense: $left, over half of it"
        return 1
      fi
      echo "$out"
      echo "  $left"
      return 0
    fi
    # `  src/lib.rs:12:5 | why` in this crate; a path elsewhere is another library's.
    places=$(sed -nE 's/^  ([^/ |][^ |]*:[0-9]+):[0-9]+ \| (.*)/\1 \2/p' <<< "$out")
    if [ -z "$places" ] || ! "$tool" close "$1" <<< "$places" > "$cache/closed" 2>&1; then
      echo "$out"
      return 1
    fi
    sed -nE 's/^partial: /  off: /p' "$cache/closed"
  done
  return 1
}

attempt() {
  python3 "$here/yerel-rattle.py" --kanit --en "${@:2}" --derleyici "$cache/rattle-prover" \
    --rattle "$cache/rattle-tr/rattle" --kayit "$registry" "$1"
}

failed=0
if [ -d "$crate/rattle-deps/kutuphaneler" ]; then
  # `port --deps` left the libraries it ported there; they stand next to the ones from rattle-tr, and are proved first.
  mkdir -p "$cache/registry/kutuphaneler"
  ln -sfn "$registry"/* "$cache/registry/kutuphaneler/"
  deps=$(cd "$crate" && pwd)/rattle-deps
  mapfile -t own < "$deps/order"
  for dep in "${own[@]}"; do
    ln -sfn "$deps/kutuphaneler/$dep" "$cache/registry/kutuphaneler/"
  done
  registry=$cache/registry/kutuphaneler
  for dep in "${own[@]}"; do
    echo "proving $dep, which $1 uses ..."
    force=()
    grep -q '\.kanitli"' "$registry/$dep/BUILD.bazel" || force=(--zorla)
    prove "$registry/$dep" "${force[@]}" || failed=1
  done
fi
echo "proving $1 ..."
if ! prove "$crate" "${tests[@]}"; then
  echo "Not proved. That doesn't have to mean a bug: raw pointers, for one, need a proof written by hand."
  exit 1
fi
if [ $failed = 1 ]; then
  echo "$1 is proved only if the libraries above that weren't proved keep to their contracts."
  exit 1
fi
if grep -q 'rust_deps' "$crate/BUILD.bazel"; then
  echo "Code that calls the outside stays in Rust (*_kabuk.rs); it is assumed to be sound, not proved."
fi
echo "Proved means free of undefined behaviour. It says nothing about panics or right answers."
