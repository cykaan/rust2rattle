#!/usr/bin/env python3
"""Writes docs/RESULTS.md: how far each proved library is from the crate on crates.io.

  results.py <rattle-tr checkout>

It downloads each published crate, drops comments and blank lines, and compares the lines of src/ as a bag. A line that
only one side has is added or gone; `cfg` and other attribute lines are counted apart, since they switch code off
rather than change it. What a number can't say is in results-notes.tsv.
"""
import collections, os, re, subprocess, sys, tempfile, tomllib

HERE = os.path.dirname(os.path.realpath(__file__))
LIBS = os.path.join(sys.argv[1], 'kutuphaneler')
SITE = 'https://github.com/cykaan/rattle-tr/tree/main/kutuphaneler'
RENAMED = {'regex-lite': ('regex-lite', '0.1.9')}
NOT_THE_CRATE = {'indexmap'}
PARTIAL = {'winnow', 'unicode-bidi'}  # most of the crate is switched off, whatever the numbers say
FEW = 2.0  # percent


def lines(folder):
    code, attributes = collections.Counter(), collections.Counter()
    for root, _, files in os.walk(folder):
        for name in files:
            if not name.endswith('.rs'):
                continue
            text = re.sub(r'/\*.*?\*/', '', open(os.path.join(root, name), errors='replace').read(), flags=re.S)
            for line in text.split('\n'):
                line = ' '.join(re.sub(r'(^|\s)//.*$', '', line).split())
                if re.fullmatch(r'#!?\[.*\]?,?', line):
                    attributes[line] += 1
                elif re.search(r'\w', line):
                    code[line] += 1
    return code, attributes


def main():
    notes = dict(l.rstrip('\n').split('\t') for l in open(os.path.join(HERE, 'results-notes.tsv')))
    rows, work = [], tempfile.mkdtemp()
    for folder in sorted(os.listdir(LIBS)):
        path = os.path.join(LIBS, folder)
        if not os.path.isfile(os.path.join(path, 'BUILD.bazel')):
            continue
        if f'.kanitli"' not in open(os.path.join(path, 'BUILD.bazel')).read():
            sys.exit(f'{folder} has no proved target')
        if folder in NOT_THE_CRATE:
            continue
        package = tomllib.load(open(os.path.join(path, 'Cargo.toml'), 'rb'))['package']
        name, version = RENAMED.get(folder) or (package['name'], package['version'])
        archive = os.path.join(work, 'x.crate')
        subprocess.run(['curl', '-sSfL', '-o', archive, f'https://static.crates.io/crates/{name}/{name}-{version}.crate'], check=True)
        subprocess.run(['tar', 'xzf', archive, '-C', work], check=True)
        (old, _), (new, marks) = lines(f'{work}/{name}-{version}/src'), lines(f'{path}/src')
        old_marks = lines(f'{work}/{name}-{version}/src')[1]
        count = lambda c: sum(c.values())
        total = max(1, count(old))
        added, gone = count(new - old), count(old - new)
        rows.append((folder, version.split('+')[0], count(old), added, gone, count(marks - old_marks), 100 * max(added, gone) / total))
    same = [r for r in rows if r[3] == 0 and r[0] not in PARTIAL]
    few = [r for r in rows if r[3] and r[6] <= FEW and r[0] not in PARTIAL]
    more = [r for r in rows if r[3] and r[6] > FEW or r[0] in PARTIAL]

    def table(rows):
        out = ['| Crate | Version | Lines | Added | Gone | `cfg` lines | What differs in the proved build |', '| --- | --- | ---: | ---: | ---: | ---: | --- |']
        for name, version, total, added, gone, marks, _ in rows:
            out.append(f'| [{name}]({SITE}/{name}) | {version} | {total:,} | {added:,} | {gone:,} | {marks:,} | {notes.pop(name, "")} |')
        return '\n'.join(out)

    a, b, c = table(same), table(few), table(sorted(more, key=lambda r: r[6]))
    page = f"""# Results

{len(rows)} published crates have a proved build in [rattle-tr/kutuphaneler]({SITE}). **Proved** means that Rattle's
checker accepted a proof that the crate has no undefined behaviour, as long as its callers are safe code. It says nothing
about panics or right answers, and nobody outside this project has reviewed the ports.

The proved build isn't always the code on crates.io. Rattle lacks some of Rust, and raw pointers need proofs written by
hand, so many crates have parts switched off or replaced there. `cargo build` without the `rattle` feature doesn't see
those parts. This page sorts the crates by how much of `src/` changed:

| | Crates |
| --- | ---: |
| [The published code](#the-published-code): no line of code added | {len(same)} |
| [Small edits](#small-edits): up to {FEW:.0f}% of the lines added or gone | {len(few)} |
| [Parts replaced](#parts-replaced): more than that, or most of the crate is off | {len(more)} |

*Lines* are lines of code in the published `src/`, tests included. *Added* and *gone* count the lines that only one side
has, so an edited line counts in both. *`cfg` lines* are attributes, which mostly switch code off. `scripts/results.py`
makes these tables; each folder's `BENIOKU.md` (Turkish) says which tests ran. `scripts/prove.sh <crate>` runs a proof.

On 30 December 2026, `prove.sh` proved 88 of the 103 crates of that day in one run with the prebuilt compiler, half of them in 40 seconds
or less, on a machine with 8 GB of memory. The other 15 need `serde_core` or `typenum`, which don't fit there: block-buffer,
crypto-common, digest, hybrid-array, idna, serde, serde_core, serde_json, serde_spanned, sha2, smallvec, toml,
toml_datetime, typenum and url. Those were proved earlier on bigger machines, some with older versions of the fork.

## The published code

{a}

## Small edits

{b}

## Parts replaced

What you get here is a crate with the same interface, not a proof of the original's `unsafe` code.

{c}

## Not counted

- **indexmap** is in the folder, but it is {notes.pop('indexmap').split(': ', 1)[1]}.
- **lock_api** needs the address of a `?Sized` value, and **errno** is only calls into libc. Neither compiles in Rattle.
- **fastrand** and **cpufeatures** compile there and have no proof.
"""
    if notes:
        sys.exit(f'notes for no library: {", ".join(notes)}')
    open(os.path.join(HERE, '..', 'docs', 'RESULTS.md'), 'w').write(page)
    print(len(rows), 'crates:', len(same), len(few), len(more))


main()
