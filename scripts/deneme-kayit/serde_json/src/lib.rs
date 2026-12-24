//! İçi boş serde_json: imzalar gerçeğinden, gövdeler yok.
#[macro_use]
mod macros;
use std::collections::{btree_map, BTreeMap};
use std::fmt;

#[doc(hidden)]
pub mod __private {
    pub use std::vec;
}

#[derive(Debug)]
pub struct Error { m: String }
impl fmt::Display for Error { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.m) } }
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, PartialEq, Debug)]
pub struct Number { n: u64, f: f64, k: u8 }
impl Number {
    pub fn as_u64(&self) -> Option<u64> { if self.k == 0 { Some(self.n) } else { None } }
    pub fn as_i64(&self) -> Option<i64> { if self.k == 1 { Some(self.n as i64) } else { None } }
    pub fn as_f64(&self) -> Option<f64> { Some(self.f) }
}
impl fmt::Display for Number { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("n") } }

pub struct Map<K, V> { map: BTreeMap<K, V> }
impl Clone for Map<String, Value> { fn clone(&self) -> Self { Map { map: self.map.clone() } } }
impl PartialEq for Map<String, Value> { fn eq(&self, o: &Self) -> bool { self.map.len() == o.map.len() } }
impl fmt::Debug for Map<String, Value> { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("m") } }
impl Default for Map<String, Value> { fn default() -> Self { Map::new() } }
pub struct Iter<'a> { iter: btree_map::Iter<'a, String, Value> }
impl<'a> Iterator for Iter<'a> { type Item = (&'a String, &'a Value); fn next(&mut self) -> Option<Self::Item> { self.iter.next() } }
pub struct IterMut<'a> { iter: btree_map::IterMut<'a, String, Value> }
impl<'a> Iterator for IterMut<'a> { type Item = (&'a String, &'a mut Value); fn next(&mut self) -> Option<Self::Item> { self.iter.next() } }
pub struct Keys<'a> { iter: btree_map::Keys<'a, String, Value> }
impl<'a> Iterator for Keys<'a> { type Item = &'a String; fn next(&mut self) -> Option<Self::Item> { self.iter.next() } }
pub struct Values<'a> { iter: btree_map::Values<'a, String, Value> }
impl<'a> Iterator for Values<'a> { type Item = &'a Value; fn next(&mut self) -> Option<Self::Item> { self.iter.next() } }
impl<'a> IntoIterator for &'a Map<String, Value> { type Item = (&'a String, &'a Value); type IntoIter = Iter<'a>; fn into_iter(self) -> Iter<'a> { self.iter() } }
impl<'a> IntoIterator for &'a mut Map<String, Value> { type Item = (&'a String, &'a mut Value); type IntoIter = IterMut<'a>; fn into_iter(self) -> IterMut<'a> { IterMut { iter: self.map.iter_mut() } } }
pub enum Entry<'a> { Vacant(VacantEntry<'a>), Occupied(OccupiedEntry<'a>) }
pub struct VacantEntry<'a> { v: btree_map::VacantEntry<'a, String, Value> }
pub struct OccupiedEntry<'a> { v: btree_map::OccupiedEntry<'a, String, Value> }
impl<'a> Entry<'a> {
    pub fn or_insert(self, d: Value) -> &'a mut Value { match self { Entry::Vacant(e) => e.v.insert(d), Entry::Occupied(e) => e.v.into_mut() } }
    pub fn or_insert_with<F: FnOnce() -> Value>(self, d: F) -> &'a mut Value { match self { Entry::Vacant(e) => e.v.insert(d()), Entry::Occupied(e) => e.v.into_mut() } }
}
impl Map<String, Value> {
    pub fn new() -> Self { Map { map: BTreeMap::new() } }
    pub fn len(&self) -> usize { self.map.len() }
    pub fn is_empty(&self) -> bool { self.map.is_empty() }
    pub fn get(&self, k: &str) -> Option<&Value> { self.map.get(k) }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut Value> { self.map.get_mut(k) }
    pub fn contains_key(&self, k: &str) -> bool { self.map.contains_key(k) }
    pub fn remove(&mut self, k: &str) -> Option<Value> { self.map.remove(k) }
    pub fn insert(&mut self, k: String, v: Value) -> Option<Value> { self.map.insert(k, v) }
    pub fn retain<F: FnMut(&String, &mut Value) -> bool>(&mut self, f: F) { self.map.retain(f) }
    pub fn entry<S: Into<String>>(&mut self, k: S) -> Entry<'_> {
        match self.map.entry(k.into()) { btree_map::Entry::Vacant(v) => Entry::Vacant(VacantEntry { v }), btree_map::Entry::Occupied(v) => Entry::Occupied(OccupiedEntry { v }) }
    }
    pub fn iter(&self) -> Iter<'_> { Iter { iter: self.map.iter() } }
    pub fn keys(&self) -> Keys<'_> { Keys { iter: self.map.keys() } }
    pub fn values(&self) -> Values<'_> { Values { iter: self.map.values() } }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Value { #[default] Null, Bool(bool), Number(Number), String(String), Array(Vec<Value>), Object(Map<String, Value>) }
