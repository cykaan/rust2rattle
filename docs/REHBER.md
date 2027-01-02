# rust2rattle rehberi

> Araç raporlarını artık İngilizce yazar. Bu rehberdeki Türkçe çıktılar için komuta `--tr` ekleyin ya da `RUST2RATTLE_LANG=tr` yazın.

Komutların ayrıntısı, neye nasıl baktıkları ve Rustreal üzerindeki ölçümler. Kısa tanıtım: [README](../README.md).

Rust projelerini [Rattle](https://github.com/cykaan/rattle-tr)'a taşımaya hazırlayan araç. Kodun
dış dünyaya (dış kütüphanelere, tarayıcıya, işletim sistemine) dokunan kısmını ince bir kabuğa
ayırır; geri kalan saf Rust, Rattle'da olduğu gibi derlenip kanıtlanabilir hale gelir.

| Komut | Ne yapar |
|---|---|
| `rust2rattle <proje>` | Rapor: her fonksiyon taşınabilir mi, kabuk mu, dışa bağlı mı |
| `rust2rattle kabukla <proje>` | Dışa dokunan kodu her dosyanın yanındaki `<ad>_kabuk.rs`'e taşır |
| `rust2rattle incelt <proje>` | Kabuğa giden fonksiyonların içindeki saf hesabı geri alır |
| `rust2rattle uyum --rattle <rattle-tr> <proje>` | Rattle derleyicisi olmadan, takılacağı yerleri işaretler |
| `rust2rattle port --rattle <rattle-tr> <proje>` | Hepsi bir arada: kabuklar, inceltir, denetler, köprüleri kurar, `cargo check` ile sınar, Bazel dosyalarını yazar |
| `rust2rattle kopru <kabuk.rs>` | Kabukla Rattle arasındaki köprüyü üretir: Rust tarafı, `kopru.rt`, Rattle tarafı |
| `rust2rattle bagla <proje>` | Rust'ta kalan işleri Rattle programına bağlar (`port` kendisi yapar) |
| `rust2rattle betik <proje>` | Derleme betiğini bir kez çalıştırır, açtığı `cfg`'leri `rattle` özelliğine bağlar |
| `rust2rattle tipyaz <proje>` | `as *const _` / `as *mut _` dönüşümlerinde `_` yerine hedef tipi yazar (rust-analyzer) |

```sh
cargo run --release -- /rust/projesinin/yolu > rapor.md
```

## Rapor

### Neye bakar

Bir fonksiyon şu durumlarda **dışa bağlı** sayılır:

- **Dış kütüphane:** `Cargo.toml`'da `path = ...` ile gelmeyen bir kütüphaneyi kullanıyorsa. Bu, üç yoldan olabilir: doğrudan çağırarak, `use x::*` ile toplu içe aktararak ya da dış tipte bir alana (`self.alan`) dokunarak.
- **Makro:** Rattle'ın standart kütüphanesinde olmayan bir makro kullanıyorsa (`format!`, `println!`, `vec!` gibi olanlar Rattle'da da var).
- **`unsafe`.**
- **Dolaylı:** Dışa bağlı başka bir fonksiyonu çağırıyorsa.

Şu iki durum ise engel değildir, rapora sadece not olarak düşülür:

- **Kayan nokta (`f32`/`f64`):** Rattle'da var, ama kanıtı daha zor.
- **İşletim sistemi (`std::fs`, `std::net`, `std::thread`…) ve `async`:** Rattle'da var, ama kanıtı daha zor.

Bir de **sınır**: `kabuk.rs` dosyalarındaki ya da bir `kabuk/` klasöründeki fonksiyonlar. Bunlar tarayıcıya, ekran kartına ya da dış bir kütüphaneye açılan ince kapılardır; Rattle'da dış fonksiyon (FFI) olurlar ve sözleşmeleri kanıtsız kabul edilir. Onları çağıran fonksiyon dışa bağlı sayılmaz.

`--var glam,serde` seçeneği, Rattle'a taşınmış (paket deposunda olan) kütüphaneleri engel saymaz.

Testler (`#[test]`, `#[cfg(test)]`) taşınmaz, raporda da yer almaz. İleride sözleşmeler bunlardan çıkarılacak.

## Bilinen sınırlar

- Metot çağrıları (`x.ad()`) tipe göre değil, aynı crate içinde ada göre eşlenir. Bu yüzden rapor bazen temkinli davranıp bir fonksiyonu gereğinden fazla "dolaylı" sayabilir.
- `use x::*` ile gelen adlardan yalnız büyük harfle başlayanlar (tipler) dış sayılır.
- Makroların içindeki kod okunmaz.

## Test

```sh
cargo test
```

`tests/ornek` küçük bir örnek projedir; her kuralın bir örneği oradadır.

## Kabukla: dışa bağlı kodu otomatik ayırmak

```sh
rust2rattle kabukla --var glam <proje-klasörü>
```

Dosyaları yerinde değiştirir; önce commit atın. Dış kütüphaneye doğrudan dokunan her şey
(fonksiyon, metot, tip, `impl ... for`, `extern` bloğu, dış öznitelikli öğe) dosyanın yanındaki
`<ad>_kabuk.rs` dosyasına taşınır. Bunlara yalnız çağrı yapan fonksiyonlar yerinde kalır ve
taşınabilir olur. Taşınan öğeler `pub(crate)` olur; kabuk `use super::*` ile dosyayı, dosya
`pub use kabuk::*` ile kabuğu görür, yani kodun geri kalanı değişmeden derlenir.

Rustreal'in orijinalinde (821 fonksiyon): dışa bağlı 173 → 0, taşınabilir 648 → 684.
Bütün crate'ler uyarısız derlendi, 229 testin hepsi geçti, `rr check` çıktısı bire bir aynı.

Yapmadıkları: satır içi `mod x { ... }` içine girmez; taşınan gövdede `super::`/`self::` ile
başlayan yolları düzeltmez. Dışa dokunan fonksiyonun içindeki saf hesabı `incelt` geri alır.

## İncelt: kabuktaki saf hesabı geri almak

```sh
rust2rattle incelt --var glam <proje-klasörü>                                 # bilgisayar crate'leri
rust2rattle incelt --hedef wasm32-unknown-unknown --var glam <proje-klasörü>  # tarayıcı crate'leri
```

`kabukla`dan sonra çalışır, dosyaları değiştirir. Kabuktaki her fonksiyonda dışa dokunmayan art
arda satırları (en az 3) bulur, rust-analyzer'ın "Extract into function" düzeltmesiyle yeni
fonksiyona çıkarır (parametre ve dönüş tiplerini o yazar), yeni fonksiyon safsa dosyaya taşır.
Her crate'ten sonra `cargo check --all-features` çalışır; derlenmeyen parça yasaklanır ve crate
baştan inceltilir, yani sonuçta yalnız derlenen değişiklik kalır.

