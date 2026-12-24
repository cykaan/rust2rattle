#[derive(Debug, PartialEq)]
pub enum Error { Unknown }
pub fn earcut<T>(_v: &[T], _h: &[usize], _d: usize) -> Result<Vec<usize>, Error> { Ok(Vec::new()) }
