# `lull` Proje Kuralları ve Ajan İş Akışı

Bu repo sıfırdan **`lull` (`.lull`)** programlama dilinin Rust Bytecode VM + gömülebilir motorudur.
Tek doğruluk kaynağı **`SPEC.md`** dosyasıdır.

## Kesin Yasaklar
- Global `@roblox` ve `@blender` subagent'larını bu projede **ASLA kullanma** (onlar Studio/Blender içindir).
- `SPEC.md` içinde olmayan sözdizimi uydurma; belirsizlik veya çelişki görürsen kod yazmadan önce kullanıcıya sor.
- Tree-walking interpreter yazma — doğrudan **Bytecode Compiler + Stack VM** kur.
- `crates/lull-core` içinde doğrudan `println!`, `std::fs`, `std::io::stdin` veya global değişken kilidi (`Mutex`) kullanma; tüm dış I/O `Host` trait'inden geçer.
- Her değişken erişiminde global `Arc<Mutex<...>>` kullanma; `task` izole VM + `Channel` ile çalışır.
- Kırmızı `cargo test` varken sonraki faza geçme; gereksiz bağımlılık (crate) ekleme (mümkünse sadece `std` ile v0.1'i tamamla).

## Zorunlu Skill Dosyaları (Her Görevden Önce İlgili Olanı Oku)
- Lexer / Parser / AST / Token işlerinde: `skills/lull-parser/SKILL.md`
- Bytecode Compiler / VM / `Table` / `temp` / `class` / `Host` / `task` işlerinde: `skills/lull-vm/SKILL.md`
- Test, hata senaryosu, faz kapanışı ve benchmark işlerinde: `skills/lull-tests/SKILL.md`

## Proje-Özel Subagent Takımı (`.opencode/agents/`)
- `@lull-arch` (`freecode/free`, read-only): Mimari, opcode tasarımı, edge case ve görev bölümü.
- `@lull-vm` (`freecode/muse-ember`): Net görev maddelerine göre Rust kodu ve test uygulaması.
- `@lull-qa` (`freecode/free`, read-only): Parser tuzakları, VM stack dengesi, memory/thread bug'ları ve `SPEC.md` uyum denetimi.

> Not: Subagent'lar arayüzde `@lull-*` olarak görünmezse aynı iş bölümünü ana ajanda uygula ve ilgili `skills/*/SKILL.md` dosyasını okumadan koda girme.

## Faz Kapıları (Her Faz Sonunda `cargo test` + `cargo check --workspace` Yeşil)
- **Faz 0:** Ortam doğrulama (`cargo`/`rustc`), Cargo workspace (`crates/lull-core`, `crates/lull-cli`), `@lull-arch` mimari ve opcode planı.
- **Faz 1:** Token + Lexer + AST + Parser + `lull check` + parser unit testleri (negatif syntax testleri dahil).
- **Faz 2:** Bytecode Compiler + Disassembler (`lull disasm`) + Core Stack VM (locals, globals, ops, `String + String`, dual-storage `Table`, `temp` özel opcode'ları, `switch` multi-match + `break`, tüm döngüler, `try/catch err`).
- **Faz 3:** Fonksiyon/closure/upvalue + `class` (`self`, `init`, `public`/`private`) + `import()` cache/cycle + `Host` trait + `StdHost` + `Engine::register_native` & `register_fn` + `time` + `task` (izole VM + `channel`).
- **Faz 4:** CLI (`run`, `check`, `repl`, `disasm`), `examples/main.lull` uçtan uca entegrasyon testi, Rust embed örneği, temel performans mikro-benchmark'ı ve `@lull-qa` kapanış denetimi.

## Teslim Raporu
Her faz sonunda kısaca yaz:
1. Değişen/eklenen dosyalar
2. `cargo test` çıktısı özeti (geçen/kalan test sayısı)
3. Kalan riskler veya `SPEC.md` soruları
4. Bir sonraki fazın başlangıç kontrolü