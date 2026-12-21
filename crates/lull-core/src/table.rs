//! Dual-storage unified `Table` (SPEC §6).
//!
//! - Non-negative finite integer `Number` keys (`0, 1, 2...`) live in a flat
//!   `Vec<Option<Value>>` array.
//! - Every other `Number` key (negative, fractional) and all `String` keys
//!   live in a `Vec + HashMap` map that preserves insertion order.
//! - `0` (`Number`) and `"0"` (`String`) never collide.
//! - Assigning `nil` deletes the key.
//! - A `NaN` / `Infinity` key raises `ValueError`; a key that is not String/Number raises `TypeError`.

use std::collections::hash_map::Entry;
use std::fmt;
use std::rc::Rc;

use crate::error::{ErrorKind, LullError};
use crate::fxhash::FxHashMap;
use crate::value::Value;

/// Table key: `String` or `Number` (bit pattern).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TableKey {
    String(Rc<str>),
    NumberBits(u64),
}

impl TableKey {
    /// Converts the key back into a `Value`.
    pub fn to_value(&self) -> Value {
        match self {
            TableKey::String(s) => Value::String(s.clone()),
            TableKey::NumberBits(bits) => Value::Number(f64::from_bits(*bits)),
        }
    }
}

/// Key classification.
enum KeyClass {
    Array(usize),
    Map(TableKey),
}

/// Converts a non-negative finite integer `Number` value into an array index.
/// `-0.0` is also treated as `0`.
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
                    format!("invalid table key: {}", n),
                ));
            }
            match array_index(*n) {
                Some(i) => Ok(KeyClass::Array(i)),
                None => {
                    // `-0.0` already falls to 0 in array_index; normalize anyway.
                    let bits = if *n == 0.0 { 0.0f64.to_bits() } else { n.to_bits() };
                    Ok(KeyClass::Map(TableKey::NumberBits(bits)))
                }
            }
        }
        Value::String(s) => Ok(KeyClass::Map(TableKey::String(s.clone()))),
        other => Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "table key must be String or Number, found: {}",
                other.type_name()
            ),
        )),
    }
}

/// Unified table data.
#[derive(Default)]
pub struct Table {
    array: Vec<Option<Value>>,
    map: Vec<(TableKey, Value)>,
    map_index: FxHashMap<TableKey, usize>,
    count: usize,
}

impl Table {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of occupied elements (array + map).
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Does the key exist? An invalid key type raises `TypeError`; NaN/Infinity raises `ValueError`.
    pub fn has(&self, key: &Value) -> Result<bool, LullError> {
        match classify_key(key)? {
            KeyClass::Array(i) => Ok(i < self.array.len() && self.array[i].is_some()),
            KeyClass::Map(k) => Ok(self.map_index.contains_key(&k)),
        }
    }

    /// Reads a key; returns `nil` when absent.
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

    /// Writes a key. A `nil` value deletes the key.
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
                        // Update indices shifted by the removal.
                        for (j, (mk, _)) in self.map.iter().enumerate().skip(idx) {
                            self.map_index.insert(mk.clone(), j);
                        }
                    }
                } else {
                    // One hash lookup for both the update and the insert path.
                    let idx = self.map.len();
                    match self.map_index.entry(k) {
                        Entry::Occupied(e) => {
                            let slot = *e.get();
                            self.map[slot].1 = value;
                        }
                        Entry::Vacant(e) => {
                            let key = e.key().clone();
                            e.insert(idx);
                            self.map.push((key, value));
                            self.count += 1;
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// Deletes a key and returns the previous value (`nil` when absent).
    pub fn remove(&mut self, key: &Value) -> Result<Value, LullError> {
        let old = self.get(key)?;
        if !matches!(old, Value::Nil) {
            self.set(key.clone(), Value::Nil)?;
        }
        Ok(old)
    }

    /// Appends an element to the end of the array (one past the highest index).
    pub fn push(&mut self, value: Value) -> Result<(), LullError> {
        self.array.push(Some(value));
        self.count += 1;
        Ok(())
    }

    /// Fast path for a non-negative integer index (`.(expr)` with a Number key).
    /// Skips key classification entirely.
    pub fn get_array_index(&self, i: usize) -> Value {
        self.array
            .get(i)
            .and_then(|slot| slot.clone())
            .unwrap_or(Value::Nil)
    }

    /// Fast path for `.(expr) = value` with a non-negative integer Number key.
    pub fn set_array_index(&mut self, i: usize, value: Value) {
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
    }

    /// Pops the last occupied element in the array; returns `nil` when empty.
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

    /// Trims empty slots at the end of the array (does not change observable behavior).
    fn trim_array(&mut self) {
        while matches!(self.array.last(), Some(None)) {
            self.array.pop();
        }
    }

    /// `pairs` snapshot: first the occupied array elements in ascending 0.. order,
    /// then the map entries in insertion order.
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

    /// Does a string key exist in the map section? (Testing / debugging.)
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
