//! Dual-storage unified `Table` (SPEC §6).
//!
//! - Non-negative finite integer `Number` keys (`0, 1, 2...`) live in a flat
//!   `Vec<Value>` array (8 bytes per slot; holes use the internal `Empty` tag).
//! - Every other `Number` key (negative, fractional) and all `String` keys
//!   live in a `Vec + HashMap` map that preserves insertion order.
//! - `0` (`Number`) and `"0"` (`String`) never collide.
//! - Assigning `nil` deletes the key.
//! - A `NaN` / `Infinity` key raises `ValueError`; a key that is not String/Number raises `TypeError`.

use std::fmt;
use std::rc::Rc;

use crate::error::{ErrorKind, LullError};
use crate::fxhash::FxHashMap;
use crate::value::{LStr, Value, View};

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

/// Converts a non-negative finite integer `Number` value into an array index.
/// `-0.0` is also treated as `0`.
fn array_index(n: f64) -> Option<usize> {
    if n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64 {
        Some(if n == 0.0 { 0 } else { n as usize })
    } else {
        None
    }
}

fn check_finite_key(n: f64) -> Result<(), LullError> {
    if n.is_nan() || n.is_infinite() {
        return Err(LullError::new(
            ErrorKind::ValueError,
            format!("invalid table key: {}", n),
        ));
    }
    Ok(())
}

fn number_bits(n: f64) -> u64 {
    if n == 0.0 {
        0.0f64.to_bits()
    } else {
        n.to_bits()
    }
}

fn invalid_key_error(key: &Value) -> LullError {
    LullError::new(
        ErrorKind::TypeError,
        format!(
            "table key must be String or Number, found: {}",
            key.type_name()
        ),
    )
}

