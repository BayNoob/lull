---
name: lull-vm
description: lull Bytecode Compiler, Stack VM, dual-storage Table, temp opcodes, class, Host trait ve channel tabanlı task kuralları.
---
# Skill: `lull` Bytecode Compiler & VM Kuralları

## 1. Crate Sınırı
- `crates/lull-core`: Saf motor (`lexer`, `token`, `ast`, `parser`, `bytecode`, `compiler`, `value`, `table`, `vm`, `host`, `stdlib`, `engine`, `error`). OS/FS/stdio çağrısı **yok**.
- `crates/lull-cli`: `StdHost`, CLI argümanları (`run`, `check`, `repl`, `disasm`).
- Geleceğe dönük: AST/slotlarda opsiyonel `Option<TypeTag>` sakla ki v0.2'de `ADD_NUM` gibi typed opcode veya JIT eklemek kolay olsun.

## 2. Bytecode ve Stack Disiplini
- Her `Chunk`: `code: Vec<OpCode>`, `constants: Vec<Constant>`, `lines: Vec<(u32, u32)>`.
- `lull disasm` çıktısı okunabilir olsun (opcode index, mnemonic, operand, satır).
- Yerel değişkenler derleme anında slot index'e çözülür (`GetLocal(u16)`, `SetLocal(u16)`).
- Closure upvalue'ları klasik *Lua open/closed upvalue* mantığıyla stack kapandığında heap'e taşınır.
- `repeat { ... } until cond`: `repeat` gövdesi içinde açılan local slotlar `until` koşulu derlenene kadar scope'tan **pop edilmez**; döngü çıkışında pop edilir.
- `switch` derlemesi: Her `case` ayrı bağımsız test edilir; bir `matched: bool` local bayrağı tutulur. `break` `switch` çıkış jump'ına patch edilir; `default` yalnızca `matched == false` ise çalışır.
- `try/catch`: VM'de `handlers: Vec<TryFrame>` (chunk, ip, stack_top, call_depth). Runtime hatası (`LullError`) fırlatıldığında handler varsa stack sarılır, `[kind = ..., message = ...]` `Table`'ı `err` slotuna konur ve `catch` bloğuna atlanır.

## 3. Dual-Storage `Table`
```rust
// Tasarım yönü (isimlendirme serbest)
struct TableData {
    array: Vec<Option<Value>>,          // 0..len ardışık tam sayı key'ler
    map: Vec<(TableKey, Value)>,        // veya IndexMap-benzeriinsertion-ordered map (crate eklemeden Vec+HashMap)
}
```
- `0` (`Number`) -> `array[0]`, `"0"` (`String`) -> `map`. İkisi **asla çakışmaz**.
- `pairs(tbl)` önce `0..array.len()` dolu elemanlarını artan sırada, sonra `map` girdilerini eklenme sırasında döndürür.
- `Table`, `Instance` ve `Class` paylaşımı tek thread içinde `Rc<RefCell<...>>` ile kilitsiz (fast) yapılır; thread sınırını geçerken kontrollü `SendableValue` snapshot'ına dönüştürülür!

## 4. `temp(r, w)` Sıfır Ek Maliyet
- Normal `var`/`val`: standart `GetLocal`/`SetLocal` / `GetGlobal`/`SetGlobal`.
- `temp` değişkenleri: derleyici bu değişkenin `is_temp = true` olduğunu compile-time sembol tablosunda bilir ve yalnızca onun için `GetTemp`/`SetTemp`/`TempLeft`/`TempSet`/`TempAdd`/`TempLock` opcode'ları üretir.
- `None` = sınırsız (`_`), `Some(n)` = kalan hak. `n == 0` olduğunda `TempExpiredError`.
- Bileşik atama (`+=`, `++`): `GetTemp` + hesap + `SetTemp` (1 read + 1 write).

## 5. `Host` Trait ve Embed API
```rust
pub trait Host: Send + Sync + 'static {
    fn print(&self, text: &str);
    fn input(&self, prompt: &str) -> Result<String, String>;
    fn resolve_module(&self, from: Option<&str>, target: &str) -> Result<String, String>;
    fn load_module(&self, resolved: &str) -> Result<String, String>;
    fn clock_secs(&self) -> f64;
    fn unix_secs(&self) -> f64;
    fn format_date(&self, fmt: Option<&str>) -> String;
    fn sleep_secs(&self, secs: f64);
    fn sleep_micros(&self, micros: u64);
}
```
- `Engine::new(host)` + `Engine::with_max_steps(n)` (sandbox fuel).
- `Engine::register_native(name, func)` (raw `&[Value] -> Result<Value, LullError>`).
- `Engine::register_fn(name, func)` (`FromValue`/`IntoValue` + makro ile 0..=4 parametre).

## 6. Concurrency (`task`) — Mutex Darboğazsız
- Global VM state `Send` olmak zorunda değildir; `task.spawn` / `task.thread` yeni bir OS thread'inde sıfır kilitli **yeni VM** açar (`Arc<dyn Host>` paylaşılır).
- Bytecode fonksiyonu (`Arc<FunctionProto>`) immutable olduğu için kopyalanmadan paylaşılır; argümanlar ve yakalanan upvalue'lar `SendableValue` (derin kopya; `Channel` handle `Arc` ile paylaşılır) olarak geçirilir.
- `task.channel()` `std::sync::mpsc::channel()` üzerine ince `Arc<Mutex<Receiver<SendableValue>>>` + `Sender` sarmalayıcısı kullanır. Hot loop değişkenleri asla mutex görmez.