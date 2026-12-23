#!/usr/bin/env python3
"""Çevrilmiş programın kendisini sunucusuz, bazel'siz gerçek Rattle'da derler (Linux ikilisi, kanıtsız).

  HIZLI=butun yerel-ikili.py <çevrilmiş program crate'i> <çıktı dosyası>

HIZLI=butun: -O3, bütün crate'ler tek parça (kımıltı ~40 sn). HIZLI=1: crate başına -O3. Boşsa en basit üretici: çabuk
derlenir, çok yavaş çalışır. Ortam değişkenleri yerel-rattle.py ile aynı (RATTLE_DERLEYICI, RATTLE_KAYNAK, KAYIT); onun
işlevlerini kullanır. Rust'ta kalan iş (ağ, komut) `r2r_kopru.rt` varsa programın Rust hâlinden bağlanır (`bagla`; cargo
ister); yoksa oraya gelen program "kapı bağlı değil" diye durur. Köprülü crate bağlanmaz.
"""
import sys, os, subprocess, time
crate, cikti = sys.argv[1], os.path.abspath(sys.argv[2])
kaynak = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'yerel-rattle.py')).read()
bas = kaynak[:kaynak.index("\nd = os.path.abspath(A.crate); son = 0")]
sys.argv = ['yerel-rattle.py', crate]
exec(bas)
d = os.path.abspath(crate)
kw = next(h for h in hedefler(d) if not h['name'].endswith('.kanitli'))
lib = arayuz(':' + kw['name'], d); b = bagimliliklar({'deps': [*kw['deps'], ':' + kw['name']]}, d)
o = os.path.join(ONB, 'prog'); ad = kw['name'] + '_prog'
BAG = os.path.exists(os.path.join(d, 'src/r2r_kopru.rt'))
mw = ['--crate-name', ad] + [x for f in [*kw.get('crate_features', []), *(['r2r-bag'] if BAG else [])] for x in ('--feature', f'{ad}/{f}')] + ['--edition', f"{ad}/{kw.get('crate_edition','2021')}"]
t = time.time()
HIZLI = os.environ.get('HIZLI')
if HIZLI:
    # Önce her crate'in gövdeleri (.rtb), sonra -O3; `butun`: hepsi tek program olarak.
    govde = {}
    for n, alti in STDSIRA.items():
        g = os.path.join(ONB, f'std_{n}.rtb'); govde[f'{STD}/{n}/{n}'] = g
        if not os.path.exists(g):
            k, c = kos('bodies', ['--crate-name', n, '--library-crates', ','.join(STDSIRA)], g, A.rattle, f'library/{n}/src/lib.rt', [*secenek([f'{STD}/{x}/{x}' for x in alti]), '--export-output', g[:-1] + 'g'])
            if k: print(f'std ({n}) gövde:'); yaz(c); sys.exit(2)
    for x in b:
        if x in govde: continue
        kk, dd, bb = nesne_kaynagi[x]; g = x + '.rtb'; govde[x] = g
        if not os.path.exists(g):
            k, c = kos('bodies', kosul(kk, dd), g, dd, kk['root'], [*secenek(bb), '--export-output', x + '.rtg'])
            if k: print('gövde:', kk['name']); yaz(c); sys.exit(2)
    k, c = kos('bodies', mw, o + '.rtb', d, 'src/main.rs', [*secenek(b), '--export-output', o + '.rtg'])
    if k: print('ana dosya düştü:'); yaz(c); sys.exit(1)
    hepsi = [*[f'{STD}/{n}/{n}' for n in STDSIRA], *[x for x in b if not x.startswith(STD)]]
    print(f'gövdeler hazır ({time.time()-t:.0f} sn)', flush=True)
    if HIZLI == 'butun':
        s = o + '.program.rts'
        p = subprocess.run([R, 'object', '--crate-name', ad, '--threads', '2', '--output', s, o + '.rtb', *[govde[x] for x in hepsi], '-O3', '--whole-program'], capture_output=True, text=True)
        if p.returncode: print((p.stdout + p.stderr)[-1500:], p.returncode); sys.exit(1)
        nesneler = [s]
    else:
        nesneler = []
        for i, x in enumerate([*hepsi, o]):
            n = (list(STDSIRA)[i] if i < len(STDSIRA) else ad if x == o else (nesne_kaynagi[x][0].get('crate_name') or nesne_kaynagi[x][0]['name'].split('.')[0]))
            s = (os.path.join(ONB, f'std_{n}') if i < len(STDSIRA) else x) + '.o3.rto'; nesneler.append(s)
            alt_g = [govde[y] for y in ([f'{STD}/{z}/{z}' for z in STDSIRA[n]] if i < len(STDSIRA) else hepsi if x == o else sorted({*nesne_kaynagi[x][2], *[f'{STD}/{z}/{z}' for z in STDSIRA]}, key=hepsi.index))]
            if x == o or not os.path.exists(s):
                p = subprocess.run([R, 'object', '--crate-name', n, *(['--library-crates', ','.join(STDSIRA)] if i < len(STDSIRA) else []), '--threads', '2', '--output', s, govde.get(x, o + '.rtb'), *alt_g, '-O3'], capture_output=True, text=True)
                if p.returncode: print(n, (p.stdout + p.stderr)[-1500:], p.returncode); sys.exit(1)
            print(f'{n} -O3 ({time.time()-t:.0f} sn)', flush=True)
