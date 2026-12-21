# `lull` Programlama Dili Şartnamesi (v0.1 — Rust Bytecode VM)

- **Dil / Uzantı:** `lull` / `.lull`
- **Slogan:** *Quiet syntax. Zero noise.*
- **CLI:** `lull run <dosya.lull>`, `lull check <dosya.lull>`, `lull repl`, `lull disasm <dosya.lull>`
- **Çalışma Mimarisi:** Cargo Workspace — `crates/lull-core` (gömülebilir kütüphane + Bytecode VM) ve `crates/lull-cli` (standalone CLI + `StdHost`).

---

## 1. Mimari Hedefler (Hız + Gömülebilirlik + Rust Uyumu)
- **Doğrudan Bytecode VM:** Kaynak kod `Lexer -> Parser -> AST -> Bytecode Compiler -> Stack VM` hattında çalışır (tree-walking interpreter kurulmaz).
- **Sabit Yerel Slotlar:** Yerel değişkenler derleme anında stack indeksine (`LOAD_LOCAL idx`, `STORE_LOCAL idx`) çevrilir; sıcak döngülerde `HashMap` araması yapılmaz.
- **Sıfır Maliyetli Normal Değişkenler:** `temp(read, write)` yalnızca `temp` ile tanımlanan slotlarda özel opcode (`LOAD_TEMP` / `STORE_TEMP`) kullanır; normal `var`/`val` değişkenlerde sayaç yükü yoktur.
- **Çift Depolamalı Birleşik `Table`:** 0 tabanlı ardışık negatif olmayan tam sayı key'ler (`0, 1, 2...`) düz `Vec<Value>` dizisinde, diğer tüm key'ler (string, negatif, float, seyrek sayı) ayrı bir haritada tutulur.
- **`Host` Trait İzolasyonu:** `lull-core` doğrudan stdio, dosya sistemi, saat veya OS sleep ile konuşmaz. Tüm dış etkileşim `Send + Sync + 'static` olan `Host` trait'i üzerinden sağlanır (`StdHost` CLI'de, `SandboxHost` gömülü kullanımda).
- **Native Interop:** `Engine::register_native` ve makro tabanlı `Engine::register_fn` (0..=4 parametre) ile Rust fonksiyonları `.lull` içinden doğrudan çağrılabilir.
- **Fuel / Sandbox Desteği:** VM opsiyonel bir adım sayacı (`max_steps`) ve `Host` sınırı destekleyebilecek yapıda kurulur.

---

## 2. Lexer ve Yorum Satırları
- Noktalı virgül (`;`) opsiyoneldir; ifadeler satır sonuyla ayrılır.
- Tek satır yorum: `#` karakterinden satır sonuna kadar.
- Çok satır yorum: `#[[` ile `]]` arası. `#` hemen ardından `[[` geliyorsa blok yorum, aksi halde tek satır yorumdur.
- Sayı + nokta kuralı: `42.toString()` dizisi `Number(42)`, `Dot`, `Ident("toString")` olarak tokenize edilir.
- Aynı satır çağrı kuralı: `(` yalnızca önceki ifadeyle **aynı satırdaysa** fonksiyon çağrısı sayılır (`var a = b\n(c)` çağrı olarak birleşmez).
- String literalleri: UTF-8, çift tırnak `"..."`, kaçışlar: `\n`, `\t`, `\r`, `\"`, `\\`.

---

## 3. Veri Tipleri ve Opsiyonel Tip Kontrolü
Değerler dinamiktir; tip yazmak zorunlu değildir (`not forced`). Tip belirtilirse atama, parametre ve `return` anında runtime kontrolü yapılır; uyuşmazlık `TypeError` üretir.

- `Number` (`f64`; tam sayı değerli ise çıktı verirken `.0` olmadan yazdırılır)
- `String`, `Boolean` (`true`, `false`), `nil`
- `Table` (tek tip birleşik dizi + harita)
- `Function` (closure / native fonksiyon)
- `Class`, `Instance`
- `Thread`, `Channel`
- `Any` (belirtilmemiş tiple eşdeğer)

`typeof(x)` yukarıdaki tip adını `String` olarak döndürür.

---

## 4. Değişkenler, Görünürlük ve Tip Sözdizimi
Tip `:` işareti **değişken/parametre adının hemen yanında, `=` öncesinde** yer alır:

```lull
var x: String = "z"
val y: Number = 0
var sade = 42
```

