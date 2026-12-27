#!/usr/bin/env python3
"""`kural boylu`'nun bıraktığı sarma ve açma işlevlerinin (`&U::ArrayType<T>` → `&Array<T, U>`) kanıtını yazar: proofs/Lib.antt.
  sarma-kaniti.py <crate dizini>     (ortam yerel-rattle.py ile aynı: RATTLE_DERLEYICI, RATTLE_KAYNAK, KAYIT)
Kanıt kalıptan gelir (scripts/sarma/); crate'e göre değişen her şey (işlevin kanıttaki adı, koşullarının sırası, tipin
gizli parametreleri) derleyiciye sorulur. Sonunda işlevler tek tek denetlenir; geçmeyen varsa çıkış 1."""
import os, re, subprocess, sys, time

BURASI = os.path.dirname(os.path.abspath(__file__)); D = os.path.abspath(sys.argv[1]); LIB = os.path.join(D, 'proofs', 'Lib.antt')
BUILD = open(os.path.join(D, 'BUILD.bazel')).read(); C = re.search(r'name = "(\w+)"', BUILD)[1]
SORU = 85  # derleyici bir seferde en çok 100 hata yazar
BAS = f'''from RattleGenerated.Prelude use ThisTarget
mod proofs {{𝓁}} ⦃this_target : ThisTarget⦄ where
from Prim.Native.Nat use ℕ
use Rattle.{C}.contracts {{𝓁}} as contracts
use Rattle.{C}.types {{𝓁}} as types
use Rattle.{C}.crate.goals {{𝓁}} as goals
from RattleAssertions.Assertion {{𝓁}} use Resources
from RattleOwnership.Setting {{𝓁}} use Setting
'''

IMZA = '-- Bu dosyayı scripts/sarma-kaniti.py yazdı; elle değiştirme.\n'

def kos(parca, metin):
    if metin is None:
        if os.path.exists(LIB): os.remove(LIB)
    else:
        os.makedirs(os.path.dirname(LIB), exist_ok=True); open(LIB, 'w').write(metin if metin.startswith(IMZA) else IMZA + metin)
    p = subprocess.run([sys.executable, os.path.join(BURASI, 'yerel-rattle.py'), '--kanit', '--zorla', '--ham', *(['--parca', parca] if parca else []), D], capture_output=True, text=True, errors='replace')
    return p.returncode, p.stdout + p.stderr
def hatalar(c): return c.split('\nerror: ')[1:]
def duz(s): return re.sub(r'\s+', ' ', s)
def son(neden, c=''): print(f'sarma-kaniti: {neden}'); print(c[-3000:]); sys.exit(1)

def isaretler():
    """`// sarma: <tür>` yazan işlevler: (dosya, ilk satır, son satır) → tür."""
    out = []
    for r, _, fs in os.walk(os.path.join(D, 'src')):
        for f in fs:
            y = os.path.join(r, f); ss = open(y).read().split('\n')
            for i, s in enumerate(ss, 1):
                m = re.match(r'\s*// sarma: (\w+)$', s)
                if m:
                    bas = next(j for j in range(i, 0, -1) if re.search(r'\bfn \w+', ss[j - 1]))
                    out.append((os.path.relpath(y, D), bas, m[1], re.search(r'\bfn (\w+)', ss[bas - 1])[1]))
    return out

def sarilan():
    """Sarmalayan tipin adı: işaretin altındaki boş dizinin öğesi."""
    ws = {m for r, _, fs in os.walk(os.path.join(D, 'src')) for f in fs for m in re.findall(r'let _r2r_empty: \[(\w+)\b', open(os.path.join(r, f)).read())}
    if len(ws) != 1: son(f'tek bir sarmalayan tip beklenirdi: {sorted(ws)}')
    return ws.pop()

def adlar(isaret, W):
    """İşlevlerin kanıttaki adları: kanıtsız denemede derleyici her biri için söyler."""
    c = kos(f'impl-{W}-', None)[1]; bulunan = {}
    for ad in set(re.findall(r'`(impl-[^`\s]+?)(?:-by_hand)?`', c)):
        for y, _, tur, f in isaret:
            if ad.endswith('-' + f): bulunan.setdefault((y, f, tur), set()).add(ad)
    eksik = [f for y, _, tur, f in isaret if len(bulunan.get((y, f, tur), ())) != 1]
    if eksik: son(f'kanıttaki adı bulunamadı: {", ".join(eksik)}', c)
    return {next(iter(a)): t for (_, _, t), a in bulunan.items()}

def gizli(F):
    """Bazı std tipleri gizli parametre ister; ne istediğini derleyici satırıyla yazar."""
    c = kos(F, BAS + f'mod _ ⦃R : Resources⦄ ⦃S : Setting⦄ where\n  m0 : goals.{F}\n  m0 G B x uses met _ = ?a\n')[1]
    al = ''.join(l.strip() + '\n' for l in c.split('\n') if re.match(r'\s+from \S+ use \S+-Hidden\s*$', l))
    m = re.search(r'\.\. \{𝓁\} : ((?:⦃[^⦄]*⦄ → )+)\.\.', c)
    return al, m[1] if m else ''

