//! İçi boş toml: imzalar gerçeğinden, gövdeler yok.
use std::collections::BTreeMap;
use std::fmt;
#[derive(Debug, Clone)]
pub struct Error { m: String }
impl fmt::Display for Error { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.m) } }
impl std::error::Error for Error {}
#[derive(Debug, Clone)]
pub enum Value { String(String), Integer(i64), Float(f64), Boolean(bool), Array(Vec<Value>), Table(Table) }
impl Value {
    pub fn as_str(&self) -> Option<&str> { match self { Value::String(s) => Some(s), _ => None } }
    pub fn as_bool(&self) -> Option<bool> { match self { Value::Boolean(s) => Some(*s), _ => None } }
    pub fn as_float(&self) -> Option<f64> { match self { Value::Float(s) => Some(*s), _ => None } }
    pub fn as_integer(&self) -> Option<i64> { match self { Value::Integer(s) => Some(*s), _ => None } }
    pub fn as_array(&self) -> Option<&Vec<Value>> { match self { Value::Array(s) => Some(s), _ => None } }
    pub fn as_table(&self) -> Option<&Table> { match self { Value::Table(s) => Some(s), _ => None } }
    pub fn get(&self, k: &str) -> Option<&Value> { match self { Value::Table(s) => s.get(k), _ => None } }
}
#[derive(Debug, Clone)]
pub struct Table { map: BTreeMap<String, Value> }
pub struct Iter<'a> { iter: std::collections::btree_map::Iter<'a, String, Value> }
impl<'a> Iterator for Iter<'a> { type Item = (&'a String, &'a Value); fn next(&mut self) -> Option<Self::Item> { self.iter.next() } }
impl<'a> IntoIterator for &'a Table { type Item = (&'a String, &'a Value); type IntoIter = Iter<'a>; fn into_iter(self) -> Iter<'a> { self.iter() } }
impl Table {
    pub fn get(&self, k: &str) -> Option<&Value> { self.map.get(k) }
    pub fn contains_key(&self, k: &str) -> bool { self.map.contains_key(k) }
    pub fn iter(&self) -> Iter<'_> { Iter { iter: self.map.iter() } }
    pub fn is_empty(&self) -> bool { self.map.is_empty() }
}
impl std::str::FromStr for Table { type Err = Error; fn from_str(_s: &str) -> Result<Self, Error> { Err(Error { m: String::new() }) } }
pub fn from_str<T>(_s: &str) -> Result<T, Error> { Err(Error { m: String::new() }) }
impl fmt::Display for Value { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("v") } }
impl fmt::Display for Table { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("v") } }
