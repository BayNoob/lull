//! Phase 4 end-to-end integration: `examples/main.lull` + `math_util.lull`
//! run from start to finish on `Engine` with their real sources.

use std::sync::{Arc, Mutex};

use lull_core::{Engine, Host};

const MAIN_SRC: &str = include_str!("../../../examples/main.lull");
const DUNGEON_SRC: &str = include_str!("../../../examples/dungeon_lite.lull");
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
        Err("no input".to_string())
    }

    fn resolve_module(&self, _from: Option<&str>, target: &str) -> Result<String, String> {
        let name = target.strip_suffix(".lull").unwrap_or(target);
        if name == "math_util" || name == "examples/math_util" {
            Ok("math_util.lull".to_string())
        } else {
            Err(format!("unknown module: {}", target))
        }
    }

    fn load_module(&self, resolved: &str) -> Result<String, String> {
        if resolved == "math_util.lull" {
            Ok(MATH_SRC.to_string())
        } else {
            Err(format!("module not found: {}", resolved))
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
        .expect("examples/main.lull should be runnable");

    let expected = [
        "Sum: 7",
        "Double: 10",
        "first",
        "string zero",
        "lull",
        "Lull Test",
        "minus one",
        "42 str=42",
        "pair -> 0 = first",
        "pair -> 1 = second",
        "pair -> name = lull",
        "pair -> game name = Lull Test",
        "pair -> 0 = string zero",
        "pair -> -1 = minus one",
        "left read=2",
        "ABC",
        "Caught: TempExpiredError -> temp 'key' read quota exhausted",
        "Revived: XYZ",
        "greater than 5",
        "greater than 10",
        "rounds=3",
        "repeat count=3",
        "loop step=2",
        "BayNoob (75) -> alive",
        "msg=channel-ok",
        "Done\t\"lull\"\\v0.5.0",
    ];
    let actual = host.prints.lock().unwrap().clone();
    assert_eq!(actual, expected.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    assert_eq!(result.to_display_string(), "nil");
    assert_eq!(
        host.sleeps.lock().unwrap().as_slice(),
        &[0.02],
        "time.wait(0.02) must go through the host"
    );
}

#[test]
fn examples_dungeon_lite_end_to_end() {
    let host = ExamplesHost::new();
    let mut engine = Engine::new(host.clone());
    let result = engine
        .run(DUNGEON_SRC, "examples/dungeon_lite.lull")
        .expect("examples/dungeon_lite.lull should be runnable");

    let joined = host.prints.lock().unwrap().join("\n");
    for needle in [
        "Chosen: Mossy Hall (danger 1)",
        "Ada survived",
        "Loot: coin, coin, moss",
        "Reversed copy: moss, coin, coin",
        "Original order kept: coin, coin, moss",
        "Save: {\"title\":\"dungeon_lite save\",\"hero\":\"Ada\"",
        "Loaded: dungeon_lite save | Ada | hp=12 | loot=3",
        "StartsWith=true EndsWith=true",
        "Slug=dungeon_lite-save slice=dungeon_lite",
        "Chars=l|u|l|l",
        "Power=16 clamp=10 sign=-1",
        "Rounding=2,3,-2",
        "MinMax=1,3 abs=7",
        "Done",
    ] {
        assert!(
            joined.contains(needle),
            "missing {:?} in:\n{}",
            needle,
            joined
        );
    }
    assert_eq!(result.to_display_string(), "nil");
    assert!(host.sleeps.lock().unwrap().is_empty());
}