- `var`: değiştirilebilir. `val`: sabit (yeniden atama `MutabilityError` üretir).
- Varsayılan kapsam: `local`.
- Dosya ve fonksiyon kapsamında alias'lar: `local` ≡ `private`, `global` ≡ `public`.
- `class { ... }` gövdesinde: `public` / `private` **üye erişim belirtecidir** (`local` / `global` üye için `SyntaxError`).
- İç kapsamda aynı isimle yeni `var`/`val` tanımlamak dıştakini gölgeler (shadowing).

---

## 5. `temp(okuma, yazma)` — Değiştirilebilir Erişim Kotası
```lull
temp(4, 8) public var anahtar: String = "ABC"
temp(2, 0) val token: String = "TEK"
temp(3, _) var sayac: Number = 0       # sınırsız yazma
temp(_, 2) var sadeceYaz: String = "A" # sınırsız okuma
```

- 1. sayı (`read`): okuma veya (fonksiyon/sınıf ise) çağırma hakkı.
- 2. sayı (`write`): yeniden atama hakkı (`val` için `0` olmalıdır).
- Bileşik atama (`x += 1`) ve `x++`/`x--` işlemleri 1 `read` + 1 `write` tüketir.
- Hak `0` iken okuma/yazma yapılırsa **`TempExpiredError`** fırlatılır (`try/catch` ile yakalanabilir).
- Özel yardımcılar (compiler özel formu; **hak tüketmez**, doğrudan değişken identifier'ı alır):
  - `temp.left(x)` -> `[read = r, write = w]` (sınırsız için `nil`)
  - `temp.set(x, r, w)` -> hakları baştan ayarlar (tükenmiş değişkeni canlandırabilir)
  - `temp.add(x, dr, dw)` -> kalan hakka ekler/çıkarır (alt sınır `0`)
  - `temp.lock(x)` -> kalan hakları `(0, 0)` yapar
- `temp` olmayan değişkende veya literal/ifadede `temp.*` kullanmak `TempError` üretir.

---

## 6. Birleşik `Table` ve Nokta Erişimi
- **Oluşturma yalnızca `[...]`** (`{...}` asla table değildir).
- **Erişim yalnızca `.`** (`liste[0]` **yasaktır**, `SyntaxError`).
- İçeride key ataması **`=`** iledir (`:` yalnızca tip ve ternary içindir).
- Pozisyonel elemanlar 0 tabanlıdır. `0` (`Number`) ve `"0"` (`String`) **ayrı key'lerdir**.

```lull
var veri = [
    "a",                       # 0 (Number)
    "b",                       # 1 (Number)
    ad = "lull",               # "ad" (String — boşluksuzsa tırnak opsiyonel)
    "oyun adi" = "Lull Game",  # "oyun adi" (String — boşluk varsa tırnak şart)
    "0" = "str sifir",         # "0" (String)
    (-1) = "eksi",             # -1 (Number)
    (dinamikKey) = "deger"     # ifade/değişken key için () şart
]

print(veri.ad)                 # boşluksuz string key () opsiyonel
print(veri.("ad"))             # parantezli de geçerli
print(veri.("oyun adi"))       # boşluklu string key
print(veri.(0))                # sayı key için () ZORUNLU
print(veri.("0"))              # "str sifir"
print(veri.(dinamikKey))       # değişken değeriyle erişim
veri.(1) = "B"
veri.ad = "lull 0.1"
```

- **Yasak:** `veri.0` -> **`SyntaxError`** (sayılarda parantez zorunlu).
- **Metot önceliği:** `veri.len()` built-in metoda gider; raw key her durumda `veri.("len")` ile okunur.

---

## 7. Operatörler ve Öncelik (Düşükten Yükseğe)
1. Atama (statement): `=`, `+=`, `-=`, `*=`, `/=`, `%=`, `^=` ve güncelleme: `x++`, `x--` (statement veya `for` adım ifadesi)
2. Ternary (sağa ilişkili): `koşul ? doğru : yanlış`
3. `or` (kısa devreli)
4. `and` (kısa devreli)
5. `==`, `!=` (`=!` yasaktır)
6. `<`, `<=`, `>`, `>=`
7. `+`, `-` (`String + String` birleştirir; `String + Number` -> `TypeError`, gizli dönüşüm yok)
8. `*`, `/`, `%`
9. Tekli (unary): `-`, `not`
10. `^` (sağa ilişkili; `-2^2 == -4`)
11. Postfix: `.ident`, `.(expr)`, `(args...)`
12. Birincil: literaller, tanımlayıcı, `(expr)`, `[...]`, `{...}`, `function(...) {...}`, `class {...}`, `import(...)`

---

## 8. Bloklar ve Fonksiyonlar
- `if`, `elseif`, `else`, `while`, `for`, `loop`, `repeat`, `switch`, `case`, `default`, `try`, `catch`, `class` arkasındaki `{ ... }` **kontrol bloğudur**.
- İfade konumundaki `{ ... }` (`var f = { ... }`, `task.spawn({ ... })`, `[{ ... }]`) **0 parametreli anonim fonksiyon (closure)** olarak parse edilir.
- Parametreli anonim fonksiyon: `function(a: Number, b: Number): Number { return a + b }`.
- İsimli fonksiyon: `[local|private|global|public] function Isim(a: Number, b: Number = 0): Number { ... }`.
- `then` ve `do` opsiyoneldir.

---

## 9. Sınıflar (`class`) — First-Class Değer
```lull
public val Oyuncu = class {
    public var ad: String = "Isimsiz"
    private var can: Number = 100

    public function init(ad: String, can: Number) {
        self.ad = ad
        self.can = can
    }

    public function hasarAl(m: Number) {
        self.can = self.can - m
        if self.can < 0 { self.can = 0 }
    }

    public function canOku(): Number {
        return self.can
    }
}

var p = Oyuncu("BayNoob", 100)   # 'new' yok
```

- Metot içinde `self` implicit gelir (parametre listesine yazılmaz).
- Sınıf dışından `private` alana/metoda erişim `AccessError` fırlatır.
- `temp(1, 0) val Boss = class { ... }` gibi `temp` ile birleşir.
- Kalıtım (`class(Parent)`) v0.2'dedir.

---

## 10. Akış Kontrolü
### `if / elseif / else` (`then` opsiyonel)
### `switch` (Çoklu Eşleşme — Tüm Uyan `case`'ler Çalışır)
- **Koşul modu (`switch { ... }`):** Her `case` tam boolean ifade yazar; doğru olan **tüm** bloklar sırayla çalışır.
- **Değer modu (`switch x { ... }`):** `case 1`, `case > 5`, `case 10, 20` kısayollarıyla her `case` bağımsız test edilir; doğru olan **tüm** bloklar çalışır.
- `default`: Yalnızca **hiçbir** `case` eşleşmediyse çalışır.
- `break` (`case` içinde): Yalnızca o `switch`'in kalan `case`'lerine bakmayı durdurur; dıştaki döngüyü kırmaz.

### Döngüler (`do` opsiyonel)
- `loop { ... }` veya `loop(mikrosaniye) { ... }` — argüman `Number >= 0` olmalıdır (`TypeError`/`ValueError`).
- `while koşul [do] { ... }`
- `repeat { ... } until koşul` — en az 1 kez çalışır; `koşul` `true` olunca durur; `until` gövdedeki yerel değişkenleri görür.
- `for i = 0, i < 10, i++ [do] { ... }` — 3 parça virgülle ayrılır; `i` döngüye yereldir (opsiyonel `: Type` desteklenir).
- `for key, value in pairs(tbl) [do] { ... }` — önce 0 tabanlı sayısal key'ler artan sırada, sonra kalan key'ler eklenme sırasında gezilir.
- `break` ve `continue`: en içteki döngüyü (veya `switch` içindeki `break` için yalnızca `switch`'i) kontrol eder.

---

## 11. Hata Yakalama
```lull
try {
    error("sorun cikti")
} catch err {
    print(err.kind + ": " + err.message)
}
```
- `err` bir `Table`'dır: `[kind = String, message = String]`.
- Standart `kind` değerleri: `SyntaxError`, `TypeError`, `MutabilityError`, `TempExpiredError`, `TempError`, `AccessError`, `ValueError`, `ImportError`, `RuntimeError`.

---

## 12. Modüller (`import`)
- `var m = import("yol/dosya.lull")` (`.lull` yoksa otomatik eklenir; çağıran dosyaya göre `Host` üzerinden çözülür).
- Sonuçlar cache'lenir; döngüsel `import` tespit edilip `ImportError` fırlatılır.
- Açık `return` varsa o değer, yoksa üst düzey `public`/`global` tanımları içeren bir `Table` döner.

---

## 13. Concurrency (`task`) — Global Mutex Yok
- `Arc<Mutex<...>>` ile her değişken okumasında kilit **alınmaz**.
- `task.spawn(fn, args...)` ve `task.thread(fn, args...)` yeni hafif **izole VM** başlatır (bytecode chunk + argümanlar/upvalue değerleri güvenli biçimde kopyalanır; `Host` ise `Arc<dyn Host>` ile paylaşılır).
- Thread'ler arası iletişim **`task.channel()`** ile yapılır:
  - `var ch = task.channel()`
  - `ch.send(deger)` -> kanala değer yollar
  - `ch.recv()` -> değer gelene kadar bekler
  - `ch.tryRecv()` -> varsa değeri, yoksa `nil` döndürür
- `Thread` handle metotları: `.start()`, `.join()`, `.cancel()`, `.status()` (`"ready" | "running" | "done" | "cancelled"`).

---

## 14. Standart Kütüphane (v0.1)
- **Genel:** `print(...)`, `input(prompt?)`, `pairs(tbl)`, `len(x)`, `typeof(x)`, `toString(x)`, `toNumber(x)`, `error(msg)`
- **String:** `.len()`, `.upper()`, `.lower()`, `.trim()`, `.contains(s)`
- **Number:** `.toString()`, `.floor()`, `.ceil()`, `.abs()`
- **Table:** `.len()`, `.push(v)`, `.pop()`, `.hasKey(k)`, `.remove(k)`
- **`time`:** `time.sleep(sn)`, `time.wait(sn)` (geçen gerçek süreyi döndürür), `time.clock()`, `time.os()`, `time.date(fmt?)`
- **`task`:** `task.spawn(fn, ...)`, `task.thread(fn, ...)`, `task.channel()`

---

## 14.1 Uygulama Kararları (v0.1 Netleştirmeleri)
- **Sınıf içi `temp`:** `class` gövdesinde alan düzeyinde `temp(...)` v0.1'de `SyntaxError`'dır; sınıfı tutan dış değişkenlerde ve metot local'lerinde desteklenir.
- **`pairs`:** Yalnızca `for k, v in pairs(tbl)` özel formudur. Tek başına `pairs(tbl)` çağrısı hata (`ValueError`), `Table` olmayan argüman `TypeError` üretir. Döngü girişinde anahtar snapshot'ı alınır: önce 0 tabanlı sayısal key'ler artan sırada, ardından diğer key'ler eklenme sırasında.
- **`print`:** `print(a, b, ...)` argümanları tek boşluk (`" "`) ile birleştirip tek satır yazar; `print()` boş satır basar; tam sayı değerli `Number` `.0` olmadan yazdırılır. Dönüş `nil`.
- **Küçük semantikler:** `typeof(nil) == "nil"`. Varsayılan parametre, argüman eksik veya `nil` ise uygulanır. `time.date()` varsayılanı UTC `YYYY-MM-DD HH:mm:ss` biçimindedir (saf `std`). `1e5` üs gösterimi v0.1'de yoktur. `not` önceliği `(not a) == b` şeklindedir.
- **Thread durumları:** `status()` küçük harf döndürür: `"ready" | "running" | "done" | "cancelled"`.
  - `join()` -> `nil`; `running` ise bekler, thread yakalanmamış hata fırlattıysa bunu çağıran thread'e iletir (`try/catch` yakalayabilir); `ready` iken `RuntimeError`; `done`/`cancelled` iken no-op.
  - `cancel()` -> `ready` iken doğrudan `"cancelled"`; `running` iken kooperatif `AtomicBool` bayrağıyla sonraki VM adımında durup `"cancelled"`; `done`/`cancelled` iken no-op.
  - `start()` -> yalnızca `"ready"` durumunda çalışır; aksi halde `RuntimeError`.
- **`error(msg)`:** `kind = "RuntimeError"`; `msg` string değilse `toString` ile metne çevrilir.

## 15. v0.1 Dışı (v0.2+ Yol Haritası)
- Cranelift JIT / native binary derleyici
- Typed / unboxed hızlı opcode geçişi (`ADD_NUM` vb.) — v0.1'de mimari buna hazır bırakılır
- Dinamik Rust `cdylib` eklenti yükleyici (`import("lib.dll")`)
- String interpolation (`"skor: {skor}"`), sınıf kalıtımı (`class(Parent)`), LSP / VS Code eklentisi, `fs`/`json`/`http` stdlib.