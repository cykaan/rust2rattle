use glam::*;

pub struct Dunya { motor: Vec3, sayac: u32 }
impl Dunya {
    pub fn ilerlet(&mut self) { self.motor.x += 1.0; }
    pub fn say(&self) -> u32 { self.sayac }
    pub fn yeni() -> Mat4 { Mat4::IDENTITY }
}
