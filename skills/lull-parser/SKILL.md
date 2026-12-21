---
name: lull-parser
description: lull lexer, token, AST ve recursive-descent/Pratt parser invariants ve zorlu syntax tuzakları.
---
# Skill: `lull` Lexer & Parser Kuralları

Lexer veya Parser üzerinde herhangi bir değişiklik yapmadan önce bu kontrol listesinin tamamına uy:

## Lexer Invariant'ları
1. **Satır ve Sütun Takibi:** Her token `(line, col)` span bilgisini taşır; tüm `SyntaxError` mesajları satır/sütun gösterir.
2. **Yorumlar:** `#` karakterinden hemen sonra `[[` geliyorsa çok satır yorum (`]]` ile kapanır; kapanmazsa `SyntaxError`). Aksi halde `\n`'e kadar tek satır yorum.
3. **Sayı + Nokta Ayrımı:**
   - `3.14` -> `Number(3.14)`
   - `42.toString()` -> `Number(42)`, `Dot`, `Ident("toString")` (`42.` sonrası rakam yoksa ondalık değildir!).
   - `veri.0` -> `Ident("veri")`, `Dot`, `Number(0)` — parser `.` sonrasında doğrudan `Number` görünce **`SyntaxError` ("Sayı key için parantez kullan: .(0)")** fırlatır!
4. **Satır Sonu Flag'i:** Token üzerinde `newline_before: bool` veya açık `Newline` token'ı tut.

## Parser Invariant'ları
1. **Aynı Satır Çağrı Kuralı:** `(` postfix çağrı olarak yalnızca önceki ifadeyle **aynı satırdaysa** bağlanır.
2. **Köşeli Parantez:** `[` **her zaman** yeni `Table` literali başlatır. Postfix `expr[i]` gördüğünde **`SyntaxError` ("lull'da erişim [] değil .() ile yapılır")** fırlat.
3. **Table İçinde `=` Key Ataması:**
   - `ad = expr` -> string key `"ad"`
   - `"oyun adi" = expr` -> string key `"oyun adi"`
   - `(expr) = expr` -> dinamik key
   - `expr` -> bir sonraki 0-tabanlı pozisyonel index
   - `:` table içinde yasaktır (`SyntaxError`).
4. **Tip Konumu:** `var x: Type = expr`, `val y: Type = expr`, `function f(a: Type, b: Type = 0): RetType { ... }`, `for i: Type = 0, ...`.
5. **Görünürlük:** Dosya/fonksiyon içinde `local`/`private` ve `global`/`public` alias; `class` gövdesi içinde yalnızca `public`/`private`.
6. **`{}` Ayrımı:**
   - Kontrol kelimeleri (`if`, `elseif`, `else`, `while`, `for`, `loop`, `repeat`, `switch`, `case`, `default`, `try`, `catch`, `class`) arkasındaki `{` -> **blok**.
   - İfade konumundaki `{` (`= {`, `({`, `[{`, `return {`, `, {`) -> **0 parametreli anonim fonksiyon**.
7. **Döngüler:**
   - `for k, v in pairs(tbl) [do] { ... }` vs `for i = 0, i < 10, i++ [do] { ... }` (`in` olup olmamasıyla ayır).
   - `repeat { ... } until cond` (`until` ifadesi gövde kapsamına bakabilmeli!).
   - `loop { ... }` ve `loop(expr) { ... }`.
8. **`switch`:**
   - `switch { ... }` (koşul modu: her `case` boolean ifade).
   - `switch expr { ... }` (değer modu: `case 1`, `case > 5`, `case 10, 20`).
   - `break` context stack'inde `Loop` ile `Switch` ayrı etiketlenir; `switch` içindeki `break` sadece `Switch`'e bağlanır!
9. **`temp.*` Özel Formları:** `temp.left(ident)`, `temp.set(ident, r, w)`, `temp.add(ident, dr, dw)`, `temp.lock(ident)` normal `Load` üretmeyen ayrı AST düğümü olarak parse edilir (`ident` dışında argüman gelirse `TempError`).
10. **Operatörler:** `!=` (`=!` yasak), `and`/`or`/`not`, `String + String`, sağa ilişkili `^` (`-2^2 == -4`), sağa ilişkili ternary `c ? a : b`, `x++`/`x--` statement ve `for` adım ifadesinde.
11. **`then` ve `do`:** Opsiyonel — varken ve yokken birebir aynı AST üretilmeli.