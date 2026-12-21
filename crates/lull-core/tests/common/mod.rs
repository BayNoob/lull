//! VM test yardımcıları: `RecordingHost` + çalıştırma sarmalayıcıları.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lull_core::{Host, LullError, Value, Vm};

/// Testler için dış dünyayı kaydeden `Host`.
#[derive(Default)]
pub struct RecordingHost {
    pub prints: Mutex<Vec<String>>,
    pub inputs: Mutex<Vec<String>>,
    pub sleeps_micros: Mutex<Vec<u64>>,
    pub sleeps_secs: Mutex<Vec<f64>>,
    /// `resolve_module`/`load_module` için sahte modül kaynakları.
    pub modules: Mutex<HashMap<String, String>>,
    /// Monotonik saat (saniye). `sleep_*` çağrıları saati ilerletir.
    pub clock: Mutex<f64>,
    /// Unix zaman damgası (saniye).
    pub unix: Mutex<f64>,
    /// `format_date` için isteğe bağlı sabit çıktı.
    pub date: Mutex<Option<String>>,
}

impl RecordingHost {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn printed(&self) -> Vec<String> {
        self.prints.lock().unwrap().clone()
    }

    pub fn text(&self) -> String {
        self.printed().join("\n")
    }

    pub fn push_input(&self, s: &str) {
        self.inputs.lock().unwrap().push(s.to_string());
    }

    pub fn sleep_micros_log(&self) -> Vec<u64> {
        self.sleeps_micros.lock().unwrap().clone()
    }

    pub fn sleep_secs_log(&self) -> Vec<f64> {
        self.sleeps_secs.lock().unwrap().clone()
    }

    pub fn set_module(&self, name: &str, source: &str) {
        self.modules
            .lock()
            .unwrap()
            .insert(name.to_string(), source.to_string());
    }

    pub fn set_clock(&self, secs: f64) {
        *self.clock.lock().unwrap() = secs;
    }

    pub fn set_unix(&self, secs: f64) {
        *self.unix.lock().unwrap() = secs;
    }

    pub fn set_date(&self, date: &str) {
        *self.date.lock().unwrap() = Some(date.to_string());
    }
}

impl Host for RecordingHost {
    fn print(&self, text: &str) {
        self.prints.lock().unwrap().push(text.to_string());
    }

    fn input(&self, _prompt: &str) -> Result<String, String> {
        let mut q = self.inputs.lock().unwrap();
        if q.is_empty() {
            Err("girdi yok".to_string())
        } else {
            Ok(q.remove(0))
        }
    }

    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        let map = self.modules.lock().unwrap();
        if map.contains_key(target) {
            return Ok(target.to_string());
        }
        let bare = target.strip_suffix(".lull").unwrap_or(target);
        if map.contains_key(bare) {
            return Ok(bare.to_string());
        }
        Ok(target.to_string())
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        let map = self.modules.lock().unwrap();
        map.get(resolved)
            .cloned()
            .ok_or_else(|| format!("modul yok: {}", resolved))
    }

    fn clock_secs(&self) -> f64 {
        *self.clock.lock().unwrap()
    }

    fn unix_secs(&self) -> f64 {
        *self.unix.lock().unwrap()
    }

    fn format_date(&self, _fmt: Option<&str>) -> String {
        self.date
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| "1970-01-01 00:00:00".to_string())
    }

    fn sleep_secs(&self, secs: f64) {
        self.sleeps_secs.lock().unwrap().push(secs);
        if secs.is_finite() && secs > 0.0 {
            *self.clock.lock().unwrap() += secs;
        }
    }

    fn sleep_micros(&self, micros: u64) {
        self.sleeps_micros.lock().unwrap().push(micros);
        *self.clock.lock().unwrap() += micros as f64 / 1_000_000.0;
    }
}

/// Programı derler ve taze VM'de çalıştırır; (sonuç, host, son yığın uzunluğu).
pub fn run_with(src: &str) -> (Result<Value, LullError>, Arc<RecordingHost>, usize) {
    run_with_steps(src, None)
}

/// Hazır `RecordingHost` ile çalıştırır: (sonuç, son yığın uzunluğu).
pub fn run_host(
    host: Arc<RecordingHost>,
    src: &str,
) -> (Result<Value, LullError>, usize) {
    let proto = match lull_core::compile(src, "test.lull") {
        Ok(p) => p,
        Err(e) => return (Err(e), 0),
    };
    let mut vm = Vm::new(host, None);
    let res = vm.run_proto(proto);
    let stack_len = vm.stack_len();
    (res, stack_len)
}

/// Hazır host ile başarılı çalıştırma bekler (yığın boş olmalı).
pub fn run_ok_host(host: Arc<RecordingHost>, src: &str) -> Value {
    let (res, stack_len) = run_host(host, src);
    match res {
        Ok(v) => {
            assert_eq!(stack_len, 0, "program sonunda yigin bos olmali (kalan: {})\nkaynak:\n{}", stack_len, src);
            v
        }
        Err(e) => panic!("calisma basarili olmaliydi, hata: {}\nkaynak:\n{}", e, src),
    }
}

/// Adım limitli çalıştırma.
pub fn run_with_steps(
    src: &str,
    max_steps: Option<u64>,
) -> (Result<Value, LullError>, Arc<RecordingHost>, usize) {
    let host = RecordingHost::new();
    let proto = match lull_core::compile(src, "test.lull") {
        Ok(p) => p,
        Err(e) => return (Err(e), host, 0),
    };
    let mut vm = Vm::new(host.clone(), max_steps);
    let res = vm.run_proto(proto);
    let stack_len = vm.stack_len();
    (res, host, stack_len)
}

/// Başarılı çalıştırma bekler: değer + host döndürür; yığın boş olmalıdır.
pub fn run_ok(src: &str) -> (Value, Arc<RecordingHost>) {
    let (res, host, stack_len) = run_with(src);
    match res {
        Ok(v) => {
            assert_eq!(
                stack_len, 0,
                "program sonunda yigin bos olmali (kalan: {})\nkaynak:\n{}",
                stack_len, src
            );
            (v, host)
        }
        Err(e) => panic!("calisma basarili olmaliydi, hata: {}\nkaynak:\n{}", e, src),
    }
}

/// Başarılı çalıştırmanın `return` değerini metne çevirir.
pub fn eval_str(src: &str) -> String {
    run_ok(src).0.to_display_string()
}

/// Başarılı çalıştırmanın `print` çıktı satırlarını döndürür.
pub fn printed(src: &str) -> Vec<String> {
    run_ok(src).1.printed()
}

/// Hata bekler (derleme veya çalışma zamanı); yığın sızıntısı kontrol edilir.
pub fn run_err(src: &str) -> LullError {
    let (res, _host, stack_len) = run_with(src);
    match res {
        Ok(v) => panic!(
            "hata bekleniyordu, ancak basarili oldu ({:?})\nkaynak:\n{}",
            v, src
        ),
        Err(e) => {
            assert_eq!(stack_len, 0, "hata sonrasi yigin bos olmali (kalan: {})", stack_len);
            e
        }
    }
}
