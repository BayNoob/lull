# lull (`.lull`)

`lull`, Rust ile yazılmış **bytecode derleyicisi + yığın tabanlı VM** ve gömülebilir çekirdek motordan oluşan küçük bir programlama dilidir. Tek doğruluk kaynağı [`SPEC.md`](SPEC.md) dosyasıdır; bu README kullanım kılavuzudur.

- Harici crate bağımlılığı yoktur (yalnızca `std`).
- `crates/lull-core` dış dünyaya doğrudan erişmez: tüm I/O `Host` trait'i üzerinden geçer.
- `task.spawn` / `task.thread` izole VM + `Channel` ile çalışır.
- `temp` değişkenler erişim kotası (okuma/yazma) ile denetlenir.

## Gereksinimler ve derleme

Rust toolchain (`cargo` + `rustc`) yeterlidir.

```powershell
cargo build
cargo test --workspace
```

Release derlemesi:

```powershell
cargo build --release
```

## CLI kullanımı

```text
lull <komut> <dosya.lull>
Komutlar: check, run, repl, disasm
```

| Komut | Açıklama |
| --- | --- |
| `lull run <dosya.lull>` | Programı `StdHost` (stdout/stdin, dosya modülleri, saat, uyku) ile çalıştırır. |
| `lull check <dosya.lull>` | Lex + parse + `temp` ön denetimi yapar; başarıda `OK <dosya>` yazar. |
| `lull disasm <dosya.lull>` | Derlenmiş bytecode'u okunabilir biçimde yazar. |
| `lull repl` | Kalıcı global ortamla etkileşimli oturum açar. |

Kısayol: tek argüman `.lull` ile bitiyorsa `run` varsayılır (`lull dosya.lull` ≡ `lull run dosya.lull`).

Çıkış kodları: `0` başarı, `1` dosya/derleme/çalışma zamanı hatası, `2` kullanım hatası.

Örnekler:

```powershell
cargo run -p lull-cli -- run examples/main.lull
cargo run -p lull-cli -- check examples/main.lull
cargo run -p lull-cli -- disasm examples/main.lull
cargo run -p lull-cli -- repl
```

### REPL

- Üst düzey `var` / `function` bildirimleri oturum boyunca global olarak kalıcıdır.
- Son üst düzey ifade deyiminin değeri yazdırılır; `nil` sonuçlar yazdırılmaz.
- `{ ( [ ` veya `#[[ ... ]]` tamamlanana kadar `... ` devam istemiyle çok satırlı girdi toplanır.
- Hatalar `stderr`'e yazılır, oturum devam eder; `exit` / `quit` veya EOF oturumu kapatır.
- Standart girdi TTY değilse istemler (`lull> `, `... `) basılmaz.

## VS Code eklentisi

[`editors/vscode-lull`](editors/vscode-lull) klasöründe `.lull` dosyaları için VS Code eklentisi vardır:

- Sözdizimi renklendirme (yorumlar, stringler, sayılar, anahtar kelimeler, tipler, `temp.*`, `time.*`/`task.*`, fonksiyonlar, operatörler)
- Otomatik tamamlama: anahtar kelimeler, tipler, yerleşik fonksiyonlar ve imzaları, `time.`/`task.`/`temp.`/`self.` üyeleri, `.` sonrası metotlar, belgedeki değişken/fonksiyon/parametreler
- Hover ile imza ve açıklama; `#` ve `#[[ ... ]]` yorumları, parantez eşleştirme, otomatik kapatma, girintileme
- Snippet'ler: `fn`, `class`, `if`, `elseif`, `while`, `for`, `forin`, `loopdelay`, `repeat`, `switch`, `try`, `tempvar`
- "lull Dark" renk teması (`Color Theme` listesinden seçilir)

Kurulum için `editors/vscode-lull/README.md` dosyasına bakın; kısa yol:

```powershell
code --install-extension editors/vscode-lull/lull-0.2.0.vsix
```

Ardından VS Code'da `Developer: Reload Window` çalıştırın ve bir `.lull` dosyası açın.

## Dile hızlı bakış

Tam sözdizimi ve semantik için [`SPEC.md`](SPEC.md) ve uçtan uca örnek [`examples/main.lull`](examples/main.lull) dosyasına bakın.

```lull
#[[
  çok satırlı yorum
]]
var ad: String = "lull"
val surum: Number = 1

public function kare(n: Number): Number {
    return n * n
}

print(ad + " " + toString(surum) + " -> " + toString(kare(9)))
```

Temel noktalar:

