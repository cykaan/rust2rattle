#!/usr/bin/env python3
"""Çevrilmiş bir crate'i sunucusuz, bazel'siz gerçek Rattle derleyicisiyle derler; `--test` ile testlerini de çalıştırır.

  yerel-rattle.py <crate dizini> [--kayit <rattle-tr>/kutuphaneler] [--derleyici <dizin>] [--rattle <rattle-tr>/rattle] [--test] [--ham]

<derleyici>: scripts/derleyici-paketi.sh çıktısının açılmış hâli (rattle, std/). <rattle>: std ve test sürücüsünün
kaynağı, derleyiciyle aynı commit'ten (nesneleri bir kez üretilip önbelleğe konur). `--kanit`: `.kanitli` hedefinin
teoremi denetlenir (yerel-mantik.py'nin çıktısıyla); testlerin kanıtı yalnız `--testli` ile, programın kanıtı (verdict) hiç yapılmaz. Kod en basit üreticiyle (`--baseline`) derlenir, yavaş çalışır; süre testleri yanıltır.
Bir projenin (uygulama) paketi de verilebilir: `yerel-rattle.py proje/crates/x`.
"""
import argparse, atexit, hashlib, os, re, shutil, subprocess, sys, tempfile, time
# Varsayılan yerler betiğe göre: `<x>/src/rust2rattle/scripts`, `<x>/src/rattle-tr`, `<x>/derleyici`.
BURA = os.path.dirname(os.path.realpath(__file__)); yan = lambda *p: os.path.normpath(os.path.join(BURA, *p))
ap = argparse.ArgumentParser()
ap.add_argument('crate'); ap.add_argument('--kayit', default=os.environ.get('KAYIT', '')); ap.add_argument('--derleyici', default=os.environ.get('RATTLE_DERLEYICI', yan('..', '..', '..', 'derleyici')))
ap.add_argument('--rattle', default=os.environ.get('RATTLE_KAYNAK', yan('..', '..', 'rattle-tr', 'rattle')))
ap.add_argument('--kanit', action='store_true', help='`.kanitli` hedefi: sözleşme, teorem, tip denetimi (önce yerel-mantik.py)')
ap.add_argument('--kuru', action='store_true', help='`--kanit` ile: kanıtlı hedef ve kanıtlı bağımlılıkları testleriyle birlikte yalnız derlenir, kanıtlanmaz (sunucudan önce)')
ap.add_argument('--zorla', action='store_true', help='`--kanit` ile: kanıt hedefi yazılmamış crate (ve bağımlılıkları) için de dener')
ap.add_argument('--otomatik', action='store_true', help='`--kanit` ile: proofs/ yoksa açık hedefleri Rattle`ın hazır taktiğine sordurur')
ap.add_argument('--yaz', action='store_true', help='`--kanit --zorla` ile: geçerse kanıt hedefini BUILD.bazel`e yazar')
ap.add_argument('--parca', help='`--kanit` ile, bellek yetmeyince: adı şöyle başlayan işlevler (a,b,c; modül adı olur) ayrı ayrı denenir; teorem yazılmaz')
ap.add_argument('--testli', action='store_true', help='`--kanit` ile: testleriyle derlenmiş hâli de kanıtlanır (bazel`in `.kanitli.tests``i; resmî hedef bunu ister). `--yaz` bunu hep yapar')
ap.add_argument('--dogrudan', action='store_true', help='`--kanit` ile: Bazel gibi yalnız doğrudan bağımlılıkların sözleşme ve arayüzleri verilir (dolaylı bağımlılık hatalarını gösterir)')
ap.add_argument('--yalniz-test', action='store_true', help='`--kanit` ile: yalnız testli hâlin teoremi (asıl teorem daha önce geçtiyse)')
ap.add_argument('--test-ele', action='store_true', help='Rattle`da derlenmeyen testleri (derleyicinin gösterdiği yerlerden) yalnız Rattle`da kapatır; test dışındaki hataya dokunmaz')
ap.add_argument('--cikar', default='', help='`--zorla` ile: kanıt hedefinde kapanacak seçenekler ve aynı adlı bağımlılıklar (ör. serde)')
ap.add_argument('--sure', default='60')
ap.add_argument('--test', action='store_true'); ap.add_argument('--ham', action='store_true')
ap.add_argument('--en', action='store_true', help='sonuç İngilizce (scripts/prove.sh)')
A = ap.parse_args()
if A.en:
    import builtins
    CEVIRI = [('KANITLANDI', 'PROVED'), ('kanıt DÜŞTÜ', 'NOT proved'), ('sözleşme DÜŞTÜ (çıkış', 'contracts FAILED (exit'), ('testi yok, eklenecek kanıt yok', 'has no tests, so nothing to add'), ('kanıt hedefi yok', 'no target to prove'), ('BAĞIMLILIK', 'DEPENDENCY'), ('düştü', 'failed'), (' (dilimli)', ' (sliced)'), ('derlenmedi', "didn't compile"), (' sn)', ' s)'), ('.kanitli', '')]
    def print(*x, **k):
        t = ' '.join(map(str, x))
        for a, b in CEVIRI: t = t.replace(a, b)
        builtins.print(t, **k)
