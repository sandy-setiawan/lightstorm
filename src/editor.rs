//! Dokumen yang terbuka di tab dan widget editor kode.

use std::path::{Path, PathBuf};

use eframe::egui;
use egui_extras::syntax_highlighting::{CodeTheme, highlight};

use crate::i18n::tr;
use crate::notebook::Notebook;

pub enum Content {
    Text(String),
    Notebook(Notebook),
}

pub struct Document {
    pub path: Option<PathBuf>,
    pub content: Content,
    pub dirty: bool,
    pub untitled_index: usize,
    /// Posisi kursor (baris, kolom) untuk status bar.
    pub cursor: (usize, usize),
}

impl Document {
    pub fn new_untitled(index: usize) -> Self {
        Self {
            path: None,
            content: Content::Text(String::new()),
            dirty: false,
            untitled_index: index,
            cursor: (1, 1),
        }
    }

    /// Notebook Jupyter baru berisi satu sel kode kosong.
    pub fn new_notebook(index: usize) -> Self {
        Self {
            content: Content::Notebook(Notebook::new_empty()),
            ..Self::new_untitled(index)
        }
    }

    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| {
            format!(
                "{} {}: {e}",
                tr("Gagal membuka", "Failed to open"),
                path.display()
            )
        })?;
        let text = String::from_utf8(bytes).map_err(|_| {
            format!(
                "{} {}",
                path.display(),
                tr("bukan file teks (UTF-8).", "is not a text (UTF-8) file.")
            )
        })?;
        let content = if is_notebook(path) {
            if text.trim().is_empty() {
                // File .ipynb kosong (mis. baru dibuat) dibuka sebagai notebook kosong.
                Content::Notebook(Notebook::new_empty())
            } else {
                Content::Notebook(Notebook::parse(&text)?)
            }
        } else {
            Content::Text(text)
        };
        Ok(Self {
            path: Some(path.to_path_buf()),
            content,
            dirty: false,
            untitled_index: 0,
            cursor: (1, 1),
        })
    }

    pub fn title(&self) -> String {
        match &self.path {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string()),
            None => match self.content {
                Content::Notebook(_) => format!("Untitled-{}.ipynb", self.untitled_index),
                Content::Text(_) => format!("Untitled-{}", self.untitled_index),
            },
        }
    }

    pub fn extension(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.extension())
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }

    pub fn language_name(&self) -> &'static str {
        match self.content {
            Content::Notebook(_) => "Jupyter Notebook",
            Content::Text(_) => language_name(&self.extension()),
        }
    }

    /// Simpan ke `path` (kalau `None`, ke path dokumen saat ini).
    pub fn save_to(&mut self, path: PathBuf) -> Result<(), String> {
        // Teks biasa yang disimpan sebagai .ipynb diubah dulu menjadi notebook yang valid:
        // kalau isinya sudah JSON notebook dipakai apa adanya, kalau tidak, teksnya
        // dijadikan satu sel kode. Setelah itu dokumen tampil dalam bentuk sel.
        if is_notebook(&path) {
            if let Content::Text(t) = &self.content {
                let nb = if t.trim().is_empty() {
                    Notebook::new_empty()
                } else {
                    Notebook::parse(t).unwrap_or_else(|_| Notebook::from_code(t))
                };
                self.content = Content::Notebook(nb);
            }
        }
        let data = match &mut self.content {
            Content::Text(t) => t.clone(),
            Content::Notebook(nb) => nb.to_json()?,
        };
        std::fs::write(&path, data).map_err(|e| {
            format!(
                "{} {}: {e}",
                tr("Gagal menyimpan", "Failed to save"),
                path.display()
            )
        })?;
        self.path = Some(path);
        self.dirty = false;
        Ok(())
    }
}

pub fn is_notebook(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ipynb"))
}

pub fn language_name(ext: &str) -> &'static str {
    match ext {
        "rs" => "Rust",
        "py" | "pyw" => "Python",
        "js" | "mjs" | "jsx" => "JavaScript",
        "ts" | "tsx" => "TypeScript",
        "c" | "h" => "C",
        "cpp" | "hpp" | "cc" | "cxx" => "C++",
        "json" => "JSON",
        "toml" => "TOML",
        "yaml" | "yml" => "YAML",
        "sql" => "SQL",
        "sh" | "bash" => "Shell",
        "md" => "Markdown",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "go" => "Go",
        "java" => "Java",
        "ps1" => "PowerShell",
        "bat" | "cmd" => "Batch",
        "" => tr("Teks Biasa", "Plain Text"),
        _ => tr("Teks", "Text"),
    }
}

/// Editor kode dengan nomor baris dan syntax highlighting.
///
/// `wrap = false`: baris panjang tidak dipotong (perlu scroll horizontal), dengan nomor baris.
/// `wrap = true`: baris panjang dibungkus sesuai lebar, tanpa nomor baris (cocok untuk teks/markdown).
/// Mengembalikan (berubah?, posisi kursor baris/kolom kalau sedang fokus).
pub fn code_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    text: &mut String,
    lang: &str,
    fill_height: bool,
    wrap: bool,
) -> (bool, Option<(usize, usize)>) {
    let theme = CodeTheme::from_memory(ui.ctx(), ui.style());
    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
        let mut job = highlight(ui.ctx(), ui.style(), &theme, buf.as_str(), lang);
        job.wrap.max_width = if wrap { wrap_width } else { f32::INFINITY };
        ui.fonts_mut(|f| f.layout_job(job))
    };

    let font_id = egui::TextStyle::Monospace.resolve(ui.style());
    let row_height = ui.fonts_mut(|f| f.row_height(&font_id));
    let line_count = text.split('\n').count().max(1);
    let rows = if fill_height {
        ((ui.available_height() / row_height) as usize)
            .max(line_count)
            .max(1)
    } else {
        line_count
    };

    let mut changed = false;
    let mut cursor = None;
    ui.horizontal_top(|ui| {
        // Kolom nomor baris (tidak dipakai kalau teks dibungkus, karena tidak akan sejajar)
        if !wrap {
            let width = line_count.to_string().len().max(2);
            let numbers: String = (1..=line_count)
                .map(|n| format!("{n:>width$}"))
                .collect::<Vec<_>>()
                .join("\n");
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(numbers).font(font_id.clone()).weak());
            });
        }

        let output = egui::TextEdit::multiline(text)
            .id(id)
            .font(egui::TextStyle::Monospace)
            .code_editor()
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::symmetric(6, 2))
            .desired_rows(rows)
            .desired_width(f32::INFINITY)
            .lock_focus(true)
            .layouter(&mut layouter)
            .show(ui);
        changed = output.response.changed();
        if let Some(range) = output.cursor_range {
            if output.response.has_focus() {
                cursor = Some(line_col(output.galley.text(), range.primary.index.0));
            }
        }
    });
    (changed, cursor)
}

fn line_col(text: &str, char_index: usize) -> (usize, usize) {
    let mut line = 1;
    let mut col = 1;
    for c in text.chars().take(char_index) {
        if c == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}