Nereye bakar: kabuk fonksiyonunun art arda saf satırları; `for`/`if`/`while`/`match` gövdeleri
(`#[cfg]`li olanlar dahil: çıkan parça o korumayı taşır); dışa dokunan bir satırın içindeki büyük
(en az 60 karakter) saf alt ifadeler: argümanlar, işlenenler, atamanın sağ tarafı, koşullar. Yer
gösteren ifadeye (`self.v`, `&mut x`, metodun alıcısı, `match`/`if let`'in konusu) dokunmaz.

rust-analyzer'ın sık bozduğu iki kalıp baştan elenir: `self`'ten ödünç alınmış bir değerin
kapsamında (`for c in &mut self.x`, `if let .. = &mut self.y`, `match self.z`) `self`'i kullanan
parça (ikinci ödünç alma), ve kendisi dışında tanımlı bir değişkene yazan parça (`i += 1`;
rust-analyzer onu `&mut` geçirip yanlış kod yazar). Her tur önce tüm özelliklerle derlenir;
varsayılan derleme yalnız o temizse yapılır.

Rustreal'in orijinalinde, `kabukla`dan sonra: taşınabilir 679 → 772, kabuktaki kod 9.927 → 9.461
satır. Bilgisayar geçişi 46 sn, tarayıcı geçişi 191 sn (elemeden önce yaklaşık 45 dk; webgl tek
başına 985 sn'den 100 sn'ye, 21 başarısız turdan 1'e, bedeli 1 parça). Bütün crate'ler iki
özellik takımıyla uyarısız derlendi, 229 testin hepsi geçti, `rr check` çıktısı ve tarayıcıda
600 karelik oyunun ekran görüntüleri (webgl ve thin) orijinalle bire bir aynı.

Yapmadıkları: dış tipte değeri olan satırı (parametre dış tipteyse) almaz; kapanışların (`|x| ..`)
içine girmez; kodu yeniden tasarlamaz (elle yapılan Rustreal fork'u 880'e bu sayede çıktı).

Gerekenler: `rust-analyzer` ve `rust-src` (`rustup component add rust-analyzer rust-src`).
`RUST2RATTLE_RA` ve `RUST2RATTLE_CARGO` başka bir rust-analyzer/cargo göstermek içindir.
Tarayıcı crate'i (bağımlılıklarında `web-sys` ya da `wasm-bindgen` olan) yalnız tarayıcı
hedefiyle, diğerleri yalnız bilgisayar hedefiyle işlenir; öbür hedefte kod kapalı kalır.

## Uyum: Rattle derleyicisini beklemeden engelleri bulmak

```sh
rust2rattle uyum --var glam --rattle <rattle-tr-deposu> <proje-klasörü>
```

Kabuk dışındaki kodu Rattle'ın Rust lehçesinin (`.rs` dosyaları) kurallarına göre tarar. Kaynaklar
`rattle/docs/REFERENCE.md` ("What is missing"), `rattle/tests/dialect/README.md` ("Limits") ve
Rattle'ın kütüphanesi (`rattle/library`) ile depodaki taşınmış kütüphaneler (`kutuphaneler/`).

- **Engel:** `static mut`, `union`, `repr(C/packed/u128/i128)`, `asm!`, `include_bytes!`,
  `core::arch`, `#[link]`, `extern "system"`, standart olmayan `derive` (prosedürel makro),
  `build.rs`, yazılmış `clone_from`, `as *const _`, ve Rattle'ın kütüphanesinde hiç tanımlı
  olmayan metot/fonksiyon adları.
- **Not:** f32/f64'ün `sin`, `cos`, `atan2`, `hypot`, `exp`, `powf` gibi fonksiyonları. Rattle bunları
  f64'te hesaplayıp bir kez daha yuvarlar; sonuç Rust'tan son basamakta ayrılabilir.

Rustreal'de (fork): kabuk dışında tek engel fabrikanın program başlatması (`std::process::Command`,
Rattle'da yok); rust2rattle artık bunu dışa bağlılık sayar, `kabukla` kabuğa taşır. `rr_nav`'da engel yok.

Ad düzeyinde bakar: metodun hangi tipte çağrıldığını bilmez (aynı adlı başka tipin metodu varsa
kaçırır). Kesin sonuç derleyiciyle alınır.

Ölçülenler (Rustreal, tarayıcıda 600 kare, `rustreal-rattle/bench/tarayici`):
- Rattle'ın lehçesinde tam sayı taşması programı durdurur (Rust'ın sürüm derlemesi sarar).
  Taşma denetimleri açık derlenen oyuncu 600 karede hiç durmadı, görüntüler bire bir aynı.
- `rr_nav`'ın 15 `sin`/`cos`/`atan2`/`hypot` çağrısı Rattle gibi yuvarlanınca ilk 400 kare aynı;
  600. karede 518.400 pikselin 22'si değişti (en çok 14/255). Gözle görülmez, ama bire bir
  karşılaştıran testler küçük sapma görür.

## Lisans

[Apache-2.0](../LICENSE). Ücretsiz; ticari işlerde de kullanılabilir, değiştirilebilir ve
dağıtılabilir. Tek şart kredi: rust2rattle'ı ya da ondan türetilen bir işi dağıtan herkes
[NOTICE](../NOTICE) dosyasındaki atfı (rust2rattle ve yapımcısı Kaan, github.com/cykaan) korumak
zorundadır. Atıf, dağıtılan işin NOTICE dosyasında, belgelerinde ya da kendi gösterdiği bir
"hakkında" ekranında yer almalıdır (Apache-2.0, madde 4d). Değiştirilen dosyalarda değişikliğin
yapıldığı belirtilmelidir.

Katkı gönderen herkes, aksini açıkça belirtmedikçe katkısını bu lisansla vermiş sayılır.

## Köprü (`kopru`)

Komutların İngilizce adları da çalışır: `shell` (kabukla), `thin` (incelt), `check` (uyum),
`bridge` (kopru); seçenekler `--target` (--hedef), `--ported` (--var).

Rattle kabuğu Rust'ta bırakır ve ona yabancı fonksiyon sınırından ulaşır; bu sınırdan yalnız sayılar,
sayı dilimleri, metin ve opak tipler geçer. `rust2rattle kopru <kabuk.rs>` kabuğun açık (`pub`)
yapılarını ve fonksiyonlarını okur, yanına üç dosya yazar:

- `<kabuk>_kopru.rs`: Rattle'ın çağırdığı düz Rust fonksiyonları (kabuğa `#[cfg(feature = "kopru")]` ile bağlanır),
- `kopru.rt`: aynılarının `extern "Rust"` bildirimi (`rust_path`: `<paket>_rust::kopru`, Bazel'deki adla),
- `rattle_<kabuk>.rs`: Rattle derlemesinde kabuğun yerine geçen, aynı arayüzü köprüden geçiren dosya.

Kalıplar: dizi → dilim; dizi dilimi ya da vektörü → düz dilim; dizi ya da demet dönüşü → çıkış
dilimi; `Result<(), String>` → `Hata`; `Result<sayı, String>` → `Hata` ve tek sayılık çıkış dilimi; `Result<Tip, String>` → `<Tip>Sonuc`; `String` dönüşü →
`Metin`; `Copy` yapı → `u64` numara (Rust tarafında bir tabloda). Desteklenmeyen bir tip (ör.
`Option`, genel fonksiyonlar, `Clone` gibi türetmeler) ekrana "elle" diye yazılır; Rattle tarafında o
fonksiyon `unimplemented!` ile yer alır, derleme yine geçer.

Komut, crate köküne (lib.rs) eklenecek satırları ve Cargo özelliklerini (`kopru`, `kopru-dene`,
`rattle`) yazdırır. `cargo test --features kopru-dene` crate'in kendi testlerini köprüden geçirir:
Rattle derleyicisi olmadan köprünün doğru olduğu böyle sınanır.

Köprülü crate de kanıtlanır (`<ad>.kanitli`): kabuğun fonksiyonları sözleşmesiz, kanıtsız kabul edilir;
kanıtlı test bunları `axioms` ile açıkça sayar. Yalnız kabuğun kullandığı kütüphane (ör. serde ile
serde_json) Rattle tarafına bağımlılık olarak girmez ve kabuktaki türetmeler açılmaz. Böylece serde
kullanan bir uygulamanın kendi kodu kanıtlanır, serde Rust'ta güvenilen kod olarak kalır.
Sunucuda denendi: tek crate, iki crate'lik zincir ve dört crate'lik elmas (ortak bir alt crate'i
paylaşan iki crate ve ikisine bağlı bir üst crate); her crate kanıtlandı, testleri geçti.

Sınırlar: kabuk crate kökünde bir modül olmalı (iç içe modüldeki kabuğun `kopru`'su köke açılamaz);
crate başına bir kabuk; `Copy` numara tablosu hiç küçülmez.

## Tek komutla çeviri (`port`, `çevir`)

`rust2rattle port --rattle <rattle-tr> [--no-thin] <proje>` sırayla:

1. kabuklar (`kabukla`), 2. inceltir (`incelt`; `--no-thin` ile atlanır) ve işaretçi dönüşümlerinin
tipini yazar (`tipyaz`), 3. Rattle uyumunu denetler,
4. Rattle'a girecek crate'leri seçer, 5. kabukların köprüsünü kurar ve her köprülü crate'i iki kez
`cargo check` eder (olduğu gibi ve `--features kopru-dene` ile), 6. Bazel dosyalarını yazar.

Rattle'a girmeyenler gerekçesiyle listelenir: kütüphaneye ayrılamayan programlar, procedural
macro'lar, tarayıcıya yazılmış ve tarayıcısız çekirdeği 30 satırdan az olan crate'ler (web-sys / wasm-bindgen; `extern "C"` ad açmayan `cdylib`), uyum denetiminde
engeli olanlar, Rattle'a çevrilmiş ama henüz Rattle'da derlenmemiş bir kütüphaneye (rattle-tr
`kutuphaneler/`, `BUILD.bazel` yoksa) bağlı olanlar ve Rattle'a girmeyen bir crate'e bağlı olanlar.
`kutuphaneler/`deki kütüphaneler dış kod sayılmaz; onları kullanan kod kabuğa taşınmaz.

Yazılanlar: `MODULE.bazel` (Rattle yerel modül olarak; Rattle'ın Rust derleyici ayarlarının aynısı;
kabukların crates.io kütüphaneleri `crate_universe` ile), `.bazelrc`, `.bazelversion`, `.bazelignore`
ve her crate için `BUILD.bazel`: `rattle_library` (kanıtsız) ve testi, kabuğu olmayan crate'lere
`.kanitli` (kanıtlı) kütüphane ve testi, Rust tarafı için `rust_library` (`<crate>_rust`). İlk satırı
`# rust2rattle port üretti` olmayan (elle yazılmış) dosyalara dokunulmaz. İkinci çalıştırma hiçbir
şeyi değiştirmez.

Rust'ta kalan parçanın (`_rust`) `include_str!`/`include_bytes!` ile gömdüğü dosyalar `compile_data`'ya yazılır; crate dizininin dışındakiler kök (ya da onları saran crate'in) `BUILD.bazel`'inde `exports_files` ile açılır. Projenin kökünün dışındaki dosya adlandırılamaz.

**Program kararı ve std'nin kanıtsız işlevleri.** std'nin birkaç işlevi kanıtsızdır; ona ulaşan program, bütün kütüphanelerinin teoremi geçse de karar (`verdict`) alamaz. `Arc::downcast`/`Rc::downcast` ile alınıp aynı işlevde sahiplenilen değer (clap_builder) kanıtlı hedefte `downcast_ref` ve kopyayla alınır; Rust'ta kod değişmez.
`Box<dyn Any>::downcast` ve `dyn Error`'ın `downcast_ref`/`downcast_mut`'ı std'de kanıtlıdır. `Box<dyn Error>::downcast`'in kanıtlı karşılığı yoktur; onu içeren kütüphaneye `sliced = True` yazılır: kütüphane yine bütünüyle kanıtlanır, karara yalnız programın ulaştığı parçaları girer. Bunun için altındaki bütün kütüphaneler dilimli olmalı ve dış kod çağırmamalıdır.

**Kanıtlı program:** `bazel build -c opt //..:<ad>_program.kanitli`. İkili kanıttan derlenir; Rust'ta kalan kapıların sözleşmeleri varsayılır ve `<ad>_program.kanitli.verdict.axioms`'ta listelenir. Altındaki kütüphanelerin testlerini kanıtlamadan: `--norun_validations`.

Çevrilmiş kütüphaneler (rattle-tr `kutuphaneler/`: memchr, num-traits, unicode-ident, glam) varsa `port` bunları kendisi bağlar: `MODULE.bazel`'e `rattle_kutuphaneler` modülü, `BUILD.bazel`'e `@rattle_kutuphaneler//<paket>:<crate>` girer. Kütüphanenin kanıtlı hedefi yoksa (memchr ve glam ham işaretçi kullandığı için elle kanıt ister) crate'in `.kanitli` hedefi de yazılmaz. Rattle'a giren bir crate'in klasörü `.bazelignore`'daysa oradan çıkarılır.

### Programlar (yalnız `main.rs`)

Rattle'a kütüphaneler girer. `port` bir programı önce ikiye ayırır: kodun tamamı `src/lib.rs`'e geçer, `src/main.rs`'te
yalnız onu çağıran bir `main` kalır. Program Rust'ta aynı çalışır; ayrılınca derlenmezse geri alınır.

Kabuk Rattle'a girmez ama onu çağıran kod girer: kabuğun her fonksiyonu Rattle'da aynı imzayla durur ve işi dışarıdan
bağlanan bir fonksiyon göstericisine verir (`x_kapi.rs`, "kapı"). Gösterici her sonucu döndürebilir; çağıran kodun kanıtı
kabuğun ne döndürdüğüne dayanmaz. Kapı bağlanmadan çağrılırsa program açık bir iletiyle durur. İmzasında dış tip, tip
parametresi ya da `impl Trait` olan fonksiyonun kapısı kurulmaz; o ve ona bağlı olanlar Rattle derlemesinde kapanır
(`--kismi`'deki gibi, tek tek raporda). Köprü kurulmaz. Çalışan program hâlâ Rust'ın derlediğidir.

`std::process::Command` Rattle'da yok. Programda komut düz veri olur (ad, seçenekler, klasör, ortam), yalnız çalıştırma anı
kapıdadır (`r2r_komut.rs`); Rust'ta std'nin kendisi kullanılır. clap'in `Cli::parse()`'ı gibi türetmeden gelen kurucu
kabukta küçük bir fonksiyona alınır. Gerçek kabuğu (git, ağ) isteyen birim testleri Rattle'da kapanır.

Zaten hem `lib.rs`'i hem `main.rs`'i olan crate de program sayılır: `main.rs`'in kodu `src/program_main.rs` modülüne taşınır.

Bir tipin tek alanı yabancıysa (`at: toml::Value`) tip değil yalnız o alan kapanır; enum kolunda da öyle. Düzeni sabit
(`repr`) tiplere dokunulmaz.

Rapor çekirdeğin payını yazar: programın kendi fonksiyon satırlarından (testler ve serde'nin açılmış kodu hariç) kaçı
Rattle derlemesinde; kabuktaki satırlar toplamda sayılır.

İmzadaki dış tip (`ureq::Agent`) Rattle'da içi bilinmeyen bir numaraya döner (`r2r_dis.rs`): çekirdek onu kapıdan alıp
kapıya verebilir. `include_str!`/`include_bytes!` ile gömülen dosya Rattle'da sabittir (en çok 256 KB). Projedeki bir
programın `path = ..` ile bağlandığı kendi kütüphaneleri de programın parçasıdır; tiplerinde dış kütüphane tipi tutan
(rapier'li fizik) köprüyle girer.

**Kanıtlanan uygulama parçaları (23 Aralık 2026, yerel derleyici, `yerel-rattle.py --kanit`):** Tellforge'un yedi parçasından
beşi: format, nav, package/open, anim ve players/common (14.925 satır, 196 sn, en çok ~4,5 GB bellek). Elle kanıt yazılmadı. Kanıtlanan
şey, tanımsız davranış (bellek hatası) olmadığıdır; programın doğru iş yaptığı ya da panik olmadığı değil. Rust'ta kalan
kapıların ötesi ve bağımlılıkların kendi kanıtı ayrıdır (glam kayıtta kanıtlı). Sınama: format'a eklenen denetimsiz
`*ptr.add(i)` reddedildi. kımıltı, fl0wers, brug ve factory serde_core'a bağlı: onun sözleşmesi 8 GB'a sığmıyor, bekliyor.

**Beş uygulamanın kendi kodu (24 Aralık, DENEME; gerçek teorem değil).** Bağımlılıkların bir kısmı yerine aynı imzaları taşıyan,
içi boş kütüphaneler kondu (`scripts/deneme-kayit`: serde_json, toml, earcutr) ve serde türetmeleri kopyadan çıkarıldı
(`scripts/serdesiz.py`); çünkü serde_core'un sözleşmesi 18 GB'tan fazla bellek istiyor. Elle kanıt yazılmadı. Kasıtlı bellek
hatası (`*ptr.add(i)`) aynı düzende reddedildi.

| uygulama | sonuç |
| --- | --- |
| brug, Sculta-TR lang / cli / mcp / cad / print / server / wasm, fl0wers-cli, fl0wers-mcp, Tellforge factory | bütün crate: teorem ve tip denetimi geçti |
| kımıltı (27 bin satır), sculta-core (43 bin satır) | bütün modüller tek tek (`--parca`) eksiksiz; tek parça teorem 6 GB'a sığmıyor (sculta-core'da denenmedi) |
| fl0wers-core | 44 modülün hepsi (`--parca`); `build_map` kendiliğinden bölünerek |

**Uzun gömülü dosyalar (`src/metin.rs`).** Kanıt 10.000 parçadan uzun sabiti kabul etmez. `include_str!` gibi `include_bytes!` de
Rattle'da 8.000'lik parçalardan bir kez birleşir; dosyayı değerinde taşıyan sabit (kımıltı `DEMO`) orada işlev olur, Rust yine
dosyayı okur. Başka sabitte, desende ya da `use` ile geçen sabite dokunulmaz.

**Testler de kanıtlanır.** Bazel `.kanitli`yi derlerken `.kanitli.tests`i de kanıtlar. `yerel-rattle.py --kanit --kuru` testleri
de derler, `--kanit --testli` yalnız onları kanıtlar.

**Boyu tipte duran dizi (`src/boylu.rs`, `src/muhur.rs`, `scripts/sarma-kaniti.py`).** hybrid-array'in bellek düzenine güvenen
27 gövdesi Rattle'da trait'in kendi işlevlerinden geçer (`kural boylu`); Rust kodu olduğu gibi kalır. Alanı saran ve açan altı
dönüşümün kanıtını `sarma-kaniti.py` yazar: işlev adlarını ve koşulların yerini derleyiciye sorar, `scripts/sarma/`
kalıplarını doldurur, sonucu denetler. `kural muhur`, içi boş mühür trait'inin (typenum `Sealed`) iç içe sayılarda her
basamakta ikiye katlanan ispatını tek kola indirir. Kayıtta 147 boyla kanıtlı (0-128 ve 8192'ye
kadar yaygın olanlar); 553 boyun hepsi birden kanıt denetleyicisinin sabit sınırını aşıyor.

**İlk değersiz bayt tamponu (`src/tampon.rs`, `kural tampon`).** block-buffer'ın `MaybeUninit<Array<u8, BS>>` tamponu Rattle'da
sıfırla başlar; tamponun başından sayılan ham işaretçiler dilim olur. `ArraySize`'a bağlı genel yöntemlerin gövdeleri sıradan
ilişkili tipli bir ara trait'e geçer. Rust kodu aynen kalır; tanınmayan bir ham işlem varsa crate'e dokunulmaz.

**Kendine dönen sınır (`src/dongu.rs`, `kural dongu`).** ppv-lite86'da `trait u32x4x2<M: Machine>` ile `Machine`'deki
`type u32x4x2: u32x4x2<Self>` birbirini gösterir; kanıtlayıcı bunu kullanamaz. Rattle ikizinde trait yalnız `Machine`'den aldığı
tek tipi alır (`u32x4x2<Self::u32x4>`), `Machine`'in kendi tiplerini anmayan hazır yöntemleri de üst trait'e (`R2rMachine`) geçer.
Trait başka bir yerde sınır olarak anılıyorsa ya da birden çok tip alıyorsa crate'e dokunulmaz.

**Sabitleme makrosu (`src/pinmakro.rs`, `src/sablon/pin_ikiz.rs`, `kural pinmakro`).** pin-project-lite'ın `pin_project!`'i
alanlara `unsafe` ile iner; Rattle'da sabitleme dilin parçası olduğundan makronun ikizi `pin` alan ve kalıpla aynı işi güvenli
yapar. Makroyu çağıran kod değişmez. Şablon yalnız iç makroları birebir tanıdığı sürüme takılır (`KNOWN`, 0.2.19); başka
sürümde "tanınmıyor" der ve eski yol (`igne`) sürer. `enum`'da `project_replace` `unsafe` kalır.

**Elle açılmış izdüşüm (`src/izdusum.rs`, `kural izdusum`).** `match self.get_unchecked_mut() { Self::Left(x) =>
Proj::Left(Pin::new_unchecked(x)) }` (http-body-util'in `Either`'ı) Rattle'da `pin` alanlı bir ikiz tip ve aynı kalıbın güvenli
hâli olur. Gövdede tanınmayan bir ham işlem varsa dokunulmaz.

**Eş zamansız testler (`src/esanli.rs`, `kural esanli`).** tokio Rattle'da yok. `#[tokio::test]` Rattle'da düz bir
`#[test]`'tir ve gövdesini `__r2r_async::run` ile bitene kadar yoklar. Testlerdeki `-> impl Trait` işlevleri ikizde `+ Unpin`
alır (Rust'ta gizli tipin `Unpin`'i zaten görünür). Testlerin kullandığı birkaç `futures_util` parçasının küçük karşılığı da
o modüldedir; Rust'ta aynı ad gerçek crate'i gösterir. Zamanlayıcı ve iş parçacığı isteyen testler için yetmez.

**`final` yöntemler ve kapanış ömrü (`src/son.rs`, `kural son`).** `impl<T: Body> BodyExt for T {}` varsa hazır yöntemleri hiçbir
impl değiştiremez; Rattle'da `final fn` yazılır, ispatlayıcı `F: Future` ve `Self: Unpin` sınırlarını ancak öyle kabul eder; öteki yöntemlere dokunulmaz. Ayrıca `dyn .. +
'static` tutan tipin impl'inde kapanış varsa kanıtlı hedefte bütün parametreler `'static` ister (öteki derlemelerde istemez).

**Kanıtlı hedefte kapanan hazır yöntemler (`src/soyut.rs`, `unproved_self_bounds`).** Yalnız iki biçim kapanır: ödünç alınan
`self`'i, çağrılan işlevin de istediği bir sınırla aktaran (`fork(&mut self) where Self: Rng { Self::from_rng(self) }`) ve
`Self: Iterator<Item = &'a mut A>` isteyen (`set_from`). Sınırı kendi trait'ine dönen (`chain<U: Buf>`) ve `self`'i değer olarak
alan yöntemler açık kalır, derleyici ccba7e7df onları kanıtlar. `ptr::read`/`ptr::write` ile kendini değiştiren yöntem
(`insert_left`) de çağıranlarıyla kapanır (`src/son.rs`).

**`Cow` ve `type_name` (`src/gercek.rs`).** `From<Cow<'static, B>>` Rattle'da `str` ve `[T]` için iki impl olur. Sınırsız bir genel
parametrenin `type_name::<F>()`'i Rattle'da parametrenin adıdır (`"F"`); yalnız `Debug` çıktısının metni değişir.

**Ham karma tablo (`src/karma.rs`, `src/sablon/karma_tablo.rs`, `kural karma`).** hashbrown'ın `raw.rs`'i ham bellekte durur.
Rattle'da yerini güvenli bir tablo alır (`Vec<Option<T>>`, ardışık kovalara bakan arama); üst katmanların tabloya dokunduğu
yerler `SWAPS`'ta sayılıdır ve her birini içeren öğenin ikizi yazılır. Sayılar tutmazsa sürüm başkadır, crate'e dokunulmaz.
Kanıt güvenli tablo içindir, özgün `unsafe` tablo için bir şey söylemez. Güvenli tablo düz Rust'ta da derlenir:
`cargo test --features rattle` crate'in kendi testlerini onun üstünde koşturur.

**Boyutsuz sarmalayıcı (`src/zarf.rs`, `kural zarf`).** `struct Slice<K, V> { entries: [Bucket<K, V>] }` (indexmap): Rattle'da
son alanı boyutsuz yapı yok. Crate'in kendi içinde bu tip üzerinden yaptığı çağrılar ikizde eleman tipinin yöntemlerine gider;
tipin dışarıya açık arayüzü `--kismi` ile kapanır.

**Ham adressiz iki iş (`src/cikar.rs`, `kural cikar`).** `p.add(i)` ile birkaç elemanı birden ödünç veren işlev dilimi sırayla böler
(`r2r_pick`); `set_len` ile kuyruğu gezen `ExtractCore`, kuyruğu `split_off` ile ayırır. Yapı adım adım tanınmazsa dokunulmaz.
Aynı dosyada: `clone`'u `clone_from` ile yazılmış tipte `clone_from` tipin kendi yöntemi olur, yoksa trait'in varsayılanıyla
birbirlerini sonsuza dek çağırırlar. Ham adres üreten testler yalnız kanıtlı hedefte kapanır.

**Metinle arama (`src/arama.rs`, `kural arama`).** Genel parametre `str` olamadığından testlerde `map.get("x")`, `map.get(&"x")` yazılır.
Anahtarı `String` olan haritada bu derlenmez; o test Rattle'da kapanır.

**Uzun işlevler (`src/bol.rs`).** Kanıt aracının tek işlev için adım ve bellek sınırı var. Dönüştürücü 12.000 parçayı (token)
aşan işlevi kendisi böler, her parça yerinde çağrılan kapanış olur ve ayrı kanıtlanır (`build_map-closure-23`); özgün projeye
dokunulmaz. Önce büyük döngü ve koşullar, yetmezse ardışık küçük deyimler ayrılır; `return`, `?`, `break`, `continue`
`ControlFlow` ile dışarı taşınır. fl0wers `build_map` (28 bin parça) bölünmeden sınırı aşıyor, 3 parça ayrılınca geçiyor;
13 haritanın çıktısı bayt bayt aynı. Sınırı yalnız boy belirlemez: kısa bir işlev takılırsa `R2R_BOL=4000 rust2rattle kural bol .`
eşiği düşürür. Derlenmeyen parça bölünmez; `const`, `async` işlevlere ve makro içindeki çıkışlara dokunulmaz, uzun kalan
işlevin adı yazılır.

**Tarayıcı crate'lerinin çekirdeği (`src/tarayici.rs`).** Rattle tarayıcı için kod üretmez; tarayıcıya dokunmayan işlevler yine de
girer, dokunanlar Rattle'da kapanır, tarayıcıda çalışan Rust kalır. Tellforge'da rr-describe bütünüyle (36/36 satır), rr-audio'nun
%22'si (197/894: müzik, motor sesi) girdi; ikisinin de gerçek teoremi var (yerel derleyici, resmî kayıt), rr-physics'in de
(Rapier köprüsü varsayımdır). rr-describe 2.401 tarifte Rust'la bayt bayt aynı. thin ve webgl girmez: işlevlerinin
%1'i bile tarayıcısız değil, oyun mantığı zaten kanıtlı olan rr-play'de.

**C'ye açılan yüz (`src/cyuz.rs`, yalnız kanıtlı hedefte).** sculta-wasm ham adreslerle konuşur; dört yeri kanıta takılıyordu.
`p: *const u8, n: usize` çifti `&[u8]` olur (C tarafında aynı iki değer); belleği verip geri alan işlev çifti verdiklerini
listede tutar, yanlış ya da ikinci kez gelen adres hiçbir şey yapmaz; kendini içeren ya da `dyn` tutan `thread_local!` değeri
kalıcı olur (iş parçacığı biterken bırakılmaz, bellek kalır). Sınırı: C'den gelen adresin geçerli olduğu kanıtlanmaz, çağıranın
sözüdür. `null` ile sıfırdan büyük uzunluğu özgün kod hata olarak döndürür, kanıtlı hedef yakalayamaz; onu sınayan test orada
kapalıdır. Öbür hedeflerde kod değişmez. Kanıtlanan biçim 71 betikte özgünle aynı sonuçları verdi.

Kanıt için eklenen iki kural: kapanış içindeki `ptr::eq`, başka crate'in dizi sabiti. sculta-core'un SIMD yazımları Rattle'da
kapalı (düz yazım derlenir), kanıt onları kapsamaz. Gerçek teorem için eksik kalanlar: clap_builder'da `OsStr` ve `Str`'nin
`AsRef<Path>`'i `specs/Impls.antt` ister (denemede çıkarıldı); earcutr'ın kullandığı `tuples`, `tuple_windows`
itertools'un kanıtlı hedefinde kapalı; anyhow, clap, clap_builder,
anstream ve earcutr'ın kanıtlı hedefi yok (miniz_oxide, flate2 ve png 24 Aralık'ta kanıtlandı).

Kanıt 10.000 parçadan uzun sabiti kabul etmez; `metin` 8.000 bayttan uzun gömülü metni Rattle'da parçalardan birleştirir.

**Gerçek Rattle'da (23 Aralık 2026, kanıtsız):** dört uygulamanın on iki parçası da derleniyor ve testleri derleniyor.
Onunun Rattle testleri çalıştı ve geçti (aşağıdaki sayılar). Tellforge'un `physics` ile `factory` parçaları köprüyle
Rust'a (rapier) bağlanır; `yerel-rattle.py --test` Rust tarafını da bağlayıp onların testlerini de çalıştırır. Sunucuda
(ölçüm 9) brug, kımıltı, fl0wers-core ve Tellforge'un beş parçası geçti; kalanlar yerel derleyiciyle (`yerel-rattle.py`).

| Uygulama | Çekirdeğin payı | Rust testleri | Gerçek Rattle'da geçen testler |
|---|---|---|---|
| kımıltı | %99 (29.668 / 29.745 satır) | 174 / 174; karşılaştırılan 50 örneğin çıktısı aslıyla birebir aynı | 10 |
| Tellforge anim / format / nav / open / players/common | %100, son parça %99 | 253 testin 251'i; biri kopyalanan `toml_edit`'te telif satırı arıyor, öteki 8 ms süre sınırı (aslı da aynı makinede 8,3 ms ile kalıyor) | 7 / 8 / 22 / 2 / 171 |
| Tellforge factory / physics | %95 / köprü | yukarıdaki sayının içinde; physics köprüden geçerek 6 / 6 | 21 / 6 (24 Aralık) |
| brug | %94 | 25 / 25 | 16 |
| fl0wers-core / cli / mcp | %99 / %88 / %92 | 277 / 277 | 144 / 15 / 19 |

Rust'takinden az test geçmesi hata değil, kapalı testtir: gerçek ağı, dosyayı ya da Rust'ta kalan kütüphaneyi isteyen test
Rattle'da kapanır (fl0wers-core'da 90 test: harita okuyucusu). fl0wers-cli'nin payı, mcp'den aldığı ağ dosyaları
artık onun da satırı sayıldığı için %92'den indi.

**Programın kendisi Rattle'da (23 Aralık 2026, kanıtsız, yerel derleyici):** `port` artık `main.rs`'i Rattle'da da programa
bağlar ve BUILD'e `rattle_binary` (`<ad>_program`) yazar; bazel'siz derlemek için `scripts/yerel-ikili.py`. Bazel hedefi
henüz denenmedi. Aşağıdaki kütüphaneler kayda girmiş gibi, yerel bir kayıt kopyasıyla ölçüldü:

- **kımıltı:** kabuğu yok; tek kapı başka program (Sculta-TR) çalıştırmak, o da bağlanır (`bagla`). 64 örnekten 50'si sonuç üretti (öbürleri iki sürümde de aynı hatayı
  verir ya da girdisi yok): 34'ünün bütün çıktısı bayt bayt aynı, 16'sında `.glb`'deki yüz binlerce sayıdan en çok 88'i
  farklı (en büyük fark 2e-9); PNG ve GIF hepsinde aynı. MP3'ten tempo aynı. Ağır örneklerde Rust'tan ~1,4 kat yavaş.
- **fl0wers-cli:** 13 haritada `.glb`, PNG ve ekran çıktısı bayt bayt aynı. Ağdan indirme
  kapıda; fotoğraftan açıklık bulma (JPEG, aşamalı JPEG, PNG) üç dosyada aynı (zune-jpeg 0.4.21). Rust'tan ~1,6 kat hızlı, ama Rust sürümü boyut için derleniyor (`opt-level = "z"`).
- **fl0wers-mcp:** 15 iletilik bir oturumda yanıtlar (süre yazısı hariç) ve üretilen 26 dosya bayt bayt aynı; ağ isteyen
  seçenekler kapalıyken. Bağlı olmayan kapı, `Result<_, String>` dönen işte programı durdurmaz, hata döndürür.
- **brug:** aşağıda, dış işleri bağlıyken.

**Rust'ta kalan işler programa bağlanır (24 Aralık 2026, `bagla`):** ağ isteği ve komut çalıştırma gibi kabukta kalan işler
artık programda durmaz. `port` programın Rust hâlini (`r2r-bag` özelliği) Rattle'ın dış kod imgesine koyar; aradaki tek dış
fonksiyon bayt alır, bayt verir (`r2r_kopru.rt`, yalnız `main`'de). Kütüphaneler dış kod görmez, kanıtları ve testleri
değişmez. BUILD'deki `<ad>_program` hedefi buna göre yazılır (bazel'de henüz DENENMEDİ); yerelde `scripts/yerel-ikili.py`
cargo ile bağlar. Eski bir çeviride: `rust2rattle bagla .` (BUILD'i yenilemez). Sınırlar: genel tip ve kapanış taşınmaz,
o kapı eskisi gibi durur; `anyhow` hatası iletileriyle taşınır (`downcast` olmaz); `set_var` ile sonradan değişen ortam Rust
tarafında görünmez.

- **brug:** sahte bir Anthropic ve GitHub sunucusuyla 23 durum (review, pr, push, bench; 400, 404, 422, 429, bozuk JSON,
  eksik anahtar): çıktı, hata, çıkış kodu ve sunucuya giden istekler (başlıklar dahil) Rust sürümüyle bayt bayt aynı (süreler
  hariç). `git`'i kendisi çalıştırıyor.
- **fl0wers:** 12 kapının 12'si bağlı. 13 harita ve MCP oturumu (ağ açık, 30 dosya) aynı. GeoTIFF'ten arazi ve yapılaşma yılı,
  dış araç (`sculta`) çalıştırma, ağ ve dosya hataları: 13 durum aynı. Gerçek ağla (`build --at 38.35,38.31 --terrain auto
  --settled auto`) indirip ürettiği `.glb` ve PNG aynı.
- **Tellforge factory:** depodaki 18 oyunun 18'ini Rust sürümüyle bayt bayt aynı kuruyor (oynatıcı dosyaları yer tutucuydu);
  16 hatalı girdi ve web sunucusu (eş zamanlı 40 istek dahil) aynı. Fizik köprüsü (rapier) de bağlanıyor: physics 6, factory
  21 Rattle testi geçti. ~1,2-1,8 kat yavaş.
- **Sculta-TR (24 Aralık):** core, lang, cli, mcp (51 bin satır): fonksiyon satırlarının %98-100'ü Rattle'da, Rust'ta yalnız
  Blender'ı çalıştıran işlev. Rattle testleri 50 / 7 / - / 20, Rust testleri 473/473; cli'nin kendi 20 komut satırı testi Rattle
  programına karşı da geçti. Testlerden çıkarılan 562 betiğin 295'i model üretiyor: 281'i bayt bayt aynı, 14'ü son basamakta
  (birinde üç noktanın sırası) farklı. Ölçü: aynı Rust kodunun glibc ve musl derlemeleri 83 betikte ayrılıyor. MCP'de 2.269
  yanıtın 2.266'sı aynı. Hız Rust sürümüyle aynı (o boyuta göre, `opt-level = "s"`, derleniyor). Kayıtta `smallvec`'in
  `serde` özelliği açık olmalı (henüz yalnız yerelde). cad, print, server, wasm denenmedi.
- **Sculta-TR cad, print, server, wasm (24 Aralık):** 23 bin satır. Özgün testlerden programı başlatanlar Rattle programına karşı geçti:
  cad 2/2, print 15/15. 647 ayrı komut (cad, print) yan yana: kod, çıktı ve dosyalar
  aynı ya da son basamak yuvarlaması; HTTP sunucusunun 64 ayrı isteğe yanıtı aynı. Server'ın panik yakalayan testi Rattle'da kapalı.
  wasm parçası Rattle'da **C kütüphanesi** olarak derlenir (`#[unsafe(no_mangle)]`), tarayıcı dosyası olarak değil: Rattle'ın wasm
  hedefi yok. C işlevleri 71 betikte iki dilde aynı baytları verdi (süre ölçümü dışında). Bunlar kanıt değil, karşılaştırma.
- **Bütün zincir Rattle'da:** factory, fl0wers, kımıltı ve Sculta-TR dördü de Rattle programıyken 18 oyun yine aynı.
  Kımıltı'nın Sculta-TR'yi çalıştıran komutu da bir kapıymış; artık bağlı.

Bu yolda geçen kütüphaneler: png (22 test), simd-adler32 (7), fdeflate (kendi testi Rattle'da kapalı), jpeg-decoder (5),
nanomp3-core (4), nanomp3 (3), sys-locale (3), zune-core (testi yok).

**quick-xml 0.42** (`port --serdesiz`, elle değişiklik yok) gerçek Rattle'da derleniyor ve 245 testinin 245'i geçiyor
(kanıtsız). Kayda girince fl0wers-core'un kapalı 90 testi açılıyor: yerel bir kayıt kopyasıyla core 234, cli 16, mcp 20 test
geçti. `--serdesiz`: isteğe bağlı serde kısmı açılmaz, özellik Rattle'da kapalı kalır. Fark: Rattle'ın `io::Error`'ı
içindeki hatayı geri vermediği için okuyucudan gelen kodlama hatası `Error::Encoding` yerine `Error::Io` olur.

Programlarda ek olarak (`surum.rs`, `uygulama.rs`, `dizi.rs`): istenen kütüphane sürümü kayıttakine eşitlenir; `#[path]` ile
başka crate'ten alınan dosya kopyalanır; 128 turu aşan `json!` açılır; açık alanlı yapılar köprüden bayta çevrilip geçer.

Sınır: binlerce satırlık tek bir fonksiyon kabuğa düşerse inceltme çok yavaş (parça başına ~12 sn). `--no-thin` ile
atlanabilir.

### Alt modüle taşınınca kayan yazımlar

Kabuk eski dosyanın alt modülüdür (`mod kabuk`), o yüzden taşınan kodda "bir üst" anlamındaki her
yazım bir basamak kayar: `super::x` → `super::super::x`, `self::x` → `super::x`, `pub(super)` →
`pub(in super::super)`, `pub(self)` → `pub(super)`. Görünürlüğü olmayan öğe, alan (struct ve union)
ve metot `pub(super)` olur. `cfg_if!`, `cfg_select!` ve `cfg_match!` dallarındaki öğeler de
yükseltilir; `pin_project!` içindeki yapı ve alanları da. Başka makroların dilbilgisi `pub` kabul
etmeyebileceği için onlara dokunulmaz. Taşınan `mod ad;` satırına eski yerini gösteren `#[path]`
yazılır (kabuk `#[path]` ile yüklendiği için alt klasörü kendi bulamaz). Dosyadaki
`pub use kabuk::*;` satırı `unreachable_pub` uyarısına kapalıdır (zerocopy onu hata sayar).

Ayrıca: kabuğa taşınan içe aktarmalar `pub(super) use` olur (eski modülün alt modülleri onları
`use super::*` ile alıyor olabilir); dosyanın kendi `*` aktarmaları kabukta da yapılır; dış bir
`prelude::*` dosyada da kalır (trait metotları); `extern { … }` içindeki fonksiyonlar görünür olur;
kabuğun açıkça aldığı adlar kendi `#[cfg]` koşullarıyla alınır. Dilbilgisini bilmediğimiz bir makro,
içinde dosyanın geri kalanının kullandığı gizli bir öğe ya da alan tanımlıyorsa (zerocopy'nin
`cryptocorrosion_derive_traits!`'i alanlara `pub` almaz) yerinde kalır.

20 Aralık 2026'da en çok indirilen 100 crate'in kapsamdaki 86'sında, kabuklamadan sonra derlenen
crate sayısı 65'ten 86'ya çıktı: hepsi. http (437), zerocopy (271), generic-array (35),
rand_chacha (14), getrandom, sha2, toml, parking_lot_core, errno ve ppv-lite86'nın testleri
kabukladıktan sonra geçiyor; time'ın birim testi de (entegrasyon testleri crates.io paketinde
özgün hâliyle de derlenmiyor).

### serde biçimlerinde ömürler

serde biçimi (JSON, TOML gibi) yazan crate'te Rust'ın kabul ettiği, kanıtın etmediği dört yazım kendiliğinden değişir.
Hepsi rustc ile denetlenir, davranış aynıdır:

- `Err(E::invalid_type(.., &self))`, `&visitor`: okuyucu hata metnine `'de` ömrünü adında taşıyan sarmalayıcıyla
  verilir (`beklenen`).
- `fn deserialize_enum(self, _name: &str, ..)`: trait'teki gibi `&'static str` (`imza`).
- `impl<'de, 'a, R: Read<'de> + 'a> SeqAccess<'de> for Seq<'a, R>`: tipin kendisi `R: 'a` diyorsa koşul düşer (`imza`).
- `value.serialize(&mut ser)`, `ser` somut yazıcıyken: çağrı yazıcının genel yardımcısından geçer, yoksa kanıt adım
  sınırını aşar (`yazici`).

## Rattle'ın kütüphanesine göre kabuklama (`kabukla --rattle`)

`--rattle <rattle-tr>` verilince (`port` bunu hep yapar) kabuklama, ne projede ne Rattle'ın
kütüphanesinde (ve `kutuphaneler/`de) tanımlı olan bir metodu (`x.get_index(i)`) ya da standart tipe
eklenmiş bir fonksiyonu (`Vec::from_path_lossy`) dış kütüphane kodu sayar ve kabuğa taşır. Araç tipleri
değil adları okur; bu kural, başka kütüphanenin tipindeki bir değer üzerinden yapılan çağrıları
yakalar. Ölçüm: semver, pathfinding ve ripgrep'te kabuklamadan sonra uyum engeli 18 → 6 → 4 ve
projelerin kendi testleri (38, 361 ve 1.389) olduğu gibi geçiyor, yeni uyarı yok; kalanlar Rattle'ın gerçekten kabul etmedikleri (iki `build.rs`, bir `repr(C)`) ve
bir makronun içindeki çağrı.

### Kabuklamada görünürlük ve içe aktarmalar

Kabuğa taşınan, görünürlüğü olmayan öğeler `pub(super)` olur: yalnız eski modül (ve altları) görür;
özel tiplerle birlikte kullanılınca uyarı çıkmaz. İçe aktarmalar: taşınan kodun ihtiyacı kabuğa
kopyalanır; dış olmayanlar (std, projenin crate'leri) ve adıyla hiç geçmeyen (trait) dış içe aktarmalar
dosyanın sonunda `#[allow(unused_imports)]` ile yerinde de kalır, çünkü kalan kod onların metotlarını
kullanıyor olabilir.

## Proc makroları açmak (`aç`, `expand`) ve yalnız Rattle'da kapatılanlar

Rattle'da proc makro yok. `rust2rattle aç <proje>` (ve `port`'un ilk adımı) iki yaygın olanı düz
Rust'a açar: thiserror'ın `#[derive(Error)]`'u → `Display`, `Error` (kaynaklı kollar için `source`)
ve `#[from]` için `From` uygulamaları; `#[deprecate_until(...)]` → `#[deprecated(...)]`. Desende
yalnız kullanılan alanlar bağlanır (`#[allow]` gerekmez). İkisi de bağımlılıktan çıkar. Açılan kod
iki derlemede de aynıdır.

`port` ayrıca `rattle` özelliğiyle, Rust derlemesine dokunmadan, şunları yapar:

- Rattle'ın kütüphanesinde `const` olmayan bir şeyi çağıran `const fn` → Rattle'da `const`'suz ikizi.
- Rattle'da olmayan bir test bağımlılığını (`[dev-dependencies]`, ör. itertools) kullanan
  `#[cfg(test)]` modülü → Rattle derlemesinde kapalı.
- Dilim/`str` üzerine başka crate'in trait'i → kapalı, crate'in kendi kullanımları yeniden yazılır.

`unsafe` artık kabuk nedeni değil: Rattle onu derler. `uyum` kanıtlı derlemede elle kanıt isteyecek
yerleri not eder: ham işaretçi, fonksiyon imzasında ya da `impl` sınırında `for<'a>`.

Ölçüm (pathfinding, 361 test): `port` onu kabuksuz ve köprüsüz Rattle'a sokar; Rattle'da derlenir,
testleri geçer, kanıt `connected_components`'teki 5 çağrı dışında her yerde geçer (`impl` sınırında
`for<'a>`). İki fonksiyonun Rattle ikizi elle yazıldı (Rattle'ın tür denetçisi, türü yalnız genel
sınırdan gelen değerde metot aramıyor: "types that a generic bound suggests but doesn't force").

## İşaretçi tipini yazmak (`tipyaz`, `cast`)

Rattle, hedefi sonradan çözülen bir işaretçi dönüşümünü reddeder: `p as *const _ as usize` ya da
`let p = &dizi as *const _` gibi. Rust'ta aynı kod `_` yerine tip yazılınca da aynıdır, o yüzden bu
düzeltme iki derlemede de geçerlidir, `rattle` özelliği gerekmez.

`rust2rattle tipyaz <proje>` her `as *const _` / `as *mut _` için rust-analyzer'a ifadenin tipini sorar
(aralık üzerinde hover) ve `_`'nin yerine onu yazar. Çözülmemiş (`_`), adı yazılamayan (`impl`,
kapanış) ya da ömür içeren (`'_`) tipe dokunmaz. Sonra crate tüm özelliklerle ve özelliksiz `cargo
check` edilir; hatanın düştüğü satırdaki dönüşüm eski haline döner (en çok üç tur). `port` bunu
inceltmeyle birlikte yapar (`--no-thin` ile ikisi de atlanır).

20 Aralık 2026'da beş crate'te: 27 dönüşümün 16'sının tipi yazıldı; itertools ve bytes'ta hiç
kalmadı. Kalan 11'in 7'si başka bir platformun kodunda (Windows, Redox) ya da makro içinde,
rust-analyzer'ın göremediği yerde; 4'ünün (generic-array) tipini rust-analyzer çözemedi. bytes (876), generic-array ve itertools'un testleri değişmeden geçiyor.

Aynı adım rand_core'un `x.fork()` / `x.try_fork()` çağrılarını `<T>::from_rng(&mut x)` /
`<T>::try_from_rng(&mut x)` yapar. rattle-tr'de bu iki metot kapalı: kanıtlayıcı `Self: Rng` koşulunu
aktaramıyor. Gövdeleri zaten tam olarak bu çağrı, yani davranış değişmez. `T` rust-analyzer'dan gelir;
alıcı `&mut T` ise `&mut *x` yazılır. Çağrının tipi alıcınınkiyle uyuşmazsa (başka bir `fork` metodu)
dokunulmaz. Denemede dört çağrının dördü çevrildi, program aynı sayıları üretti.

Bir tip `fork`'u kendi gövdesiyle yeniden yazmışsa çevirmek o gövdeyi atlar. Bunu yakalamak için her
çağrıda rust-analyzer'a `fork`'un tanımı sorulur (goto-definition). Tanım `SeedableRng` trait'inin
kendi varsayılan gövdesiyse çevrilir; bir `impl` içindeyse çevrilmez. Alıcı genel bir tipse (`fn f<R:
SeedableRng>`) hangi gövdenin çalışacağı derlemede belli olur, o da çevrilmez. İkisi de raporda
"elle bakılmalı" diye, dosya ve satırıyla yazılır.

Makro argümanlarındaki çağrılar (`println!("{}", a.fork())`, `vec![...]`) da taranır. Makro içinde
rust-analyzer çoğu zaman sorulan parçanın değil bütün makronun tipini verir; cevaptaki aralık sorulanla
aynı değilse tip kullanılmaz (bu kontrol `as *const _` dönüşümleri için de geçerlidir). Alıcı düz bir ad
ya da alansa tip, adın tanımından alınır (`let mut a: T`, `rng: T`). Tipi yine bulunamayan çağrı
(örneğin `Benim(5).fork()`) ve derlenmediği için geri alınan düzeltme raporda, elle yapılacak
değişiklikle birlikte yazılır; hiçbiri sessizce atlanmaz.

## Derleme betiğini sabitlemek (`betik`, `pin`)

Rattle'da `build.rs` yok. Betiklerin çoğu yalnız derleyicinin sürümünü yoklar ve
`cargo:rustc-cfg=X` basar. Rattle tanımadığı her `cfg` adını kapalı sayar; tanıdığı tek ayar
`feature`'dır (hedef zaten sabit: x86-64 Linux).

`rust2rattle betik <proje>` betikli her crate için `cargo check --message-format=json` çalıştırır ve
betiğin bu makinede ne bastığını okur. Açtığı her `X` için kaynaktaki `cfg(X)`, `cfg!(X)` ve
`cfg_attr(X, ...)` koşulları `any(X, feature = "rattle")` olur ve Cargo.toml'a `rattle = []` eklenir.
Rust derlemesi değişmez (`rattle` kapalı, `X`'i yine betik açar); Rattle'da betiğin cevabı geçerli olur.
`cargo:rustc-env` değerleri `[package.metadata.rust2rattle] build_env` altına yazılır, `port` onları
Bazel'de `crate_env`'e koyar. `build_rs = "pinned"` kaydı olan crate'te `uyum` betiği engel saymaz.

Sabitlenmeyenler: yerel kütüphane bağlayan betik (`rustc-link-lib`) ve kaynağı `OUT_DIR`'dan dosya
okuyan crate (betik kod üretiyor). Değişiklikten sonra crate olduğu gibi ve `--features rattle` ile
derlenir; biri geçmezse her şey geri alınır. `port` bunu kabuklamadan önce yapar.

20 Aralık 2026'da betikli 14 popüler crate'te: 10'u sabitlendi (proc-macro2 3 ayar/42 yer, rustix
6/892, libc 1/7, num-traits 1/2, zerocopy 1/7; quote, anyhow, getrandom, crossbeam-utils, rustls
bu derleyicide hiç ayar açmıyor). serde, serde_json, thiserror ve cpufeatures `OUT_DIR`'a kod
ürettiği için sabitlenmedi. num-traits (250), quote (63), anyhow (99), crossbeam-utils (221) ve
proc-macro2'nin testleri değişmeden geçiyor; proc-macro2'nin bir doctest'i özgün sürümde de kırık.

## Tek komutla çevirme (30 Aralık)

`rust2rattle port --auto --rattle <rattle-tr> <crate>`: kayıtta olmayan bağımlılıkları da indirip çevirir
(`<crate>/rattle-deps`), köprü kurulamazsa kabuksuz dener. `scripts/prove.sh --close <crate>`: kanıtlayıcının takıldığı
öğeyi Rattle derlemesinde kapatıp yeniden dener; kapananları ve payını yazar, yarıdan fazlası kapanırsa başarısız sayar.
40 yabancı crate'teki sonuç: [SAMPLE.md](SAMPLE.md). Araç ayarlanmadan ölçülen ikinci 20'de amacı bozulmadan kanıtlanan 3.