KAYIT = A.kayit if A.kayit.endswith('kutuphaneler') or not A.kayit else os.path.join(A.kayit, 'kutuphaneler')
R = os.path.join(A.derleyici, 'rattle'); STD = os.path.join(A.derleyici, 'std/external/rattle+/library')
ONB = os.path.join(A.derleyici, 'onbellek'); os.makedirs(ONB, exist_ok=True)
GECICI = tempfile.mkdtemp(prefix='yerel_'); atexit.register(shutil.rmtree, GECICI, True)

def kanitta_kapali(d):
    """Cargo.toml'daki `[package.metadata.rust2rattle] kanitta-kapali` ve o özellikleri açan özellikler."""
    import tomllib
    c = tomllib.load(open(os.path.join(d, 'Cargo.toml'), 'rb')); k = set(c.get('package', {}).get('metadata', {}).get('rust2rattle', {}).get('kanitta-kapali', []))
    while k and (y := {a for a, v in c.get('features', {}).items() if a not in k and k & set(v)}): k |= y
    return sorted(k)

def hedefler(d):
    """BUILD.bazel'deki rattle_library'ler."""
    out = []
    class G(dict):
        def __missing__(self, k):
            return lambda *a, **kw: out.append((k, kw))
    exec(open(os.path.join(d, 'BUILD.bazel')).read(), G(glob=lambda *a, **k: [], load=lambda *a: None, package=lambda **k: None, True_=True))
    kws = [kw for k, kw in out if k == 'rattle_library']
    if A.zorla and kws and not any(k['name'].endswith('.kanitli') for k in kws):
        for ilk in list(kws):  # aynı kaynak iki adla da derlenebilir (crypto-common'ın `common`'ı)
            kw = dict(ilk); kw['name'] += '.kanitli'; f = list(kw.get('crate_features', [])); cik = [x for x in A.cikar.split(',') if x] + kanitta_kapali(d)
            f = [x for x in f if x not in cik]; kw['deps'] = [x for x in kw.get('deps', []) if x.startswith('@rattle//') or x.rsplit('/', 1)[-1].split(':')[0] not in cik]
            if re.search(r'(?m)^r2r_kanit\b', open(os.path.join(d, 'Cargo.toml')).read()): f.append('r2r_kanit')
            kw['crate_features'] = f; kw['deps'] = [x if x.startswith('@rattle//') or x.endswith('.kanitli') else (x if ':' in x else x + ':' + x.rsplit('/', 1)[-1]) + '.kanitli' for x in kw.get('deps', [])]
            kws.append(kw)
    # Bazel, kanıtlı kütüphanenin yanında onu bir de testleriyle kanıtlar.
    kws += [dict(k, name=k['name'] + '.tests', testli=True) for k in kws if k['name'].endswith('.kanitli')]
    return kws

def kaynak_ozeti(d):
    h = hashlib.sha256()
    for r, ds, fs in os.walk(d):
        ds[:] = sorted(x for x in ds if x not in ('target', '.git'))
        for f in sorted(fs):
            if f.endswith(('.rs', '.rt', '.bazel', '.md')):
                h.update(f.encode()); h.update(open(os.path.join(r, f), 'rb').read())
    return h.hexdigest()

