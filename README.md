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

Yapmadıkları: dışa dokunan bir fonksiyonun içindeki saf hesabı ayrı fonksiyona çıkarmaz
(elle yapılan Rustreal fork'unda bu sayede 880'e çıkıldı); satır içi `mod x { ... }` içine girmez;
taşınan gövdede `super::`/`self::` ile başlayan yolları düzeltmez.
