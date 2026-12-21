# lull VS Code eklentisi

`.lull` dosyalari icin sozdizimi renklendirme, snippet'ler ve "lull Dark" renk temasi.

## Icerik

- `syntaxes/lull.tmLanguage.json`: TextMate dilbilgisi (`source.lull`); yorumlar (`#`, `#[[ ... ]]`), stringler, sayilar, anahtar kelimeler, tipler, yerlesik fonksiyonlar, `temp.*` yardimcilari, `time.*`/`task.*`, fonksiyon adlari, erisim ve islec renklendirmesi.
- `language-configuration.json`: `#` satir yorumu, `#[[` / `]]` blok yorumu, parantez eslestirme, otomatik kapatma, girintileme ve katlama kurallari.
- `extension.js` + `core.js`: otomatik tamamlama ve hover.
  - Anahtar kelimeler, tipler (`Number`, `String`, ...), sabitler (`true`, `false`, `nil`), yerlesik fonksiyonlar ve imzalari.
  - Nokta sonrasi uyeler: `time.` (`sleep`, `wait`, `clock`, `os`, `date`), `task.` (`spawn`, `thread`, `channel`), `temp.` (`left`, `set`, `add`, `lock`), `self.` (sinif uyeleri), `catch` degiskeni (`kind`, `message`) ve genel metotlar (`len`, `push`, `upper`, `start`, ...).
  - Belgede tanimli degisken, fonksiyon, parametre, `for` ve `catch` adlari.
  - Hover ile imza/aciklama.
- `snippets/lull.json`: `fn`, `class`, `if`, `elseif`, `while`, `for`, `forin`, `loopdelay`, `repeat`, `switch`, `try`, `tempvar`.
- `themes/lull-dark-color-theme.json`: "lull Dark" temasi (`Color Theme` listesinden secilir).

Tema opsiyoneldir; eklenti aktif olunca renkler kullandiginiz temanin ayarlarini izler.

## Kurulum

### Yontem 1: Gelistirici modu (F5)

1. VS Code'da bu klasoru acin (`editors/vscode-lull`).
2. `F5` tusuna basin; yeni pencerede eklenti yuklenir.
3. `examples/main.lull` gibi bir dosyayi acin.

### Yontem 2: Dogrudan kopyalama

Klasoru VS Code uzanti dizinine kopyalayin ve VS Code'u yeniden baslatin:

```powershell
Copy-Item -Recurse -Force .\editors\vscode-lull "$env:USERPROFILE\.vscode\extensions\lull-lang.lull-0.2.0"
```

### Yontem 3: VSIX paketi

```powershell
npx @vscode/vsce package --allow-missing-repository
code --install-extension lull-0.2.0.vsix
```

### Test

```powershell
node test/core.test.js
```

## Notlar

- Otomatik tamamlama ve hover istemci tarafinda calisir (dil sunucusu/LSP degildir); editorde ayrica hata denetimi yoktur, bunun icin `lull check <dosya.lull>` kullanin.
- Calistirma icin terminalden `lull <dosya.lull>` veya `lull run <dosya.lull>` kullanin.