/// Unified table data.
#[derive(Clone, Default)]
pub struct Table {
    array: Vec<Value>,
    map: Vec<(TableKey, Value)>,
    /// String and non-array number keys point into `map`. Two separate maps
    /// let string lookups borrow `&str` directly (no `Rc` clone on lookup/update).
    str_index: FxHashMap<Rc<str>, usize>,
    num_index: FxHashMap<u64, usize>,
    count: usize,
    /// Built-in virtual module tables (`import("json")`, `import("fs")`) expose
    /// their own keys even when a key collides with a built-in Table method
    /// (for example `fs.remove`).
    builtin_module: bool,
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
        match key.view() {
            View::Number(n) => {
                check_finite_key(n)?;
                Ok(match array_index(n) {
                    Some(i) => i < self.array.len() && !self.array[i].is_empty(),
                    None => self.num_index.contains_key(&number_bits(n)),
                })
            }
            View::String(s) => Ok(self.str_index.contains_key(s.as_str())),
            _ => Err(invalid_key_error(key)),
        }
    }

    /// Reads a key; returns `nil` when absent.
    pub fn get(&self, key: &Value) -> Result<Value, LullError> {
        match key.view() {
            View::Number(n) => {
                check_finite_key(n)?;
                Ok(match array_index(n) {
                    Some(i) => self.get_array_index(i),
                    None => self.get_num_index(number_bits(n)),
                })
            }
            View::String(s) => Ok(self.get_str(s.as_str())),
            _ => Err(invalid_key_error(key)),
        }
    }

    /// Writes a key. A `nil` value deletes the key.
    pub fn set(&mut self, key: Value, value: Value) -> Result<(), LullError> {
        match key.view() {
            View::Number(n) => {
                check_finite_key(n)?;
                match array_index(n) {
                    Some(i) => self.set_array_index(i, value),
                    None => self.set_num_entry(number_bits(n), value),
                }
                Ok(())
            }
            View::String(s) => {
                if value.is_nil() {
                    self.delete_str(s.as_str());
                } else if let Some(&idx) = self.str_index.get(s.as_str()) {
                    self.map[idx].1 = value;
                } else {
                    let rc = s.rc().clone();
                    let idx = self.map.len();
                    self.str_index.insert(rc.clone(), idx);
                    self.map.push((TableKey::String(rc), value));
                    self.count += 1;
                }
                Ok(())
            }
            _ => Err(invalid_key_error(&key)),
        }
    }

    /// Inserts a string-keyed entry even when the value is `nil` (used by the
    /// JSON parser so `{"key": null}` keeps its key for round-tripping).
    pub fn set_string_keep_nil(&mut self, key: &str, value: Value) {
        if let Some(&idx) = self.str_index.get(key) {
            self.map[idx].1 = value;
        } else {
            let rc: Rc<str> = Rc::from(key);
            let idx = self.map.len();
            self.str_index.insert(rc.clone(), idx);
            self.map.push((TableKey::String(rc), value));
            self.count += 1;
        }
    }

    /// Reads a string key without cloning it on lookup.
    #[inline]
    pub fn get_str(&self, key: &str) -> Value {
        self.str_index
            .get(key)
            .map(|&idx| self.map[idx].1.clone())
            .unwrap_or(Value::Nil)
    }

    /// Fast path used by the VM for string-keyed writes: no key clone unless inserted.
    #[inline]
    pub fn set_str(&mut self, key: &LStr, value: Value) {
        let s = key.as_str();
        if value.is_nil() {
            self.delete_str(s);
        } else if let Some(&idx) = self.str_index.get(s) {
            self.map[idx].1 = value;
        } else {
            let rc = key.rc().clone();
            let idx = self.map.len();
            self.str_index.insert(rc.clone(), idx);
            self.map.push((TableKey::String(rc), value));
            self.count += 1;
        }
    }

    fn get_num_index(&self, bits: u64) -> Value {
        self.num_index
            .get(&bits)
            .map(|&idx| self.map[idx].1.clone())
            .unwrap_or(Value::Nil)
    }

    fn set_num_entry(&mut self, bits: u64, value: Value) {
        if value.is_nil() {
            if let Some(idx) = self.num_index.remove(&bits) {
                self.remove_map_at(idx);
            }
            return;
        }
        if let Some(&idx) = self.num_index.get(&bits) {
            self.map[idx].1 = value;
        } else {
            let idx = self.map.len();
            self.num_index.insert(bits, idx);
            self.map.push((TableKey::NumberBits(bits), value));
            self.count += 1;
        }
    }

    fn delete_str(&mut self, key: &str) {
        if let Some(idx) = self.str_index.remove(key) {
            self.remove_map_at(idx);
        }
    }

    /// Removes `map[idx]` (its index entry was already removed) and reindexes
    /// the entries shifted down by the removal.
    fn remove_map_at(&mut self, idx: usize) {
        self.map.remove(idx);
        self.count -= 1;
        for (j, (mk, _)) in self.map.iter().enumerate().skip(idx) {
            match mk {
                TableKey::String(s) => {
                    self.str_index.insert(s.clone(), j);
                }
                TableKey::NumberBits(b) => {
                    self.num_index.insert(*b, j);
                }
            }
        }
    }

    /// Deletes a key and returns the previous value (`nil` when absent).
    pub fn remove(&mut self, key: &Value) -> Result<Value, LullError> {
        let old = self.get(key)?;
        if !old.is_nil() {
            self.set(key.clone(), Value::Nil)?;
        }
        Ok(old)
    }

    /// Appends an element to the end of the array (one past the highest index).
    pub fn push(&mut self, value: Value) -> Result<(), LullError> {
        self.array.push(value);
        self.count += 1;
        Ok(())
    }

    /// Fast path for a non-negative integer index (`.(expr)` with a Number key).
    /// Skips key classification entirely.
    #[inline]
    pub fn get_array_index(&self, i: usize) -> Value {
        match self.array.get(i) {
            Some(v) if !v.is_empty() => v.clone(),
            _ => Value::Nil,
        }
    }

    /// Fast path for `.(expr) = value` with a non-negative integer Number key.
    #[inline]
    pub fn set_array_index(&mut self, i: usize, value: Value) {
        if value.is_nil() {
            if i < self.array.len() && !self.array[i].is_empty() {
                self.array[i] = Value::Empty;
                self.count -= 1;
                self.trim_array();
            }
        } else {
            if i >= self.array.len() {
                self.array.resize(i + 1, Value::Empty);
            }
            if self.array[i].is_empty() {
                self.count += 1;
            }
            self.array[i] = value;
        }
    }

    /// Pops the last occupied element in the array; returns `nil` when empty.
    pub fn pop(&mut self) -> Value {
        while let Some(last) = self.array.last() {
            if !last.is_empty() {
                let v = self.array.pop().unwrap_or(Value::Nil);
                self.count -= 1;
                return v;
            }
            self.array.pop();
        }
        Value::Nil
    }

    /// Trims empty slots at the end of the array (does not change observable behavior).
    fn trim_array(&mut self) {
        while matches!(self.array.last(), Some(v) if v.is_empty()) {
            self.array.pop();
        }
    }

    /// `pairs` snapshot: first the occupied array elements in ascending 0.. order,
    /// then the map entries in insertion order.
    pub fn snapshot_pairs(&self) -> Vec<(Value, Value)> {
        let mut out = Vec::with_capacity(self.count);
        for (i, slot) in self.array.iter().enumerate() {
            if !slot.is_empty() {
                out.push((Value::Number(i as f64), slot.clone()));
            }
        }
        for (k, v) in &self.map {
            out.push((k.to_value(), v.clone()));
        }
        out
    }

    /// Does a string key exist in the map section? (Testing / debugging.)
    pub fn has_map_string(&self, key: &str) -> bool {
        self.str_index.contains_key(key)
    }

    /// Positional (array) slots with their indices, in ascending order.
    /// Holes and map entries are skipped.
    pub fn array_entries(&self) -> Vec<(usize, Value)> {
        self.array
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.is_empty())
            .map(|(i, v)| (i, v.clone()))
            .collect()
    }

    /// Positional (array) values in ascending index order (holes skipped).
    pub fn array_values(&self) -> Vec<Value> {
        self.array
            .iter()
            .filter(|v| !v.is_empty())
            .cloned()
            .collect()
    }

    /// Overwrites an existing occupied array slot with a non-nil value.
    pub fn write_array_slot(&mut self, index: usize, value: Value) {
        if index < self.array.len() && !self.array[index].is_empty() {
            self.array[index] = value;
        }
    }

    /// Shallow copy (same value handles, independent array/map storage).
    pub fn shallow_copy(&self) -> Table {
        self.clone()
    }

    /// Marks this table as a built-in virtual module table.
    pub(crate) fn mark_builtin_module(&mut self) {
        self.builtin_module = true;
    }

    /// Is this a built-in virtual module table?
    pub(crate) fn is_builtin_module(&self) -> bool {
        self.builtin_module
    }

    /// Map-section entries (non-array keys) in insertion order.
    pub fn map_snapshot(&self) -> Vec<(Value, Value)> {
        self.map
            .iter()
            .map(|(k, v)| (k.to_value(), v.clone()))
            .collect()
    }
}

impl fmt::Debug for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.snapshot_pairs().iter().map(|(k, v)| (k, v)))
            .finish()
    }
}