def kosullar(F, al, giz):
    out = {}
    for bas in range(0, 2000, SORU):
        s = BAS + al + 'mod _ ⦃R : Resources⦄ ⦃S : Setting⦄ where\n' + ''.join(f"  m{k} : {giz}goals.{F}\n  m{k} G B x uses met _ = let z : ℕ = met{'.1' * k}.0 in ?s{k}\n" for k in range(bas, bas + SORU))
        c = kos(F, s)[1]; yeni = 0
        for e in hatalar(c):
            e = duz(e); q = re.search(r'\| m(\d+) G B x', e); a = re.search(r'B\.witnesses \((.*)', e)
            if q and a: out[int(q[1])] = a[1]; yeni += 1
        if yeni < SORU: return out
    son('koşul listesi bitmedi')

def yerler(kos_, U='U'):
    """Kalıbın aradığı koşulların `met` içindeki yeri; sarmalanan alanın ve tanığın adı."""
    def yer(bas, n=0):
        ks = [k for k, v in sorted(kos_.items()) if v.startswith(bas)]
        if len(ks) <= n: son(f'beklenen koşul yok: {bas}')
        return 'met' + '.1' * ks[n] + '.0'
    m = next((m for v in kos_.values() if (m := re.match(rf'part_is x\.(\S+)-witness 1 x\.{U}-table\)', v))), None)
    a = next((n for v in kos_.values() if (n := re.match(r'relaxed at_any_time \(family_lasts 0 x\.(\S+?)\)\)', v))), None)
    if not m or not a: son('sarmalanan alanın ilişkili tipi bulunamadı')
    tanik, alan, yin = m[1] + '-witness', a[1], f'{U}-R2rIter'
    # Gizli tanıkların sırası: önce özelliğin kendi üst özellikleri, sonra onlarınkiler.
    sira, kuyruk = [], [tanik]
    while kuyruk:
        w = kuyruk.pop(0)
        for v in (kos_[k] for k in sorted(kos_)):
            q = re.match(rf'part_is x\.{re.escape(w)} \d+ x\.(\S+-witness)\)', v)
            if q and q[1] not in sira: sira.append(q[1]); kuyruk.append(q[1])
    return tanik, alan, sira, {
        'TABLO': yer(f'part_is x.{tanik} 1 x.{U}-table)'), 'ALIR': yer(f'takes_arguments x.{U}-table)'), 'PARCALAR': yer('family_parts '),
        'SURER': yer(f'relaxed at_any_time (family_lasts 0 x.{alan})'), 'OMRU': yer(f'family_lives 0 x.{alan})'),
        'YIN_SURER': yer(f'relaxed at_any_time (family_lasts 0 x.{yin})'), 'YIN_OMRU': yer(f'family_lives 0 x.{yin})'),
        'T_OMRU': yer('relaxed (throughout x.T-lives) (lasts_the_call (life_in x.T.name'), 'U_OMRU': yer('relaxed (throughout (nil {A = ℕ})) (lasts_the_call (life_in x.U.name'),
    }

def doldur(kalip, F, W, al, giz, yer):
    tanik, alan, sira, konum = yer; tl = ' '.join('x.' + t for t in sira)
    muhur = lambda bas: ''.join(f'(⊑_append (either_way (is_sealed x.{t} nothing) {bas}) ' for t in sira) + '⊑_static' + ')' * len(sira)
    s = open(os.path.join(BURASI, 'sarma', kalip + '.antt')).read()
    s = s.replace('@AD', f'types.@W-name x.T.name x.U.name x.@TANIK T (x.U-R2rIter.name x.T) {tl}')
    s = s.replace('@KAYNAK', f'contracts.@W-source S.declarations x.T x.U x.@TANIK source (at_types 0 x.U-R2rIter x.T) {tl}')
    s = re.sub(r'@MUHUR\((during|κ)\)', lambda m: muhur(m[1]), s)
    for a, v in konum.items(): s = s.replace(f'@{a}@', v)
    for a, v in {'@GIZLI_AL': al, '@GIZLI': giz, '@TANIK': tanik, '@ALAN': alan, '@CRATE': C, '@F': F, '@W': W}.items(): s = s.replace(a, v)
    return s

if __name__ == '__main__':
    t = time.time(); de = lambda s: print(f'{s} ({time.time() - t:.0f} sn)', flush=True)
    isaret = isaretler()
    if not isaret: print('sarma işlevi yok'); sys.exit(0)
    if os.path.exists(LIB) and not open(LIB).read().startswith(IMZA): son('proofs/Lib.antt var ve bu araç yazmamış; dokunulmadı')
    W = sarilan(); ads = adlar(isaret, W); de(f'{len(ads)} işlev: {", ".join(sorted(ads))}')
    ilk = min(ads); al, giz = gizli(ilk); yer = yerler(kosullar(ilk, al, giz)); de('koşullar okundu')
    metin = IMZA + doldur('ortak', '', W, al, giz, yer) + '\n'.join(doldur(ads[F], F, W, al, giz, yer) for F in sorted(ads))
    k, c = kos(f'impl-{W}-', metin)
    if k: son('sarma işlevleri kanıtlanamadı', c)
    de('sarma işlevlerinin hepsi kanıtlandı: proofs/Lib.antt')
