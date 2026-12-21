//! Çift depolamalı birleşik `Table` (SPEC §6).
//!
//! - Negatif olmayan sonlu tam sayı `Number` key'ler (`0, 1, 2...`) düz
//!   `Vec<Option<Value>>` dizisinde tutulur.
//! - Diğer tüm `Number` key'ler (negatif, kesirli) ve tüm `String` key'ler
//!   eklenme sırasını koruyan `Vec + HashMap` haritasında tutulur.
//! - `0` (`Number`) ile `"0"` (`String`) asla çakışmaz.
//! - `nil` atamak key'i siler.
//! - `NaN` / `Infinity` key `ValueError`, String/Number dışındaki key `TypeError`.

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use crate::error::{ErrorKind, LullError};
use crate::value::Value;

/// Tablo anahtarı: `String` veya `Number` (bit deseni).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TableKey {
    String(Rc<str>),
    NumberBits(u64),
}

impl TableKey {
    /// Anahtarı `Value`'ya geri çevirir.
    pub fn to_value(&self) -> Value {
        match self {
            TableKey::String(s) => Value::String(s.clone()),
            TableKey::NumberBits(bits) => Value::Number(f64::from_bits(*bits)),
        }
    }
}

/// Key sınıflandırması.
enum KeyClass {
    Array(usize),
    Map(TableKey),
}

/// Negatif olmayan sonlu tam sayı `Number` değerini dizi indeksine çevirir.
/// `-0.0` da `0` kabul edilir.
fn array_index(n: f64) -> Option<usize> {
    if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64 {
        Some(if n == 0.0 { 0 } else { n as usize })
    } else {
        None
    }
}

fn classify_key(key: &Value) -> Result<KeyClass, LullError> {
    match key {
        Value::Number(n) => {
            if n.is_nan() || n.is_infinite() {
                return Err(LullError::new(
                    ErrorKind::ValueError,
                    format!("gecersiz table key: {}", n),
                ));
            }
            match array_index(*n) {
                Some(i) => Ok(KeyClass::Array(i)),
                None => {
                    // `-0.0` zaten array_index'te 0'a düşer; normalizasyon.
                    let bits = if *n == 0.0 { 0.0f64.to_bits() } else { n.to_bits() };
                    Ok(KeyClass::Map(TableKey::NumberBits(bits)))
                }
            }
        }
        Value::String(s) => Ok(KeyClass::Map(TableKey::String(s.clone()))),
        other => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "table key String veya Number olmalidir, bulunan: {}",
                other.type_name()
            ),
        )),
    }
}

/// Birleşik tablo verisi.
#[derive(Default)]
pub struct Table {
    array: Vec<Option<Value>>,
    map: Vec<(TableKey, Value)>,
    map_index: HashMap<TableKey, usize>,
    count: usize,
}

impl Table {
    pub fn new() -> Self {
        Self::default()
    }

    /// Dolu eleman sayısı (dizi + harita).
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Key var mı? Geçersiz key türü `TypeError`, NaN/Sonsuz `ValueError`.
    pub fn has(&self, key: &Value) -> Result<bool, LullError> {
        match classify_key(key)? {
            KeyClass::Array(i) => Ok(i < self.array.len() && self.array[i].is_some()),
            KeyClass::Map(k) => Ok(self.map_index.contains_key(&k)),
        }
    }

    /// Key okur; yoksa `nil`.
    pub fn get(&self, key: &Value) -> Result<Value, LullError> {
        match classify_key(key)? {
            KeyClass::Array(i) => Ok(self
                .array
                .get(i)
                .and_then(|slot| slot.clone())
                .unwrap_or(Value::Nil)),
            KeyClass::Map(k) => Ok(self
                .map_index
                .get(&k)
                .map(|&idx| self.map[idx].1.clone())
                .unwrap_or(Value::Nil)),
        }
    }

    /// Key yazar. `nil` değer key'i siler.
    pub fn set(&mut self, key: Value, value: Value) -> Result<(), LullError> {
        match classify_key(&key)? {
            KeyClass::Array(i) => {
                if matches!(value, Value::Nil) {
                    if i < self.array.len() && self.array[i].is_some() {
                        self.array[i] = None;
                        self.count -= 1;
                        self.trim_array();
                    }
                } else {
                    if i >= self.array.len() {
                        self.array.resize(i + 1, None);
                    }
                    if self.array[i].is_none() {
                        self.count += 1;
                    }
                    self.array[i] = Some(value);
                }
                Ok(())
            }
            KeyClass::Map(k) => {
                if matches!(value, Value::Nil) {
                    if let Some(idx) = self.map_index.remove(&k) {
                        self.map.remove(idx);
                        self.count -= 1;
                        // Silme sonrası kaymış indeksleri güncelle.
                        for (j, (mk, _)) in self.map.iter().enumerate().skip(idx) {
                            self.map_index.insert(mk.clone(), j);
                        }
                    }
                } else if let Some(&idx) = self.map_index.get(&k) {
                    self.map[idx].1 = value;
                } else {
                    let idx = self.map.len();
                    self.map_index.insert(k.clone(), idx);
                    self.map.push((k, value));
                    self.count += 1;
                }
                Ok(())
            }
        }
    }

    /// Key'i siler ve eski değeri döndürür (yoksa `nil`).
    pub fn remove(&mut self, key: &Value) -> Result<Value, LullError> {
        let old = self.get(key)?;
        if !matches!(old, Value::Nil) {
            self.set(key.clone(), Value::Nil)?;
        }
        Ok(old)
    }

    /// Dizi sonuna eleman ekler (dizideki en yüksek indeksin bir fazlası).
    pub fn push(&mut self, value: Value) -> Result<(), LullError> {
        let idx = self.array.len();
        self.array.push(None);
        self.set(Value::Number(idx as f64), value)
    }

    /// Dizideki son dolu elemanı çıkarır; boşsa `nil`.
    pub fn pop(&mut self) -> Value {
        while let Some(last) = self.array.last() {
            if last.is_some() {
                let v = self.array.pop().and_then(|x| x).unwrap_or(Value::Nil);
                self.count -= 1;
                return v;
            }
            self.array.pop();
        }
        Value::Nil
    }

    /// Dizi sonundaki boş yuvaları kırpar (gözlemlenebilir davranışı değiştirmez).
    fn trim_array(&mut self) {
        while matches!(self.array.last(), Some(None)) {
            self.array.pop();
        }
    }

    /// `pairs` snapshot'ı: önce dizi 0.. artan sırada dolu elemanlar,
    /// sonra harita eklenme sırasında.
    pub fn snapshot_pairs(&self) -> Vec<(Value, Value)> {
        let mut out = Vec::with_capacity(self.count);
        for (i, slot) in self.array.iter().enumerate() {
            if let Some(v) = slot {
                out.push((Value::Number(i as f64), v.clone()));
            }
        }
        for (k, v) in &self.map {
            out.push((k.to_value(), v.clone()));
        }
        out
    }

    /// Harita bölümünde bir string key var mı? (Test / hata ayıklama.)
    pub fn has_map_string(&self, key: &str) -> bool {
        self.map_index
            .contains_key(&TableKey::String(Rc::from(key)))
    }
}

impl fmt::Debug for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.snapshot_pairs().iter().map(|(k, v)| (k, v)))
            .finish()
    }
}
