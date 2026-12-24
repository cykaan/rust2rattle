#!/usr/bin/env python3
"""Çevrilmiş programın kendisini sunucusuz, bazel'siz gerçek Rattle'da derler (Linux ikilisi, kanıtsız).

  HIZLI=butun yerel-ikili.py <çevrilmiş program crate'i> <çıktı dosyası>

HIZLI=butun: -O3, bütün crate'ler tek parça (kımıltı ~40 sn). HIZLI=1: crate başına -O3. Boşsa en basit üretici: çabuk
derlenir, çok yavaş çalışır. Ortam değişkenleri yerel-rattle.py ile aynı (RATTLE_DERLEYICI, RATTLE_KAYNAK, KAYIT); onun
işlevlerini kullanır. Rust'ta kalan iş (ağ, komut) `r2r_kopru.rt` varsa programın Rust hâlinden bağlanır (`bagla`; cargo
ister); yoksa oraya gelen program "kapı bağlı değil" diye durur. Köprülü crate'in Rust tarafı da bağlanır.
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
dislar = kopruler(b) + ([({**kw, 'root': 'src/main.rs'}, d, b, mw)] if BAG else [])
dis = imge(ad, nesneler, dislar) if dislar else []
if dis: print(f'Rust tarafı hazır ({time.time()-t:.0f} sn)', flush=True)
p = subprocess.run([R, 'link', '--unproved', '--crate-name', ad, *dis, '--output', cikti, *nesneler], capture_output=True, text=True, errors='replace')
print('bağlandı' if not p.returncode else p.stdout + p.stderr, f'({time.time()-t:.0f} sn)'); sys.exit(p.returncode)
