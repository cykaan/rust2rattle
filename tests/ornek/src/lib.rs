pub mod kabuk;
pub mod dunya;
use glam::Vec3;

pub fn topla(a: u32, b: u32) -> u32 { a + b }

pub struct Nokta { x: f32, y: f32 }
impl Nokta {
    pub fn uzaklik(&self) -> f32 { (self.x * self.x + self.y * self.y).sqrt() }
}

pub fn vektor() -> Vec3 { Vec3::ZERO }
pub fn dosya_oku() -> String { std::fs::read_to_string("a").unwrap() }
pub fn yaz(x: u32) { println!("{x}"); }
pub fn sarici() -> Vec3 { vektor() }
pub fn yerel_crate(x: u32) -> u32 { yerel::ikiyle_carp(topla(x, 1)) }

#[cfg(test)]
mod tests {
    #[test]
    fn test_gizli() {}
}
pub fn makrolu() -> u32 { serde_json!(1) }
pub fn makrolu_sarici() -> u32 { makrolu() }
macro_rules! iki_kat { ($x:expr) => { $x * 2 }; }
pub fn kendi_makrom(x: u32) -> u32 { iki_kat!(x) }
pub fn kabugu_kullan() -> f32 { kabuk::kabuk_cagir().x }
pub fn ic_use() -> u32 { use yerel::ikiyle_carp as Kat; Kat(2) }