def kosul(kw, d, test=False):
    ad = kw.get('crate_name') or kw['name'].split('.')[0]
    w = ['--crate-name', ad]
    for f in kw.get('crate_features', []): w += ['--feature', f'{ad}/{f}']
    if kw.get('debug_assertions') is False: w += ['--no-debug-assertions', ad]
    if kw.get('crate_edition'): w += ['--edition', f"{ad}/{kw['crate_edition']}"]
    for k, v in kw.get('crate_env', {}).items(): w += ['--env', f'{ad}/{k}={v}']
    return w + (['--tests'] if test or kw.get('testli') else [])

yapilan = {}
def kos(adim, w, cikti, d, kok, ek=()):
    komut = [R, adim, *w, '--threads', os.environ.get('KOL', '2'), '--output', cikti, *ek, kok]
    p = subprocess.run(komut, cwd=d, capture_output=True, text=True, errors='replace')
    return p.returncode, p.stdout + p.stderr

def arayuz(etiket, d):
    """Bir bağımlılığın (.rti, .rtc) yolu; gerekirse üretilir."""
    m = re.match(r'@rattle//library/(\w+)', etiket)
    if m: return f'{STD}/{m[1]}/{m[1]}'
    if etiket.startswith('@rattle_kutuphaneler//'):
        e = etiket.split('//', 1)[1]; yol, _, ad = e.partition(':'); dd = os.path.join(KAYIT, yol)
    elif etiket.startswith('//'):
        e = etiket[2:]; yol, _, ad = e.partition(':'); kok = d
        while not os.path.exists(os.path.join(kok, 'MODULE.bazel')) and kok != '/': kok = os.path.dirname(kok)
        dd = os.path.join(kok, yol)
    else: dd, ad = d, etiket.lstrip(':')
    hs = hedefler(dd); kw = next((h for h in hs if h['name'] == (ad or os.path.basename(yol))), None) or hs[0]
    if (dd, kw['name']) in yapilan: return yapilan[dd, kw['name']]
    b = bagimliliklar(kw, dd)
    oz = hashlib.sha256((kaynak_ozeti(dd) + kw['name'] + ''.join(ozet(x) for x in b)).encode()).hexdigest()[:20]
    o = os.path.join(ONB, f"{kw['name']}-{oz}")
    if not os.path.exists(o + '.rti'):
        k, c = kos('interface', kosul(kw, dd), o + '.rti', dd, kw['root'], [*secenek(b), '--codegen-output', o + '.rtc'])
        if k: print(f"BAĞIMLILIK {kw['name']} düştü:"); yaz(c); sys.exit(2)
    yapilan[dd, kw['name']] = o; alt[o] = b; nesne_kaynagi[o] = (kw, dd, b)
    return o
def ozet(o):
    # `.rtc`: gövdeler çağırana gömülebilir, yalnız onlar değişse de üsttekiler yeniden derlenir.
    return hashlib.sha256(b''.join(open(o + x, 'rb').read() for x in ('.rti', '.rtc') if os.path.exists(o + x))).hexdigest()
alt = {}
def bagimliliklar(kw, d):
    """Doğrudan ve dolaylı bütün bağımlılıklar, alttakiler önce; std'nin altındakiler de."""
    out = []
    def ekle(o):
        for x in alt.get(o, []): ekle(x)
        if o not in out: out.append(o)
    for x in kw.get('deps', []):
        o = arayuz(x, d)
        if o == f'{STD}/std/std':
            for y in STDALT: ekle(f'{STD}/{y}/{y}')
        ekle(o)
    return out
STDALT = os.environ.get('RATTLE_STD', 'core').split(',')
def secenek(b):
    s = []
    for x in b: s += ['--interface', x + '.rti']
    for x in b: s += ['--codegen-interface', x + '.rtc']
    return s
def yaz(c):
    if A.ham: print(c); return
    gor = set(); ls = c.split('\n')
    for i, l in enumerate(ls):
        if l.startswith('error'):
            y = next((x.split('--> ')[1].strip() for x in ls[i+1:i+4] if '-->' in x), '')
            s = next((x.split('|', 1)[1].strip()[:110] for x in ls[i+1:i+6] if re.match(r'\s*\d+ \|', x)), '')
            if (y, l) not in gor: gor.add((y, l)); print(f'  {y} | {l[7:190]}\n      {s}')


