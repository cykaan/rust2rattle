# İkiz: Ayıklayıcı

Bir Rust projesini tarar ve her fonksiyon için şunu söyler: Rattle'a neredeyse olduğu gibi kopyalanabilir mi (taşınabilir), yoksa dışa mı bağlı?

```sh
cargo run --release -- /rust/projesinin/yolu > rapor.md
```

## Neye bakar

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
ikiz kabukla --var glam <proje-klasörü>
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
ikiz incelt --var glam <proje-klasörü>                                 # bilgisayar crate'leri
ikiz incelt --hedef wasm32-unknown-unknown --var glam <proje-klasörü>  # tarayıcı crate'leri
```

`kabukla`dan sonra çalışır, dosyaları değiştirir. Kabuktaki her fonksiyonda dışa dokunmayan art
arda satırları (en az 3) bulur, rust-analyzer'ın "Extract into function" düzeltmesiyle yeni
fonksiyona çıkarır (parametre ve dönüş tiplerini o yazar), yeni fonksiyon safsa dosyaya taşır.
Her crate'ten sonra `cargo check --all-features` çalışır; derlenmeyen parça yasaklanır ve crate
baştan inceltilir, yani sonuçta yalnız derlenen değişiklik kalır.

Rustreal'in orijinalinde, `kabukla`dan sonra: taşınabilir 684 → 738 (54 parça geri alındı;
rust-analyzer'ın derlenmeyen 15 çıkarması kendiliğinden yasaklandı). Bütün crate'ler iki özellik
takımıyla da uyarısız derlendi, 229 testin hepsi geçti, `rr check` çıktısı bire bir aynı.
Bilgisayar geçişi yaklaşık 1 dakika, tarayıcı geçişi (her turda tarayıcı derlemesi) 15 dakika sürdü.

Yapmadıkları: `#[cfg]`li satırları ve blokları çıkarmaz; dış tipte değeri olan satırı (parametre
dış tipteyse) almaz; bir ifadenin içinden (örn. bir dış çağrının argümanından) parça çıkarmaz.

Gerekenler: `rust-analyzer` ve `rust-src` (`rustup component add rust-analyzer rust-src`).
`IKIZ_RA` ve `IKIZ_CARGO` başka bir rust-analyzer/cargo göstermek içindir.
Tarayıcı crate'i (bağımlılıklarında `web-sys` ya da `wasm-bindgen` olan) yalnız tarayıcı
hedefiyle, diğerleri yalnız bilgisayar hedefiyle işlenir; öbür hedefte kod kapalı kalır.
