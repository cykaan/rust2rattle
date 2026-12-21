#!/bin/bash
# Sunucunun ilk açılışında (cloud-init runcmd) çağrılır: depoları getirir, sonuçları 86xx portunda yayınlar,
# kayit-dene.sh'yi çalıştırır. Dikkat: `rattle/library` daldan gelir; derleyici <commit>'teki gibi kalır, kütüphane
# değişikliği derleyiciyle uyumlu olmalı (sunucu yedeği o commit'in derleyicisini taşır). Kullanım: sunucu-baslat.sh <rattle-tr commit> <kutuphaneler dalı> <port> [std hedefi ...]
set -u
C=${1:?commit}; DAL=${2:?dal}; PORT=${3:?port}; shift 3
S=/root/sonuc; mkdir -p $S; date -u > $S/basladi
(cd $S && setsid nohup python3 -m http.server "$PORT" < /dev/null > /dev/null 2>&1 &)
export HOME=/root; [ -f /root/.cargo/env ] && . /root/.cargo/env
cd /root/rattle-tr && git fetch -q origin "$DAL" && git checkout -q -f "$C" \
  && git checkout -q FETCH_HEAD -- kutuphaneler rattle/library >> $S/basladi 2>&1
rm -rf /root/rust2rattle && git clone -q --depth 1 https://github.com/cykaan/rust2rattle /root/rust2rattle >> $S/basladi 2>&1
exec bash /root/rust2rattle/scripts/kayit-dene.sh /root/rattle-tr /root/rust2rattle/scripts/kayit-listesi.txt $S "$@"