STDSIRA = {'core': [], 'os': ['core'], 'access': ['core', 'os'], 'heap': ['core', 'access', 'os'], 'global': ['core'], 'alloc': ['core', 'global'], 'std': ['core', 'access', 'alloc', 'global', 'heap', 'os']}
def std_nesneleri():
    out = []
    for n, alti in STDSIRA.items():
        o = os.path.join(ONB, f'std_{n}.rto'); out.append(o)
        if not os.path.exists(o):
            k, c = kos('object', ['--baseline', '--crate-name', n, '--library-crates', ','.join(STDSIRA)], o, A.rattle, f'library/{n}/src/lib.rt', secenek([f'{STD}/{x}/{x}' for x in alti]))
            if k: print(f'std ({n}) derlenmedi:'); yaz(c); sys.exit(2)
    return out

nesne_kaynagi = {}
def nesne(o):
    """Bağımlılığın makine kodu (`o`: arayüzünün yolu)."""
    r = o + '.rto'
    if not os.path.exists(r):
        kw, dd, b = nesne_kaynagi[o]
        k, c = kos('object', ['--baseline', *kosul(kw, dd)], r, dd, kw['root'], secenek(b))
        if k: print(f"BAĞIMLILIK {kw['name']} (kod) düştü:"); yaz(c); sys.exit(2)
    return r

def calistir(k, **a):
    p = subprocess.run(k, capture_output=True, text=True, errors='replace', **a)
    if p.returncode: print(' '.join(k[:3]), 'düştü:\n', (p.stdout + p.stderr)[-3000:]); sys.exit(2)
def kopruler(b):
    """Bağımlılıklardan dış kod (Rust) çağıranlar: (hedef, dizin, bağımlılıkları, derleme seçenekleri)."""
    return [(kw, dd, bb, kosul(kw, dd)) for kw, dd, bb in (nesne_kaynagi[x] for x in b if x in nesne_kaynagi) if kw.get('rust_deps')]
def imge(ad, nesneler, dislar):
    """Dış kodu olan programın imgesi: her crate'in dış çağrılarının Rust karşılığı (`shims`), gerçek Rust kodu ve libc.
    Cargo ile derlenir; Rattle programı buna eklenir (`link --image`)."""
    import json, tomllib
    oku = lambda y: tomllib.load(open(y, 'rb')) if os.path.exists(y) else {}
    k = os.path.join(ONB, 'imge_' + ad); shutil.rmtree(k + '/src', True); os.makedirs(k + '/src')
    calistir([R, 'imports', '--crate-name', ad, '--output', f'{k}/imports.o', *nesneler])
    bag, mod, yama, ayar = '', '', '', {}
    for n, (kw, d, b, w) in enumerate(dislar):
        calistir([R, 'shims', *w, '--output', f'{k}/src/kopru{n}.rs', *secenek(b), kw['root']], cwd=d)
        mod += f'mod kopru{n};\n'
        kok = d
        while kok != '/' and 'workspace' not in oku(kok + '/Cargo.toml'): kok = os.path.dirname(kok)
        if kok == '/': kok = d
        oz = oku(d + '/Cargo.toml').get('features', {})
        f = [x for x in (['r2r-bag'] if os.path.exists(d + '/src/r2r_bag.rs') else ['kopru']) if x in oz]
        bag += f"{kw['name'].split('.')[0]}_rust = {{ package = {json.dumps(oku(d + '/Cargo.toml')['package']['name'])}, path = {json.dumps(d)}, features = {json.dumps(f)} }}\n"
        # Rust tarafı projenin kendi hız ayarıyla (en son programınki). `strip`: imgenin simgeleri gerekir; `panic`: Rattle'ın işi değil.
        ayar = {a: v for a, v in oku(kok + '/Cargo.toml').get('profile', {}).get('release', {}).items() if a in ('opt-level', 'lto', 'codegen-units', 'overflow-checks', 'debug-assertions')} or ayar
        if not yama:
            for x, y in oku(kok + '/Cargo.toml').get('patch', {}).items():
                yama += f'[patch.{json.dumps(x)}]\n'
                for a, v in y.items(): yama += f"{a} = {{ {', '.join(f'{q} = {json.dumps(os.path.join(kok, z) if q == 'path' else z)}' for q, z in v.items())} }}\n"
            if os.path.exists(kok + '/Cargo.lock'): shutil.copy(kok + '/Cargo.lock', k + '/Cargo.lock')
    open(k + '/Cargo.toml', 'w').write(f'[package]\nname = "imge"\nversion = "0.0.0"\nedition = "2024"\n[dependencies]\n{bag}[workspace]\n{yama}[profile.release]\n' + ''.join(f'{a} = {json.dumps(v)}\n' for a, v in ayar.items()))
    open(k + '/build.rs', 'w').write(f'fn main() {{ println!("cargo:rustc-link-search=native={k}"); println!("cargo:rerun-if-changed={k}/imports.o"); }}\n')
    open(k + '/src/main.rs', 'w').write('#![no_main]\n#[link(name = "imports.o", kind = "static", modifiers = "+verbatim")]\nunsafe extern "C" {}\n' + mod)
    calistir(['cargo', 'build', '--release'], cwd=k)
    # Dış kod (TLS, süreç açma, fizik) çağıranın yığınında çalışır; 100 KB yetmez.
    return ['--image', k + '/target/release/imge', '--foreign-stack', '2097152']