else:
    k, c = kos('object', ['--baseline', *mw], o + '.rto', d, 'src/main.rs', secenek(b))
    if k: print('ana dosya düştü:'); yaz(c); sys.exit(1)
    nesneler = [*std_nesneleri(), *[nesne(x) for x in b if not x.startswith(STD)], o + '.rto']
def calistir(k, **a):
    p = subprocess.run(k, capture_output=True, text=True, errors='replace', **a)
    if p.returncode: print(' '.join(k[:3]), 'düştü:\n', (p.stdout + p.stderr)[-3000:]); sys.exit(1)
def imge():
    """Programın Rust hâli, Rattle'ın dış çağrılarının Rust karşılığı ve libc: Rattle'ın eklendiği çalıştırılabilir dosya."""
    import tomllib, shutil
    k = os.path.join(ONB, 'imge_' + kw['name']); os.makedirs(k + '/src', exist_ok=True)
    calistir([R, 'imports', '--crate-name', ad, '--output', f'{k}/imports.o', *nesneler])
    calistir([R, 'shims', *mw, '--output', f'{k}/src/koprusu.rs', *secenek(b), 'src/main.rs'], cwd=d)
    kok = d
    while kok != '/' and not (os.path.exists(kok + '/Cargo.toml') and 'workspace' in tomllib.load(open(kok + '/Cargo.toml', 'rb'))): kok = os.path.dirname(kok)
    if kok == '/': kok = d
    m = tomllib.load(open(d + '/Cargo.toml', 'rb')); km = tomllib.load(open(kok + '/Cargo.toml', 'rb'))
    yama = ''.join(f'[patch.{json.dumps(x)}]\n' + ''.join(f"{a} = {{ {', '.join(f'{q} = {json.dumps(os.path.join(kok, w) if q == 'path' else w)}' for q, w in v.items())} }}\n" for a, v in y.items()) for x, y in km.get('patch', {}).items())
    open(k + '/Cargo.toml', 'w').write(f"""[package]
name = "imge"
version = "0.0.0"
edition = "2024"
[dependencies]
{kw['name']}_rust = {{ package = "{m['package']['name']}", path = "{d}", features = ["r2r-bag"] }}
[workspace]
{yama}""")
    open(k + '/build.rs', 'w').write(f'fn main() {{ println!("cargo:rustc-link-search=native={k}"); println!("cargo:rerun-if-changed={k}/imports.o"); }}\n')
    open(k + '/src/main.rs', 'w').write('#![no_main]\n#[link(name = "imports.o", kind = "static", modifiers = "+verbatim")]\nunsafe extern "C" {}\n#[path = "koprusu.rs"]\nmod koprusu;\n')
    if os.path.exists(kok + '/Cargo.lock'): shutil.copy(kok + '/Cargo.lock', k + '/Cargo.lock')
    calistir(['cargo', 'build', '--release'], cwd=k)
    return k + '/target/release/imge'
import json
dis = ['--image', imge(), '--foreign-stack', '2097152'] if BAG else []
if BAG: print(f'Rust tarafı hazır ({time.time()-t:.0f} sn)', flush=True)
p = subprocess.run([R, 'link', '--unproved', '--crate-name', ad, *dis, '--output', cikti, *nesneler], capture_output=True, text=True, errors='replace')
print('bağlandı' if not p.returncode else p.stdout + p.stderr, f'({time.time()-t:.0f} sn)'); sys.exit(p.returncode)
