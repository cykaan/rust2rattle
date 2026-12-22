#!/bin/bash
# Tek sunucuda art arda ölçüm: her düzeltmede yeni sunucu açmamak için. Kullanım (cloud-init):
#   sunucu-dongu.sh <rattle-tr commit> <kutuphaneler dalı> <port>
# Dalın kökündeki `deneme-istek.txt`: ilk satır `r2r <rust2rattle dalı>`, kalanı kayit-listesi biçimi ("ad sürüm seçenek").
# Dal ya da rust2rattle dalı değişince liste yeniden denenir; sonuçlar <port>'ta tur1/, tur2/ .. altında.
# Sunucuyu silmek yine açanın işi (kapansa da ücret yazar).
set -u
C=${1:?commit}; DAL=${2:?dal}; PORT=${3:?port}
S=/root/sonuc; mkdir -p $S; date -u > $S/basladi
(cd $S && setsid nohup python3 -m http.server "$PORT" < /dev/null > /dev/null 2>&1 &)
export HOME=/root; [ -f /root/.cargo/env ] && . /root/.cargo/env
R=/root/rattle-tr; Q=/root/rust2rattle; n=0; once=""
rm -rf $Q; git clone -q https://github.com/cykaan/rust2rattle $Q >> $S/basladi 2>&1
cd $R && git checkout -q -f "$C" >> $S/basladi 2>&1
while :; do
  cd $R && git fetch -q origin "$DAL" && dal=$(git rev-parse FETCH_HEAD)
  ref=$(git show "$dal:deneme-istek.txt" 2>/dev/null | awk '$1=="r2r"{print $2; exit}'); ref=${ref:-main}
  cd $Q && git fetch -q origin "$ref" && r2r=$(git rev-parse FETCH_HEAD)
  if [ -n "$dal" ] && [ -n "$r2r" ] && [ "$dal$r2r" != "$once" ]; then
    once="$dal$r2r"; n=$((n+1)); T=$S/tur$n; mkdir -p $T
    git checkout -q -f "$r2r"
    cd $R && rm -rf kutuphaneler && git checkout -q -f "$dal" -- kutuphaneler rattle/library
    git show "$dal:deneme-istek.txt" | grep -v '^r2r ' > $T/istek
    echo "$n" > $S/tur
    bash $Q/scripts/kayit-dene.sh $R $T/istek $T > $T/is.log 2>&1
  fi
  sleep 20
done