- **Değişkenler:** `var` değiştirilebilir, `val` sabittir; `public`/`global` üst düzeyde global ve dışa aktarılabilir yapar. Tip etiketi isteğe bağlıdır (`Number`, `String`, `Boolean`, `Table`, `Function`, `Class`, `Instance`, `Thread`, `Channel`, `Any`, `Nil`).
- **Fonksiyonlar / closure'lar:** `function ad(...) { ... }`, `function(...) { ... }` ve 0 parametreli `{ ... }` ifadeleri; yakalanan yereller hücre olarak paylaşılır.
- **Sınıflar:** `class { public var alan = ...; public function init(...) { ... } }`; `self`, `public`/`private` erişim denetimi.
- **Tablolar:** `[1, 2, ad = "x", ("anahtar") = 3]`; erişim `tablo.ad`, `tablo.(0)`, `tablo.("0")`, atama `tablo.ad = ...`. `0` (Number) ile `"0"` (String) anahtarları ayrıdır.
- **Döngüler:** `while`, `loop(ms)`, `repeat { ... } until kosul`, `for i = 0, i < n, i++ { ... }`, `for k, v in pairs(tablo) { ... }` (`pairs` yalnızca bu özel formda kullanılır).
- **`switch`:** değer veya koşul modu; koşul modunda birden fazla uyan `case` çalışır, `break` yalnızca en içteki `switch`'i keser.
- **Hata yönetimi:** `try { ... } catch hata { ... }`; `hata` tablosunda `kind` ve `message` alanları vardır.
- **`temp` kotaları:** `temp(okuma, yazma) var x = ...`; `_` sınırsız demektir. `temp.left(x)`, `temp.set(x, r, w)`, `temp.add(x, dr, dw)`, `temp.lock(x)` yardımcıları kullanılır. Kota tükenince `TempExpiredError`, geçersiz kullanımda `TempError` oluşur.
- **Modüller:** `import("dosya.lull")` (uzantı otomatik eklenir); `public`/`global` üyeler tablo olarak döner, modül bir kez çalışır.
- **Eşzamanlılık:** `task.channel()`, `task.spawn(...)`, `task.thread(...)`; thread'ler `start()`, `join()`, `cancel()`, `status()` ile yönetilir.
- **Yerleşikler:** `print`, `input`, `toString`, `toNumber`, `typeof`, `error`, `time.clock/unix/date/wait/sleep` ve metotlar (`len`, `upper`, `lower`, `trim`, `contains`, `push`, `pop`, `hasKey`, `remove`, `floor`, `ceil`, `abs` vb.).

## Rust'a gömme

`crates/lull-core` doğrudan bir kütüphane olarak kullanılabilir. Çalışan örnek: [`examples/embed_rust/src/main.rs`](examples/embed_rust/src/main.rs).

```powershell
cargo run -p lull-embed-example
```

Örnekte gösterilenler:

- Özel `Host` implementasyonu (sanal I/O, modül erişimi, saat),
- `Engine::register_fn` ile tipli Rust fonksiyonu kaydı,
- `Engine::register_native` ile ham native fonksiyon kaydı,
- `Engine::with_max_steps` ile adım limiti (sandbox),
- `Engine::run(source, source_name)` ve `Engine::repl_session()`.

Beklenen çıktı:

```text
[lull] hesap=86
embed tamam: sonuc=86
sandbox: adim limiti calisti (RuntimeError)
```

## Proje yapısı

```text
crates/lull-core/       Lexer, parser, AST, bytecode derleyici, VM, stdlib, Host, task
crates/lull-cli/        lull komut satırı (run, check, disasm, repl) ve StdHost
examples/main.lull      Uçtan uca dil örneği (math_util.lull ile)
examples/math_util.lull Örnek modül
examples/bench.lull     Mikro-benchmark betiği
examples/embed_rust/    Rust'a gömme örneği
editors/vscode-lull/    VS Code eklentisi (renklendirme, snippet, tema)
skills/                 Ajan iş akışı ve kalite standartları
SPEC.md                 Dil spesifikasyonu (tek doğruluk kaynağı)
```

## Test ve kalite kapısı

```powershell
cargo check --workspace --all-targets
cargo test --workspace
```

- Birim, parser, VM, class/control/fn/module/task, REPL, CLI ve `examples/main.lull` uçtan uca çıktı testleri dahildir.
- `lull-core/src` içinde doğrudan `println!`/`std::fs`/`std::io::stdin` kullanılmaz.
- Test matrisi için [`skills/lull-tests/SKILL.md`](skills/lull-tests/SKILL.md) dosyasına bakın.

## Mikro-benchmark

```powershell
cargo run --release -p lull-cli -- run examples/bench.lull
```

`examples/bench.lull`, 100.000 iterasyonluk normal `var` ve `temp` döngülerini karşılaştırır. Örnek release ölçümü (donanıma göre değişir): normal döngü ~0.02 sn, `temp` döngüsü ~0.04 sn; normal değişken yolunda `temp` veya kilit maliyeti yoktur.

## Kapsam

v0.1 kapsamı tamamlanmıştır (Faz 0–4). v0.2+ yol haritası (`SPEC.md` §15): JIT/native derleme, tipli hızlı opcode geçişi, dinamik eklenti yükleyici, string interpolation, sınıf kalıtımı, LSP/VS Code eklentisi ve `fs`/`json`/`http` stdlib.