impl fmt::Display for Value { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("v") } }
impl Value {
    pub fn get<I: Index>(&self, i: I) -> Option<&Value> { i.index_into(self) }
    pub fn get_mut<I: Index>(&mut self, i: I) -> Option<&mut Value> { i.index_into_mut(self) }
    pub fn is_object(&self) -> bool { self.as_object().is_some() }
    pub fn is_array(&self) -> bool { self.as_array().is_some() }
    pub fn is_string(&self) -> bool { self.as_str().is_some() }
    pub fn is_null(&self) -> bool { matches!(self, Value::Null) }
    pub fn is_u64(&self) -> bool { self.as_u64().is_some() }
    pub fn as_object(&self) -> Option<&Map<String, Value>> { match self { Value::Object(m) => Some(m), _ => None } }
    pub fn as_object_mut(&mut self) -> Option<&mut Map<String, Value>> { match self { Value::Object(m) => Some(m), _ => None } }
    pub fn as_array(&self) -> Option<&Vec<Value>> { match self { Value::Array(m) => Some(m), _ => None } }
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> { match self { Value::Array(m) => Some(m), _ => None } }
    pub fn as_str(&self) -> Option<&str> { match self { Value::String(m) => Some(m), _ => None } }
    pub fn as_u64(&self) -> Option<u64> { match self { Value::Number(m) => m.as_u64(), _ => None } }
    pub fn as_i64(&self) -> Option<i64> { match self { Value::Number(m) => m.as_i64(), _ => None } }
    pub fn as_f64(&self) -> Option<f64> { match self { Value::Number(m) => m.as_f64(), _ => None } }
    pub fn as_bool(&self) -> Option<bool> { match self { Value::Bool(m) => Some(*m), _ => None } }
    pub fn take(&mut self) -> Value { std::mem::replace(self, Value::Null) }
}
pub trait Index {
    fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value>;
    fn index_into_mut<'v>(&self, v: &'v mut Value) -> Option<&'v mut Value>;
    fn index_or_insert<'v>(&self, v: &'v mut Value) -> &'v mut Value;
}
impl Index for usize {
    fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> { match v { Value::Array(a) => a.get(*self), _ => None } }
    fn index_into_mut<'v>(&self, v: &'v mut Value) -> Option<&'v mut Value> { match v { Value::Array(a) => a.get_mut(*self), _ => None } }
    fn index_or_insert<'v>(&self, v: &'v mut Value) -> &'v mut Value { match v { Value::Array(a) => a.get_mut(*self).unwrap(), _ => panic!() } }
}
impl Index for &str {
    fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> { match v { Value::Object(a) => a.get(*self), _ => None } }
    fn index_into_mut<'v>(&self, v: &'v mut Value) -> Option<&'v mut Value> { match v { Value::Object(a) => a.get_mut(*self), _ => None } }
    fn index_or_insert<'v>(&self, v: &'v mut Value) -> &'v mut Value { match v { Value::Object(a) => a.entry(*self).or_insert(Value::Null), _ => panic!() } }
}
impl Index for &String {
    fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> { self.as_str().index_into(v) }
    fn index_into_mut<'v>(&self, v: &'v mut Value) -> Option<&'v mut Value> { self.as_str().index_into_mut(v) }
    fn index_or_insert<'v>(&self, v: &'v mut Value) -> &'v mut Value { self.as_str().index_or_insert(v) }
}
impl Index for &&str {
    fn index_into<'v>(&self, v: &'v Value) -> Option<&'v Value> { (**self).index_into(v) }
    fn index_into_mut<'v>(&self, v: &'v mut Value) -> Option<&'v mut Value> { (**self).index_into_mut(v) }
    fn index_or_insert<'v>(&self, v: &'v mut Value) -> &'v mut Value { (**self).index_or_insert(v) }
}
static NULL: Value = Value::Null;
impl<I: Index> std::ops::Index<I> for Value { type Output = Value; fn index(&self, i: I) -> &Value { i.index_into(self).unwrap_or(&NULL) } }
impl<I: Index> std::ops::IndexMut<I> for Value { fn index_mut(&mut self, i: I) -> &mut Value { i.index_or_insert(self) } }

