#!/bin/bash
# Düz Rust'ta davranış korunuyor mu: asıl kaynağın ve port çıktısının `cargo test --lib` sayıları aynı olmalı.
cd "${IS:?iş dizini: içinde liste (crate-sürüm) ve kaynak/}"
say(){ timeout 900 cargo test --lib --no-fail-fast 2>&1 | awk '/^test result/{p+=$4;f+=$6} /^error/{e=1} END{printf "%s/%s%s",p+0,f+0,(e&&!p)?"(derlenmedi)":""}'; }
for c in $(cat liste); do mkdir kilit/$c 2>/dev/null || continue; rm -rf a_$c b_$c; cp -r kaynak/$c a_$c; cp -r a_$c b_$c
a=$(cd a_$c && say); rm -rf a_$c
(cd b_$c && timeout 1500 ${R2R:?rust2rattle} port --rattle ${RATTLE:?rattle-tr} . > ../$c.log 2>&1 </dev/null)
b=$(cd b_$c && say); r=$(grep '^| [a-z]' $c.log | cut -d'|' -f3 | cut -c1-40 | tr '\n' ';'); rm -rf b_$c
[ "$a" = "$b" ] && d=ayni || d=FARKLI
echo "$c $d asil=$a port=$b $r" >> sonuc.txt; done; echo TAMAM >> sonuc.txt
