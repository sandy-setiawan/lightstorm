//! Panel explorer: menampilkan isi folder yang dibuka sebagai pohon.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::i18n::tr;

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
}

#[derive(Default)]
pub struct FileTree {
    pub root: Option<PathBuf>,
    /// Isi folder dibaca sekali saat pertama kali dibuka, lalu disimpan di sini.
    cache: HashMap<PathBuf, Vec<Entry>>,
}

impl FileTree {
    pub fn set_root(&mut self, root: PathBuf) {
        self.root = Some(root);
        self.cache.clear();
    }

    pub fn refresh(&mut self) {
        self.cache.clear();
    }

    /// Menggambar pohon. Mengembalikan path file yang diklik.
    pub fn ui(&mut self, ui: &mut egui::Ui, active: Option<&Path>) -> Option<PathBuf> {
        let mut clicked = None;
        let Some(root) = self.root.clone() else {
            ui.add_space(8.0);
            ui.label(tr("Belum ada folder yang dibuka.", "No folder opened yet."));
            return None;
        };
        egui::ScrollArea::both()
            .id_salt("file_tree")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let name = root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| root.display().to_string());
                egui::CollapsingHeader::new(egui::RichText::new(format!("🗀 {name}")).strong())
                    .id_salt(&root)
                    .default_open(true)
                    .show(ui, |ui| self.show_dir(ui, &root, active, &mut clicked));
            });
        clicked
    }

    fn entries(&mut self, dir: &Path) -> Vec<Entry> {
        self.cache
            .entry(dir.to_path_buf())
            .or_insert_with(|| read_dir_sorted(dir))
            .clone()
    }

    fn show_dir(
        &mut self,
        ui: &mut egui::Ui,
        dir: &Path,
        active: Option<&Path>,
        clicked: &mut Option<PathBuf>,
    ) {
        let entries = self.entries(dir);
        if entries.is_empty() {
            ui.weak(tr("(kosong)", "(empty)"));
        }
        for e in entries {
            if e.is_dir {
                egui::CollapsingHeader::new(format!("🗀 {}", e.name))
                    .id_salt(&e.path)
                    .default_open(false)
                    .show(ui, |ui| self.show_dir(ui, &e.path, active, clicked));
            } else {
                let selected = active == Some(e.path.as_path());
                let resp =
                    ui.selectable_label(selected, format!("{} {}", file_icon(&e.name), e.name));
                if resp.clicked() {
                    *clicked = Some(e.path.clone());
                }
                resp.on_hover_text(e.path.display().to_string());
            }
        }
    }
}

fn read_dir_sorted(dir: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = rd
        .filter_map(Result::ok)
        .map(|d| {
            let path = d.path();
            Entry {
                name: d.file_name().to_string_lossy().into_owned(),
                is_dir: path.is_dir(),
                path,
            }
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}

fn file_icon(name: &str) -> &'static str {
    match Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
    {
        "ipynb" => "📓",
        "md" | "txt" => "🖹",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "bmp" => "🖼",
        _ => "🗋",
    }
}
