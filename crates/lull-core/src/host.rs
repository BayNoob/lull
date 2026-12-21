//! `Host` trait'i: `lull-core`'un dış dünyayla tek temas noktası.
//!
//! `lull-core` doğrudan stdio, dosya sistemi, saat veya OS sleep çağrısı
//! yapmaz; tüm dış etkileşim bu trait üzerinden sağlanır.

/// Dış dünya köprüsü. `Send + Sync + 'static` olduğundan `Arc<dyn Host>`
/// üzerinden thread'ler arasında paylaşılabilir (Faz 3 `task`).
pub trait Host: Send + Sync + 'static {
    /// Tek satır metin yazar (`print`).
    fn print(&self, text: &str);

    /// Kullanıcıdan bir satır okur (`input`).
    fn input(&self, prompt: &str) -> Result<String, String>;

    /// `from` dosyasından bakıldığında `target` modülünün çözümlenmiş yolunu döndürür.
    fn resolve_module(&self, from: Option<&str>, target: &str) -> Result<String, String>;

    /// Çözümlenmiş modülün kaynak metnini okur.
    fn load_module(&self, resolved: &str) -> Result<String, String>;

    /// Monotonik saat (saniye).
    fn clock_secs(&self) -> f64;

    /// Unix zaman damgası (saniye).
    fn unix_secs(&self) -> f64;

    /// Biçimlendirilmiş tarih/saat (varsayılan UTC `YYYY-MM-DD HH:mm:ss`).
    fn format_date(&self, fmt: Option<&str>) -> String;

    /// Saniye cinsinden uyku.
    fn sleep_secs(&self, secs: f64);

    /// Mikrosaniye cinsinden uyku (`loop(mikrosaniye)`).
    fn sleep_micros(&self, micros: u64);
}
