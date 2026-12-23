#!/bin/bash
# Kurulu derleyiciyi ve std'nin arayüzlerini tek pakette toplar: hata katmanları sunucusuz, küçük bir makinede görülsün.
#   derleyici-paketi.sh <bir kez derlenmiş proje> <çıktı.tar.gz>
# İçinde: rattle (derleyici), std/ (*.rti, *.rtc), komutlar.txt (o projenin Rattle adımlarının tam komutları).
set -u
P=${1:?proje}; O=${2:?çıktı}
G=$(mktemp -d); cd "$P" || exit 1
# Sonuçlar önbellekten geldiyse ara dosyalar (derleyici, arayüzler) diske inmemiştir: hepsini indirt.
bazel clean > /dev/null 2>&1
bazel build --disk_cache="${BAZEL_ONBELLEK:-$HOME/bazel-onbellek}" --remote_download_outputs=all //... 2>&1 | tail -5
bin=$(bazel info bazel-bin 2>/dev/null)
# `strip` yapma: derleyicinin sonradan eklenen bölümlerini atıyor, dosya açılır açılmaz çöküyor.
cp -L "$bin/external/rattle+/rattle" "$G/rattle"
(cd "$bin" && find -L . \( -name '*.rti' -o -name '*.rtc' \) -path '*library*' | tar czf "$G/std.tgz" -h -T -)
(cd "$bin" && find -L . -name '*.rt*' -path '*library*' -printf '%s %p\n' | sort -rn | head -40) > "$G/boyutlar.txt"
bazel aquery --output=text 'mnemonic("Rattle.*", //...)' > "$G/komutlar.txt" 2> "$G/aquery.log"
tar czf "$O" -C "$G" .; ls -l "$O"; rm -rf "$G"
