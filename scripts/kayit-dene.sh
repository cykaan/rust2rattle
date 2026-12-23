#!/bin/bash
# rust2rattle: kayıt kütüphanelerini çevirip gerçek Rattle'da dener (Hetzner sunucusu ya da CI).
#
# Kullanım: kayit-dene.sh <rattle-tr dizini> <liste dosyası> <çıktı dizini> [std hedefi ...]
#   liste: her satır "ad sürüm seçenek"; seçenek "-" (yok), "k" (--kismi), "s" (--serdesiz) ya da "a,b" (--ozellikler a,b).
#          "git:sahip/depo commit seçenek": crates.io'da olmayan uygulama; yalnız kanıtsız hedefleri denenir (kanıt bu
#          boyda belleğe sığmaz, sunucuyu düşürür).
#          '#' ile başlayan satırlar atlanır. "//paket/...": kayıttaki hedefin kendisi (kutuphaneler/ içinde).
#   std hedefi: rattle/ içinden ayrıca denenecek Bazel hedefleri (ör. //tests/library/paths:boxed_text_test).
# Çıktı dizini: simdi (şu an ne yapılıyor), adim ("bitti"), kurulum, <ad>.port, <ad>.bazel, <ad>.hatalar,
#   ozet.txt (tablo), hatalar.txt (her crate'in ilk hataları konumlarıyla). Ağ üzerinden okunacak şekilde düz metin.
# Ortam: RUST2RATTLE (hazır ikili; yoksa betiğin yanındaki depodan derlenir), BAZEL_ONBELLEK (disk önbelleği).
set -u
R=${1:?rattle-tr dizini}; L=${2:?liste}; S=${3:?çıktı dizini}; shift 3
mkdir -p "$S"
export HOME=${HOME:-/root}
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
ONB=${BAZEL_ONBELLEK:-$HOME/bazel-onbellek}
BURASI=$(cd "$(dirname "$0")/.." && pwd)