def testler(kw, d, b):
    w = kosul(kw, d, True); o = os.path.join(GECICI, 'test')
    for adim, uz, ek in [('interface', '.rti', ['--codegen-output', o + '.rtc']), ('test-list', '.list', []), ('object', '.rto', ['--baseline'])]:
        k, c = kos(adim, w, o + uz, d, kw['root'], [*ek, *secenek(b)])
        if k: print(f'test ({adim}) düştü:'); yaz(c); return 1
    if not os.path.getsize(o + '.list'): print(f"{kw['name']}: test yok"); return 0
    alt_std = [f'{STD}/core/core', f'{STD}/std/std']; nesneler = [*std_nesneleri(), *[nesne(x) for x in b if not x.startswith(STD)], o + '.rto']
    exe = []
    for h in ('plain', 'with_io'):
        e = f'{o}_{h}'; exe.append(e)
        k, c = kos('object', ['--baseline', '--crate-name', f'{h}_h'], e + '.rto', A.rattle, f'bazel/harness/{h}.rt', secenek([*alt_std, *[x for x in b if x not in alt_std], o]))
        if not k:
            dislar = kopruler(b) + ([(kw, d, b, w)] if kw.get('rust_deps') else [])
            dis = imge(f"{h}_{kw['name'].split('.')[0]}", [*nesneler, e + '.rto'], dislar) if dislar else []
            p = subprocess.run([R, 'link', '--unproved', '--crate-name', f'{h}_h', *dis, '--output', e, *nesneler, e + '.rto'], capture_output=True, text=True, errors='replace'); k, c = p.returncode, p.stdout + p.stderr
        if k: print(f'test sürücüsü ({h}) düştü:'); yaz(c); return 1
    p = subprocess.run(['bash', os.path.join(A.rattle, 'bazel/run_tests.sh'), *exe, o + '.list', A.sure], cwd=d, capture_output=True, text=True, errors='replace')
    ls = (p.stderr + p.stdout).split('\n')
    kotu = [l for l in ls if l.strip() and not l.startswith(('ok ', 'ignored '))]
    print('\n'.join(ls if A.ham else kotu[-40:]))
    return p.returncode

K = os.path.join(A.derleyici, 'kanit')
def kanit_adimi(adim, kw, d, b, alt_soz, cikti, ek):
    m = open(f'{K}/secenekler').read().split('\n')
    if A.dogrudan: b = [x for x in b if x.startswith(STD) or x in dogrudan(kw, d)]
    os.makedirs(os.path.dirname(cikti), exist_ok=True)
    w = [*kosul(kw, d), '--threads', os.environ.get('KOL', '2'), '--output', cikti, *m, '--checked-logic', f'{K}/mantik', *(['--max-type-depth', str(kw['needs_type_depth'])] if kw.get('needs_type_depth') else [])]
    if adim != 'typing': w += [*secenek(b), *[y for x in alt_soz for y in ('--contracts', x)], *ek, '--untracked', kw['root']]
    else: w += [*[y for x in alt_soz for y in ('--contracts', x)], *ek]
    p = subprocess.run([R, adim, *w], cwd=d, capture_output=True, text=True, errors='replace')
    shutil.rmtree(cikti + '.cache', True)  # yalnız aynı adım yinelenirse işe yarar, crate başına ~90 MB
    return p.returncode, p.stdout + p.stderr
