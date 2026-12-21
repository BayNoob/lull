---
name: lull-tests
description: lull faz kapıları, altın test matrisi, negatif hata testleri ve benchmark kuralları.
---
# Skill: `lull` Test ve Doğrulama Standartları

Her özellik veya faz kapanışında şu test sınıfları `cargo test --workspace` içinde **eksiksiz** bulunmalıdır:

## 1. Zorunlu Negatif (Hata) Testleri
- `veri.0` -> `SyntaxError`
- `veri[0]` -> `SyntaxError`
- `var t = [ad: "x"]` -> `SyntaxError` (`=` kullanılmalı)
- `0 =! 0` -> `SyntaxError` (`!=` kullanılmalı)
- `"a" + 1` -> `TypeError`
- `val x = 1; x = 2` -> `MutabilityError`
- `loop("abc") {}` -> `TypeError`, `loop(-5) {}` -> `ValueError`
- `temp.left(normalVar)` -> `TempError`
- Tükenmiş `temp` okuma/yazma -> `TempExpiredError`
- Sınıf dışından `private` üye erişimi -> `AccessError`
- Döngüsel `import()` -> `ImportError`

## 2. Zorunlu Pozitif / Kenar Durum Testleri
- `#` tek satır yorum ve `#[[ ... ]]` çok satır yorum (iç içe `[]` içerse bile)
- `42.toString()` ve `"abc".upper()`
- Yeni satır çağrı ayrımı: `var a = f\n(1 + 2)` (`f` çağrılmamalı!)
- Birleşik `Table`: `0` (`Number`) vs `"0"` (`String`) aynı table'da ayrı durmalı; `pairs` 0-tabanlı artan sırada dönmeli; `veri.("len")` built-in metotla çakışmamalı
- `switch`: koşul modunda birden fazla uyan `case` çalışmalı; değer modunda `case > 5`, `case 10, 20`; `default` sadece 0 eşleşmede; **döngü içindeki `switch`'te `break` dış döngüyü kırmamalı!**
- `repeat { var x = 1; ... } until x == 1` (iç local görünürlüğü)
- `for i = 0, i < 5, i++` ve `continue`/`break`
- `temp.left` kotayı düşürmemeli; `temp.set` tükenmiş slotu canlandırmalı; `x++` 1 read + 1 write düşmeli; `temp(1, 0) val C = class { ... }`
- `try/catch err` tüm hata türlerini (`TempExpiredError`, `AccessError`, `TypeError`, `error()`) yakalamalı ve VM stack bozulmamalı
- Closure + open/closed upvalue testi (fonksiyon döndükten sonra local değişken canlı kalmalı)
- `import()` cache testi (aynı modül iki kez `import` edildiğinde top-level kod 1 kez çalışmalı)
- `task.thread()` + `task.channel()` haberleşmesi + `Host` üzerinden `Engine::register_fn` çağrı testi
- `examples/main.lull` uçtan uca çıktı doğrulama testi (beklenen satırları assert et)

## 3. Mikro-Benchmark (Faz 4)
- `for i = 0, i < 100000, i++ { toplam += i }` (release mode: `cargo run --release -p lull-cli -- run ...`) ile süre ölç ve `temp` maliyetinin normal değişkene bulaşmadığını raporla.

## 4. Kalite Kapısı
- `cargo check --workspace` ve `cargo test --workspace` sıfır hata, mümkünse sıfır warning.
- VM stack leak kontrolü: program bitiminde (ve `try/catch` sonrası) beklenmeyen artan değer olmamalı.