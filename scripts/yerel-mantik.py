#!/usr/bin/env python3
"""Kanıt için gereken ortak parçaları (denetlenmiş mantık, std'nin sözleşmeleri) yerelde bir kez üretir.

  yerel-mantik.py <rattle kaynağı> <derleyici dizini>

Kaynak, derleyiciyle aynı commit'ten olmalı: derleyici mantık kütüphanelerinin özetini bilir. Çıktı <derleyici>/kanit/.
Sonra `yerel-rattle.py <crate> --kanit` çalışır.
"""
import hashlib, os, re, subprocess, sys, time
KAY, DER = map(os.path.abspath, sys.argv[1:3]); R = f'{DER}/rattle'; K = f'{DER}/kanit'; STD = f'{DER}/std/external/rattle+/library'
os.makedirs(K, exist_ok=True)
FOLDER = {'std': 'antt/lib', 'native': 'antt/lib/native', 'text': 'antt/lib/native-text', 'reals': 'antt/lib/reals', 'collections': 'antt/port/collections', 'seplogic': 'antt/port/seplogic'}
def cagri_tablosu():
    """`logic/linux/table`: x86 modelinden alınan sistem çağrısı tablosu (call_table.bzl'nin yaptığı)."""
    model, src = f'{KAY}/../x86-model', f'{K}/table/src'; cocuk = {}
    def adla(t):
        for on in ('X86', 'X86User'):
            ps = t.split(on + '.'); out = ps[0]
            for a, c in zip(ps, ps[1:]): out += ('RattleCallTable' if c[:1].isupper() and not (a[-1:].isalnum() or a.endswith('_')) else on) + '.' + c
            t = out
        return t
    for l in open(f'{KAY}/logic/linux/table/model.lock').read().splitlines():
        oz, _, yol = l.partition('  '); t = open(f'{model}/{yol}').read()
        if t.startswith('-- Copyright '):
            ls = t.split('\n')
            for i, x in enumerate(ls):
                if x.startswith(('-- SPDX-License-Identifier: ', '-- Modified by ')): t = '\n'.join(ls[i + 1:]); break
                if not x.startswith('--'): break
        assert hashlib.sha256(t.encode()).hexdigest() == oz, f'{yol} kilitle uyuşmuyor'
        m = yol.split('/', 3)[3]; os.makedirs(os.path.dirname(f'{src}/{m}'), exist_ok=True); open(f'{src}/{m}', 'w').write(adla(t))
        ust = src
        for p in m.removesuffix('.antt').split('/'): cocuk.setdefault(ust, {})[f'pub mod {p}\n'] = 1; ust += '/' + p
    for ust, ls in cocuk.items():
        if not os.path.exists(ust + '.antt'): open(f'{ust}/Lib.antt', 'w').write(''.join(ls))
    return src
def dosyalar(d):
    out = []
    for r, _, fs in os.walk(d): out += [os.path.relpath(os.path.join(r, f), d) for f in fs if f.endswith('.antt')]
    return sorted(out)
b = open(f'{KAY}/bazel/BUILD.bazel').read(); libs = []
for m in re.finditer(r'\nlogic\(\n    name = "(\w+)".*?libraries = \{(.*?)\}', b, re.S):
    if m[1] == 'linux_logic': continue
    for et, ad in re.findall(r'"//([^"]+)": "(\w+)"', m[2]):
        d = FOLDER[et.split(':')[1]] if et.startswith('antt:') else et
        libs.append((ad, cagri_tablosu() if ad == 'RattleCallTable' else f'{KAY}/{d}/src'))
with open(f'{K}/hashes', 'w') as h:
    for ad, d in libs:
        ps = dosyalar(d); veri = b''.join(open(f'{d}/{p}', 'rb').read() + b'\0' for p in ps)
        h.write(' '.join([ad, hashlib.sha256(len(veri).to_bytes(8, 'little') + veri).hexdigest(), *ps]) + '\n')
MANTIK = ['--logic-hashes', f'{K}/hashes', *[w for ad, d in libs for w in ('--logic', f'{ad}={d}')]]
open(f'{K}/secenekler', 'w').write('\n'.join(MANTIK))
def kos(ad, komut):
    t = time.time(); p = subprocess.run([R, *komut], capture_output=True, text=True, errors='replace', cwd=KAY)
    print(f"{ad}: {'tamam' if p.returncode == 0 else 'DÜŞTÜ'} ({time.time()-t:.0f} sn)", flush=True)
    if p.returncode: print((p.stdout + p.stderr)[:3000]); sys.exit(1)
if not os.path.exists(f'{K}/mantik.tamam'):
    os.makedirs(f'{K}/mantik', exist_ok=True)
    kos('mantık', ['logic', '--crate-name', 'checked_logic', '--output', f'{K}/mantik', '--threads', '2', *MANTIK]); open(f'{K}/mantik.tamam', 'w')
SIRA = {'core': [], 'os': ['core'], 'access': ['core', 'os'], 'heap': ['core', 'access', 'os'], 'global': ['core'], 'alloc': ['core', 'global'], 'std': ['core', 'access', 'alloc', 'global', 'heap', 'os']}
yapilan = []
for n, alt in SIRA.items():
    o = f'{K}/{n}.contracts'
    if not os.path.exists(o + '.tamam'):
        d = f'{KAY}/library/{n}'; w = ['--crate-name', n, '--library-crates', ','.join(yapilan + [n])]
        for x in alt: w += ['--interface', f'{STD}/{x}/{x}.rti']
        for x in alt: w += ['--codegen-interface', f'{STD}/{x}/{x}.rtc']
        for x in yapilan: w += ['--contracts', f'{K}/{x}.contracts']
        antt = []
        for kok in ('specs', 'lemmas', 'proofs'):
            for p in dosyalar(f'{d}/{kok}') if os.path.isdir(f'{d}/{kok}') else []:
                if kok == 'specs': ad = p
                elif kok == 'lemmas': ad = 'Lemmas/' + p
                elif p == 'Impls.antt' or p.startswith('Impls/'): ad = '../proofs/' + p
                else: continue
                antt += ['--antt', f'{ad}={d}/{kok}/{p}']
        derinlik = ['--max-type-depth', re.search(r'needs_type_depth = (\d+)', open(f'{d}/BUILD.bazel').read())[1]] if 'needs_type_depth' in open(f'{d}/BUILD.bazel').read() else []
        kos(f'{n} sözleşmesi', ['contracts', *w, '--output', o, '--threads', '2', *MANTIK, '--checked-logic', f'{K}/mantik', *derinlik, *antt, '--untracked', f'library/{n}/src/lib.rt']); open(o + '.tamam', 'w')
    yapilan.append(n)