def antt(kw, d, kok, sec, sec2=None):
    out = []
    for r, _, fs in os.walk(os.path.join(d, kok)):
        for f in sorted(fs):
            y = os.path.relpath(os.path.join(r, f), os.path.join(d, kok))
            if f.endswith('.antt') and (sec2 is None or sec2(y)): out += [sec, f"{'../proofs/' if kok == 'proofs' and sec == '--antt' and sec2 else ''}{y}={d}/{kok}/{y}"]
    return out
def sozlesme(o):
    """Bağımlılığın sözleşmesi ve onun altındakiler (std hepsinin altında)."""
    if o.startswith(STD): return f"{K}/{os.path.basename(o)}.contracts"
    kw, d, b = nesne_kaynagi[o]; c = f'{o}.contracts'
    if not (os.path.exists(c) and os.path.exists(c + '.tamam')):
        ek = antt(kw, d, 'specs', '--antt') + antt(kw, d, 'proofs', '--antt', lambda y: y == 'Impls.antt' or y.startswith('Impls/'))
        k, m = kanit_adimi('contracts', kw, d, b, altlar(kw, d), c, ek)
        if k: print(f"{kw['name']}: sözleşme DÜŞTÜ (çıkış {k})"); yaz(m); sys.exit(2)
        open(c + '.tamam', 'w')
    return c
def dogrudan(kw, d): return {arayuz(y, d) for y in kw.get('deps', [])}
def altlar(kw, d):
    hepsi = [(x, sozlesme(x)) for x in bagimliliklar(kw, d) if not x.startswith(STD)]  # dolaylılar da
    return [f'{K}/{n}.contracts' for n in STDSIRA] + [c for x, c in hepsi if not A.dogrudan or x in dogrudan(kw, d)]
def otomatik():
    if not A.otomatik: return []
    y = os.path.join(GECICI, 'Lib.antt'); open(y, 'w').write('pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n')
    return ['--antt', f'Lib.antt={y}']
def hedef_yaz(kw, d):
    y = os.path.join(d, 'BUILD.bazel'); s = open(y).read()
    if '.kanitli"' in s: return
    s = s.replace("\n# Kanıtlı hedef yok: crate'te `unsafe` kod var, Rattle'ın kanıtı elle kanıt (proofs/) ister.\n", '\n')
    # Bağımlılığın kendi kanıt hedefi yoksa yazılan hedef Bazel'de var olmayan bir şeye bağlanırdı.
    eksik = [x for x in kw.get('deps', []) if x.startswith('//') and f'name = "{x.split(":")[1]}"' not in open(os.path.join(KAYIT, x[2:].split(':')[0], 'BUILD.bazel')).read()]
    if eksik: print(f"  hedef YAZILMADI: bağımlılıkların kanıt hedefi yok: {', '.join(eksik)}"); return
    L = lambda a, xs: f"    {a} = [\n" + ''.join(f'        "{x}",\n' for x in xs) + '    ],\n' if xs else ''
    ek = ''.join(f'    {a} = {kw[a]!r},\n'.replace("'", '"') for a in ('crate_edition', 'debug_assertions', 'crate_env') if a in kw)
    s = s.rstrip() + f"""\n\n# Rattle'da, kanıtlı: tanımsız davranış olmadığı kanıtlanır (sözleşme gerekmez). yerel-rattle.py --kanit ile geçti.
rattle_library(
    name = "{kw['name']}",
    const_eval = True,
{L('crate_features', kw.get('crate_features', []))}{ek}    root = "{kw['root']}",
    visibility = ["//visibility:public"],
{L('deps', kw.get('deps', []))})
"""
    open(y, 'w').write(s); print(f'  hedef yazıldı: {y}')