{
  echo "== $(date -u)"
  # Rust araçları: kararlı sürüm (gece sürümü derleme betiklerini başka yola sokar: anyhow, thiserror).
  rustup default stable && rustc --version
  rustup component add rust-analyzer rust-src rustfmt
  command -v bazel || { curl -fsSL -o /usr/local/bin/bazel \
    https://github.com/bazelbuild/bazelisk/releases/download/v1.25.0/bazelisk-linux-amd64 && chmod +x /usr/local/bin/bazel; }
  if [ -z "${RUST2RATTLE:-}" ]; then
    # Önceki turun boşta bekleyen bazel sunucuları belleği tutar (her proje için bir tane); derleme bellek
    # yetmediği için öldürülüyordu (ölçüm 7, tur 3).
    for d in "$S"/../tur*/kaynak/*/; do
      if [ -f "$d/MODULE.bazel" ]; then (cd "$d" && timeout 60 bazel shutdown) > /dev/null 2>&1; fi
    done
    { (cd "$BURASI" && cargo build --release -q) || (cd "$BURASI" && cargo build --release -q -j 2); } \
      && RUST2RATTLE="$BURASI/target/release/rust2rattle"
  fi
  echo "rust2rattle: $RUST2RATTLE ($(cd "$BURASI" && git log --oneline -1 2>/dev/null))"
  echo "rattle-tr: $(cd "$R" && git log --oneline -1) ; değişen: $(cd "$R" && git status --short | wc -l) dosya"
} > "$S/kurulum" 2>&1
export RUST2RATTLE=${RUST2RATTLE:?rust2rattle derlenmedi, $S/kurulum}

# Bir bazel günlüğünden ilk hatalar ve konumları.
hatalar() {
  awk '/^error/ { print substr($0,1,200); n=3; next } n>0 && /-->|^ *[0-9]+ \|/ { print substr($0,1,200); n-- }' "$1" \
    | awk '!seen[$0]++' | head -24
}

# Bir projenin kanıtsız Rattle hedefleri (kütüphane ve testi): `.kanitli`, `_kanitli_test` ve `_rust` hariç.
kanitsiz() {
  find "$1" -name BUILD.bazel -not -path '*/target/*' -not -path '*/bazel-*' | sort | while read -r b; do
    p=$(dirname "${b#"$1"/}"); [ "$p" = . ] && p=""
    grep -oE '^    name = "[^"]+"' "$b" | cut -d'"' -f2 | grep -vE '\.kanitli$|_kanitli_test$|_rust$' | sed "s|^|//$p:|"
  done
}

for hedef in "$@"; do
  ad=std_$(echo "$hedef" | tr '/:' '__' | sed 's/^_*//')
  echo "$hedef" > "$S/simdi"
  (cd "$R/rattle" && timeout 3600 bazel test --disk_cache="$ONB" --keep_going --test_output=errors "$hedef") > "$S/$ad.bazel" 2>&1
  echo "bazel çıkış: $?" >> "$S/$ad.bazel"
  hatalar "$S/$ad.bazel" > "$S/$ad.hatalar"
done

D=$S/kaynak; mkdir -p "$D"
grep -v '^\s*#' "$L" | while read -r ad v oz; do
  [ -z "$ad" ] && continue
  echo "$ad" > "$S/simdi"
  # "//paket/..." satırı: kayıttaki (kutuphaneler/) hedefin kendisi; bir girdi değişince ona bağlı olanları sınamak için.
  case "$ad" in //*)
    k=kayit_$(echo "$ad" | tr '/:.' '___' | sed 's/^_*//; s/_*$//')
    # Kayıt kök modül olarak çalışmaz (Rattle'ın yolunu kök verir): kayda bağlı, çevrilmiş bir crate'in içinden
    # denenir (listede önce hashbrown gibi biri gelmeli).
    kok=$(dirname "$(grep -l rattle_kutuphaneler "$D"/*/MODULE.bazel 2>/dev/null | head -1)")
    (cd "$kok" && timeout 5400 bazel test --disk_cache="$ONB" --keep_going --test_output=errors "@rattle_kutuphaneler$ad") > "$S/$k.bazel" 2>&1
    echo "bazel çıkış: $?" >> "$S/$k.bazel"
    hatalar "$S/$k.bazel" > "$S/$k.hatalar"
    continue ;;
  esac
  # "paket - -": derleyiciyi ve std arayüzlerini indirilecek tek dosyada toplar (önünde derlenmiş bir crate olmalı).
  if [ "$ad" = paket ]; then
    kok=$(dirname "$(ls "$D"/*/MODULE.bazel 2>/dev/null | head -1)")
    bash "$BURASI/scripts/derleyici-paketi.sh" "$kok" "$S/derleyici.tar.gz" > "$S/paket.log" 2>&1 < /dev/null
    continue
  fi
  case "$ad" in git:*)
    depo=${ad#git:}; k=uygulama_$(basename "$depo"); y=$D/$k
    rm -rf "${y:?}"
    if ! { git clone -q "https://github.com/$depo" "$y" && git -C "$y" checkout -q "$v"; }; then
      echo "indirilemedi" > "$S/$k.port"; continue
    fi
    E=""
    case "$oz" in -|"") ;; *) E="--ozellikler $oz" ;; esac
    (cd "$y" && timeout 5400 "$RUST2RATTLE" port --rattle "$R" $E .) > "$S/$k.port" 2>&1
    if [ -f "$y/MODULE.bazel" ]; then
      kanitsiz "$y" > "$S/$k.hedefler"
      (cd "$y" && timeout 5400 bazel test --disk_cache="$ONB" --keep_going --test_output=errors $(cat "$S/$k.hedefler")) > "$S/$k.bazel" 2>&1
      echo "bazel çıkış: $?" >> "$S/$k.bazel"
    else
      echo "port Bazel dosyası üretmedi" > "$S/$k.bazel"
    fi
    [ -f "$y/MODULE.bazel" ] && (cd "$y" && timeout 60 bazel shutdown) > /dev/null 2>&1
    hatalar "$S/$k.bazel" > "$S/$k.hatalar"
    continue ;;
  esac
  rm -rf "$D/$ad-$v"
  if ! curl -fsSL -A "rattle-ready (github.com/cykaan/rattle-ready)" "https://static.crates.io/crates/$ad/$ad-$v.crate" | tar xz -C "$D"; then
    echo "indirilemedi" > "$S/$ad.port"; continue
  fi
  E=""
  case "$oz" in -|"") ;; k) E="--kismi" ;; s) E="--serdesiz" ;; *) E="--ozellikler $oz" ;; esac
  (cd "$D/$ad-$v" && timeout 2400 "$RUST2RATTLE" port --rattle "$R" $E .) > "$S/$ad.port" 2>&1
  if [ -f "$D/$ad-$v/MODULE.bazel" ]; then
    (cd "$D/$ad-$v" && timeout 5400 bazel test --disk_cache="$ONB" --keep_going --test_output=errors //...) > "$S/$ad.bazel" 2>&1
    echo "bazel çıkış: $?" >> "$S/$ad.bazel"
    (cd "$D/$ad-$v" && timeout 60 bazel shutdown) > /dev/null 2>&1
  else
    echo "port Bazel dosyası üretmedi" > "$S/$ad.bazel"
  fi
  hatalar "$S/$ad.bazel" > "$S/$ad.hatalar"
done

# Özet: her crate için port sonucu, Bazel sonucu, hata sayısı.
{
  printf "%-14s | %-8s | %-12s | %s\n" "crate" "port" "rattle" "ilk hata"
  for f in "$S"/*.bazel; do
    a=$(basename "$f" .bazel)
    p=$(grep -m1 -E '^\| [a-z_0-9]+ \|' "$S/$a.port" 2>/dev/null | awk -F'|' '{print $3}' | cut -c2-8)
    c=$(grep -m1 '^bazel çıkış:' "$f" | awk '{print $3}')
    case "$c" in 0) r="GEÇTİ" ;; 4) r="DERLENDİ" ;; "") r="çalışmadı" ;; *) r="DÜŞTÜ($c)" ;; esac
    if grep -q 'PASSED' "$f" && [ "$c" != 0 ]; then r="KISMEN"; fi
    h=$(head -1 "$S/$a.hatalar" 2>/dev/null | cut -c1-90)
    printf "%-14s | %-8s | %-12s | %s\n" "$a" "${p:--}" "$r" "$h"
  done
  echo
  echo "leads back: $(grep -l 'leads back to it' "$S"/*.bazel 2>/dev/null | xargs -r -n1 basename | tr '\n' ' ')"
} > "$S/ozet.txt"
for f in "$S"/*.hatalar; do echo "== $(basename "$f" .hatalar)"; cat "$f"; done > "$S/hatalar.txt"
echo bitti > "$S/adim"
