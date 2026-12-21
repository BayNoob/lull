//! Faz 4 uçtan uca entegrasyon: `examples/main.lull` + `math_util.lull`
//! gerçek kaynaklarıyla `Engine` üzerinde baştan sona çalıştırılır.

use std::sync::{Arc, Mutex};

use lull_core::{Engine, Host};

const MAIN_SRC: &str = include_str!("../../../examples/main.lull");
const MATH_SRC: &str = include_str!("../../../examples/math_util.lull");

#[derive(Default)]
struct ExamplesHost {
    prints: Mutex<Vec<String>>,
    sleeps: Mutex<Vec<f64>>,
    clock: Mutex<f64>,
}

impl ExamplesHost {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

impl Host for ExamplesHost {
    fn print(&self, text: &str) {
        self.prints.lock().unwrap().push(text.to_string());
    }

    fn input(&self, _prompt: &str) -> Result<String, String> {
        Err("girdi yok".to_string())
    }

    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        let name = target.strip_suffix(".lull").unwrap_or(target);
        if name == "math_util" || name == "examples/math_util" {
            Ok("math_util.lull".to_string())
        } else {
            Err(format!("bilinmeyen modul: {}", target))
        }
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        if resolved == "math_util.lull" {
            Ok(MATH_SRC.to_string())
        } else {
            Err(format!("modul yok: {}", resolved))
        }
    }

    fn clock_secs(&self) -> f64 {
        *self.clock.lock().unwrap()
    }

    fn unix_secs(&self) -> f64 {
        1_700_000_000.0
    }

    fn format_date(&self, _fmt: Option<&str>) -> String {
        "2023-11-14 22:13:20".to_string()
    }

    fn sleep_secs(&self, secs: f64) {
        self.sleeps.lock().unwrap().push(secs);
        if secs.is_finite() && secs > 0.0 {
            *self.clock.lock().unwrap() += secs;
        }
    }

    fn sleep_micros(&self, micros: u64) {
        *self.clock.lock().unwrap() += micros as f64 / 1_000_000.0;
    }
}

#[test]
fn examples_main_end_to_end_full_output() {
    let host = ExamplesHost::new();
    let mut engine = Engine::new(host.clone());
    let result = engine
        .run(MAIN_SRC, "examples/main.lull")
        .expect("examples/main.lull calisabilmeliydi");

    let expected = [
        "Toplam: 7",
        "Iki kat: 10",
        "ilk",
        "string sifir",
        "lull",
        "Lull Test",
        "eksi bir",
        "42 str=42",
        "pair -> 0 = ilk",
        "pair -> 1 = ikinci",
        "pair -> ad = lull",
        "pair -> oyun adi = Lull Test",
        "pair -> 0 = string sifir",
        "pair -> -1 = eksi bir",
        "left read=2",
        "ABC",
        "Yakalandi: TempExpiredError -> temp 'anahtar' okuma kotasi tukendi",
        "Canlandi: XYZ",
        "5'ten buyuk",
        "10'dan buyuk",
        "tur=3",
        "repeat sayac=3",
        "loop adim=2",
        "BayNoob (75) -> yasiyor",
        "msg=kanal-ok",
        "Tamamlandi\t\"lull\"\\v0.1",
    ];
    let actual = host.prints.lock().unwrap().clone();
    assert_eq!(actual, expected.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(result.to_display_string(), "nil");
    assert_eq!(
        host.sleeps.lock().unwrap().as_slice(),
        &[0.02],
        "time.wait(0.02) host uzerinden gecmeli"
    );
}