def kanitla(kw, d):
    if A.kuru:
        t = time.time(); nesne(arayuz(':' + kw['name'], d)); print(f"{kw['name']}: kanıtlı hedef derlendi ({time.time()-t:.0f} sn), kanıt denenmedi")
        # Bazel `.kanitli`yi derlerken `.kanitli.tests`i de kanıtlar: testler de o özelliklerle derlenmeli.
        o = os.path.join(GECICI, 'sinama'); k, c = kos('bodies', kosul(kw, d, True), o + '.rtb', d, kw['root'], [*secenek(bagimliliklar(kw, d)), '--export-output', o + '.rtg'])
        print(f"{kw['name']}.tests: {'derlendi' if not k else 'derlenmedi'}")
        if k: yaz(c)
        return k
    b = bagimliliklar(kw, d); t = time.time(); o = arayuz(':' + kw['name'], d); c = sozlesme(o); alt_soz = altlar(kw, d)
    if A.parca:
        son = 0
        for ad in A.parca.split(','):
            t = time.time(); k, m = kanit_adimi('theorem', kw, d, b, [*alt_soz, c], f'{o}.deneme', ['--trial', '--no-callees', '--only', ad, *(antt(kw, d, 'proofs', '--antt') or otomatik())])
            print(f"{ad}: {'eksik yok' if not k else 'DÜŞTÜ'} ({time.time()-t:.0f} sn)", flush=True); son |= k
            if "step or memory limit" in str(m): print('  ipucu: işlev uzun; `R2R_BOL=4000 rust2rattle kural bol .` onu daha küçük parçalara böler')
            if k: yaz(m)
        return son
    dilim = ['--sliced'] if kw.get('sliced') and not kw.get('testli') else []  # Bazel'de testli hâl hep dilimsizdir
    k, m = kanit_adimi('theorem', kw, d, b, [*alt_soz, c], f'{o}.theorem', [*(antt(kw, d, 'proofs', '--antt') or otomatik()), *dilim])
    if not k and kw.get('testli') and not os.path.getsize(f'{o}.theorem'):  # testi olmayan crate: derleyici boş dosya yazar
        print(f"{kw['name']}: testi yok, eklenecek kanıt yok ({time.time()-t:.0f} sn)"); os.remove(f'{o}.theorem'); return 0
    if not k:
        hepsi = list(dict.fromkeys([f'{K}/{n}.contracts' for n in STDSIRA] + [sozlesme(x) for x in b if not x.startswith(STD)] + [c]))
        k, m = kanit_adimi('typing', kw, d, b, hepsi, f'{o}.typing', [f'{o}.theorem', *dilim])
    print(f"{kw['name']}{' (dilimli)' if dilim else ''}: {'KANITLANDI' if not k else 'kanıt DÜŞTÜ'} ({time.time()-t:.0f} sn)")
    if "step or memory limit" in str(m): print('  ipucu: işlev uzun; `R2R_BOL=4000 rust2rattle kural bol .` onu daha küçük parçalara böler')
    if k: yaz(m)
    # Her biri yüzlerce MB. Kayıtta başka bir crate'in kullandığı sözleşme kalır (onun altındakiler de bunu okur).
    ad = '//' + os.path.basename(d) + ':'; kullanan = KAYIT and any(ad in open(os.path.join(KAYIT, x, 'BUILD.bazel')).read() for x in os.listdir(KAYIT) if os.path.exists(os.path.join(KAYIT, x, 'BUILD.bazel')))
    for f in (f'{o}.theorem', f'{o}.typing') if kullanan else (f'{o}.theorem', f'{o}.typing', c, c + '.tamam', c + '.below', c + '.layouts', c + '.records'):
        if os.path.isfile(f): os.remove(f)
    return k

