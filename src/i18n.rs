//! Dukungan dua bahasa: Indonesia dan Inggris.
//!
//! Teks ditulis langsung di tempat pemakaiannya: `tr("Simpan", "Save")`.
//! Bahasa yang dipilih disimpan ke file konfigurasi agar diingat saat aplikasi dibuka lagi.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Id,
    En,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::Id, Lang::En];

    pub fn name(self) -> &'static str {
        match self {
            Lang::Id => "Bahasa Indonesia",
            Lang::En => "English",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Id => "id",
            Lang::En => "en",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        match code.trim() {
            "id" => Some(Lang::Id),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    match LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        _ => Lang::Id,
    }
}

/// Ganti bahasa dan simpan pilihannya.
pub fn set_lang(lang: Lang) {
    LANG.store(lang as u8, Ordering::Relaxed);
    if let Some(path) = config_path() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, lang.code());
    }
}

/// Baca bahasa yang tersimpan (dipanggil sekali saat aplikasi mulai).
pub fn load() {
    let saved = config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| Lang::from_code(&s));
    if let Some(l) = saved {
        LANG.store(l as u8, Ordering::Relaxed);
    }
}

/// Pilih teks sesuai bahasa aktif.
pub fn tr(id: &'static str, en: &'static str) -> &'static str {
    match lang() {
        Lang::Id => id,
        Lang::En => en,
    }
}

fn config_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }?;
    Some(base.join("Lightstorm").join("language"))
}