fn say(n: u64, f: f64, k: u8) -> Value { Value::Number(Number { n, f, k }) }
macro_rules! sayilar { ($($t:ty)*) => { $(
    impl From<$t> for Value { fn from(x: $t) -> Value { say(x as u64, x as f64, 0) } }
    impl From<$t> for Number { fn from(x: $t) -> Number { Number { n: x as u64, f: x as f64, k: 0 } } }
    impl PartialEq<$t> for Value { fn eq(&self, o: &$t) -> bool { self.as_f64() == Some(*o as f64) } }
    impl Serialize for $t { fn deger(&self) -> Value { Value::from(*self) } }
)* } }
sayilar! { u8 u16 u32 u64 usize i8 i16 i32 i64 }
impl From<f64> for Value { fn from(x: f64) -> Value { say(0, x, 2) } }
impl From<f32> for Value { fn from(x: f32) -> Value { say(0, x as f64, 2) } }
impl From<bool> for Value { fn from(x: bool) -> Value { Value::Bool(x) } }
impl From<String> for Value { fn from(x: String) -> Value { Value::String(x) } }
impl From<&str> for Value { fn from(x: &str) -> Value { Value::String(x.to_string()) } }
impl From<Map<String, Value>> for Value { fn from(x: Map<String, Value>) -> Value { Value::Object(x) } }
impl<T: Into<Value>> From<Vec<T>> for Value { fn from(x: Vec<T>) -> Value { Value::Array(x.into_iter().map(Into::into).collect()) } }
impl PartialEq<&str> for Value { fn eq(&self, o: &&str) -> bool { self.as_str() == Some(*o) } }
impl PartialEq<bool> for Value { fn eq(&self, o: &bool) -> bool { self.as_bool() == Some(*o) } }
impl PartialEq<f64> for Value { fn eq(&self, o: &f64) -> bool { self.as_f64() == Some(*o) } }

/// Gerçeğinde serde'nin `Serialize`'ı.
pub trait Serialize { fn deger(&self) -> Value; }
impl Serialize for f64 { fn deger(&self) -> Value { Value::from(*self) } }
impl Serialize for f32 { fn deger(&self) -> Value { Value::from(*self) } }
impl Serialize for bool { fn deger(&self) -> Value { Value::Bool(*self) } }
impl Serialize for String { fn deger(&self) -> Value { Value::String(self.clone()) } }
impl Serialize for &str { fn deger(&self) -> Value { Value::from(*self) } }
impl Serialize for Value { fn deger(&self) -> Value { self.clone() } }
impl<T: Serialize> Serialize for &T { fn deger(&self) -> Value { (**self).deger() } }
impl<T: Serialize> Serialize for Option<T> { fn deger(&self) -> Value { match self { Some(x) => x.deger(), None => Value::Null } } }
impl<T: Serialize> Serialize for Vec<T> { fn deger(&self) -> Value { Value::Array(self.iter().map(|x| x.deger()).collect()) } }
impl<T: Serialize> Serialize for &[T] { fn deger(&self) -> Value { Value::Array(self.iter().map(|x| x.deger()).collect()) } }
impl<T: Serialize, const N: usize> Serialize for [T; N] { fn deger(&self) -> Value { Value::Array(self.iter().map(|x| x.deger()).collect()) } }
pub trait Deserialize: Sized { fn al(v: Value) -> Self; }
impl Deserialize for Value { fn al(v: Value) -> Self { v } }
pub fn to_value<T>(_v: T) -> Result<Value> { Ok(Value::Null) }
pub fn from_str<T>(_s: &str) -> Result<T> { Err(Error { m: String::new() }) }
pub fn from_slice<T>(_s: &[u8]) -> Result<T> { Err(Error { m: String::new() }) }
pub fn to_vec<T>(_v: &T) -> Result<Vec<u8>> { Ok(Vec::new()) }
pub fn to_string_pretty<T>(_v: &T) -> Result<String> { Ok(String::new()) }
pub fn to_string<T>(_v: &T) -> Result<String> { Ok(String::new()) }
impl FromIterator<Value> for Value { fn from_iter<I: IntoIterator<Item = Value>>(i: I) -> Self { Value::Array(i.into_iter().collect()) } }
impl FromIterator<(String, Value)> for Map<String, Value> { fn from_iter<I: IntoIterator<Item = (String, Value)>>(i: I) -> Self { Map { map: i.into_iter().collect() } } }
pub fn from_value<T>(_v: Value) -> Result<T> { Err(Error { m: String::new() }) }