KAPALI = '#[cfg(any(not(feature = "rattle"), r2r_rustc))] // rust2rattle: Rattle`da derlenmiyor'
def test_ogesi(ls, n):
    """`n`. satırı (0'dan) içeren öğenin (başı, sonu, girintisi), test kodundaysa. Biçimlenmiş kaynağa göre: girintiden."""
    gir = lambda l: len(l) - len(l.lstrip())
    test = lambda i: any(re.match(r'\s*#\[cfg\((all\()?test\b', x) for x in oznitelik(ls, i))
    ust, i = [], n
    oge = re.compile(r'\s*(pub(\([^)]*\))? )?((const|unsafe|async|extern "C") )*(fn|mod|impl|use|struct|enum|trait|type|const|static|macro_rules!)\b')
    sinir = gir(ls[n]) + 1
    while i >= 0:
        if ls[i].strip() and gir(ls[i]) < sinir and oge.match(ls[i]): ust.append(i); sinir = gir(ls[i])
        i -= 1
    ic = next((k for k, i in enumerate(ust) if re.search(r'\bmod \w+ \{', ls[i]) and test(i)), None)
    if ic is None:
        # Dosyanın kendisi ya da tek başına duran `#[cfg(test)]` öğe.
        return next(((basi(ls, i), i, gir(ls[i])) for i in ust if test(i) or any('#[test]' in x for x in oznitelik(ls, i))), None)
    i = ust[ic - 1] if ic else ust[0]
    return basi(ls, i), i, gir(ls[i])
def basi(ls, i):
    while i > 0 and re.match(r'\s*(#\[|///)', ls[i - 1]): i -= 1
    return i
def oznitelik(ls, i): return ls[basi(ls, i):i]
def test_ele(d):
    """Derleyicinin test kodunda bulduğu hataların öğelerini kapatır; hata kalmayana dek."""
    kapanan = []
    for kw in [h for h in hedefler(d) if not h.get('testli')]:
        for _ in range(12):
            o = os.path.join(GECICI, 'ele'); k, c = kos('bodies', kosul(kw, d, True), o + '.rtb', d, kw['root'], [*secenek(bagimliliklar(kw, d)), '--export-output', o + '.rtg'])
            if not k: break
            yer = {(m[1], int(m[2])) for m in re.finditer(r'(?m)^error[^\n]*\n(?:[^\n]*\n)?? *--> (\S+?):(\d+)', c)}; yeni = {}
            for f, n in yer:
                y = f if os.path.isabs(f) else os.path.join(d, f); r = test_ogesi(open(y).read().split('\n'), n - 1)
                if r is None: print(f"{kw['name']}: {f}:{n} test kodunda değil, dokunulmadı"); return 1
                yeni.setdefault(y, {})[r[0]] = r
            if not yer or any('rust2rattle: Rattle`da derlenmiyor' in open(y).read().split('\n')[b] for y, x in yeni.items() for b in x): print(f"{kw['name']}: testler elenemedi"); yaz(c); return 1
            for y, x in yeni.items():
                ls = open(y).read().split('\n')
                for b, i, g in sorted(x.values(), reverse=True): kapanan.append(f'{os.path.relpath(y, d)}: {ls[i].strip()[:60]}'); ls.insert(b, ' ' * g + KAPALI)
                open(y, 'w').write('\n'.join(ls))
    print(f'{len(kapanan)} test öğesi Rattle`da kapandı' if kapanan else 'testlerin hepsi derleniyor'); print('\n'.join('  ' + x for x in kapanan)); return 0

d = os.path.abspath(A.crate); son = 0
if A.test_ele: sys.exit(test_ele(d))
if A.kanit:
    kw = next((h for h in hedefler(d) if h['name'].endswith('.kanitli')), None)
    if not kw: print(f'{os.path.basename(d)}: kanıt hedefi yok'); sys.exit(0)
    son = 0 if A.yalniz_test else kanitla(kw, d)
    if not son and (A.testli or A.yalniz_test or A.yaz): son = kanitla(next(h for h in hedefler(d) if h['name'] == kw['name'] + '.tests'), d)
    if not son and A.yaz: hedef_yaz(kw, d)
    sys.exit(1 if son else 0)
kw = next(h for h in hedefler(d) if not h['name'].endswith('.kanitli'))
b = bagimliliklar(kw, d)
for test in ([False, True] if A.test else [False]):
    t = time.time(); o = os.path.join(GECICI, 'son')
    k, c = kos('bodies', kosul(kw, d, test), o + '.rtb', d, kw['root'], [*secenek(b), '--export-output', o + '.rtg'])
    print(f"{kw['name']}{' (testleriyle)' if test else ''}: {'DERLENİR' if k == 0 else 'düştü'} ({time.time()-t:.0f} sn)"); son |= k
    if k: yaz(c)
    elif test: son |= testler(kw, d, b)
sys.exit(1 if son else 0)
