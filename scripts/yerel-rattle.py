#!/usr/bin/env python3
"""Çevrilmiş bir crate'i sunucusuz, bazel'siz gerçek Rattle derleyicisiyle derler; `--test` ile testlerini de çalıştırır.

  yerel-rattle.py <crate dizini> [--kayit <rattle-tr>/kutuphaneler] [--derleyici <dizin>] [--rattle <rattle-tr>/rattle] [--test] [--ham]

<derleyici>: scripts/derleyici-paketi.sh çıktısının açılmış hâli (rattle, std/). <rattle>: std ve test sürücüsünün
kaynağı, derleyiciyle aynı commit'ten (nesneleri bir kez üretilip önbelleğe konur). KANIT YAPILMAZ: `.kanitli` hedefler
için yine Bazel gerekir. Kod en basit üreticiyle (`--baseline`) derlenir, yavaş çalışır; süre testleri yanıltır.
Bir projenin (uygulama) paketi de verilebilir: `yerel-rattle.py proje/crates/x`.
"""
import argparse, atexit, hashlib, os, re, shutil, subprocess, sys, tempfile, time
ap = argparse.ArgumentParser()
ap.add_argument('crate'); ap.add_argument('--kayit', default=os.environ.get('KAYIT', '')); ap.add_argument('--derleyici', default=os.environ.get('RATTLE_DERLEYICI', '/home/claude/derleyici'))
ap.add_argument('--rattle', default=os.environ.get('RATTLE_KAYNAK', '/home/claude/src/rattle-tr/rattle'))
ap.add_argument('--sure', default='60')
ap.add_argument('--test', action='store_true'); ap.add_argument('--ham', action='store_true')
A = ap.parse_args()
KAYIT = A.kayit if A.kayit.endswith('kutuphaneler') or not A.kayit else os.path.join(A.kayit, 'kutuphaneler')
R = os.path.join(A.derleyici, 'rattle'); STD = os.path.join(A.derleyici, 'std/external/rattle+/library')
ONB = os.path.join(A.derleyici, 'onbellek'); os.makedirs(ONB, exist_ok=True)
GECICI = tempfile.mkdtemp(prefix='yerel_'); atexit.register(shutil.rmtree, GECICI, True)

def hedefler(d):
    """BUILD.bazel'deki rattle_library'ler."""
    out = []
    class G(dict):
        def __missing__(self, k):
            return lambda *a, **kw: out.append((k, kw))
    exec(open(os.path.join(d, 'BUILD.bazel')).read(), G(glob=lambda *a, **k: [], load=lambda *a: None, package=lambda **k: None, True_=True))
    return [kw for k, kw in out if k == 'rattle_library']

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
    return w + (['--tests'] if test else [])

yapilan = {}
def kos(adim, w, cikti, d, kok, ek=()):
    komut = [R, adim, *w, '--threads', '2', '--output', cikti, *ek, kok]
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
def ozet(o): return hashlib.sha256(open(o + '.rti', 'rb').read()).hexdigest()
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
            p = subprocess.run([R, 'link', '--unproved', '--crate-name', f'{h}_h', '--output', e, *nesneler, e + '.rto'], capture_output=True, text=True, errors='replace'); k, c = p.returncode, p.stdout + p.stderr
        if k: print(f'test sürücüsü ({h}) düştü:'); yaz(c); return 1
    p = subprocess.run(['bash', os.path.join(A.rattle, 'bazel/run_tests.sh'), *exe, o + '.list', A.sure], cwd=d, capture_output=True, text=True, errors='replace')
    ls = (p.stderr + p.stdout).split('\n')
    kotu = [l for l in ls if l.strip() and not l.startswith(('ok ', 'ignored '))]
    print('\n'.join(ls if A.ham else kotu[-40:]))
    return p.returncode

d = os.path.abspath(A.crate); son = 0
kw = next(h for h in hedefler(d) if not h['name'].endswith('.kanitli'))
b = bagimliliklar(kw, d)
for test in ([False, True] if A.test else [False]):
    t = time.time(); o = os.path.join(GECICI, 'son')
    k, c = kos('bodies', kosul(kw, d, test), o + '.rtb', d, kw['root'], [*secenek(b), '--export-output', o + '.rtg'])
    print(f"{kw['name']}{' (testleriyle)' if test else ''}: {'DERLENİR' if k == 0 else 'düştü'} ({time.time()-t:.0f} sn)"); son |= k
    if k: yaz(c)
    elif test: son |= testler(kw, d, b)
sys.exit(1 if son else 0)
