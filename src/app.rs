use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

use crate::editor::{Content, Document, code_editor};
use crate::file_tree::FileTree;
use crate::i18n::{self, Lang, tr};
use crate::terminal::Terminal;

pub struct LightstormApp {
    docs: Vec<Document>,
    active: usize,
    tree: FileTree,
    terminal: Terminal,
    show_terminal: bool,
    show_sidebar: bool,
    status: String,
    untitled_counter: usize,
    /// Tab yang menunggu konfirmasi ditutup (ada perubahan belum disimpan).
    pending_close: Option<usize>,
    confirm_exit: bool,
    force_exit: bool,
}

impl LightstormApp {
    pub fn new(cc: &eframe::CreationContext<'_>, arg: Option<PathBuf>) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        // Dibutuhkan untuk menampilkan gambar (mis. grafik matplotlib) di output notebook.
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let mut app = Self {
            docs: Vec::new(),
            active: 0,
            tree: FileTree::default(),
            terminal: Terminal::new(cwd, cc.egui_ctx.clone()),
            show_terminal: true,
            show_sidebar: true,
            status: tr("Siap", "Ready").into(),
            untitled_counter: 0,
            pending_close: None,
            confirm_exit: false,
            force_exit: false,
        };
        match arg {
            Some(p) if p.is_dir() => app.open_folder(&cc.egui_ctx, p),
            Some(p) => app.open_file(&p),
            None => {}
        }
        app
    }

    // ───────────────────────── File & folder ─────────────────────────

    fn new_file(&mut self) {
        self.untitled_counter += 1;
        self.docs
            .push(Document::new_untitled(self.untitled_counter));
        self.active = self.docs.len() - 1;
    }

    fn new_notebook(&mut self) {
        self.untitled_counter += 1;
        self.docs
            .push(Document::new_notebook(self.untitled_counter));
        self.active = self.docs.len() - 1;
    }

    fn open_file(&mut self, path: &Path) {
        if let Some(i) = self
            .docs
            .iter()
            .position(|d| d.path.as_deref() == Some(path))
        {
            self.active = i;
            return;
        }
        match Document::open(path) {
            Ok(doc) => {
                self.status = format!("{}: {}", tr("Dibuka", "Opened"), path.display());
                self.docs.push(doc);
                self.active = self.docs.len() - 1;
            }
            Err(e) => self.status = e,
        }
    }

    fn open_file_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter(tr("Semua file", "All files"), &["*"])
            .add_filter("Jupyter Notebook", &["ipynb"]);
        if let Some(root) = &self.tree.root {
            dialog = dialog.set_directory(root);
        }
        if let Some(paths) = dialog.pick_files() {
            for p in paths {
                self.open_file(&p);
            }
        }
    }

    fn open_folder(&mut self, ctx: &egui::Context, dir: PathBuf) {
        let dir = dir.canonicalize().map(strip_unc).unwrap_or(dir);
        self.terminal.set_cwd(&dir);
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!(
            "{} — Lightstorm",
            dir.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        )));
        self.status = format!(
            "{}: {}",
            tr("Folder dibuka", "Folder opened"),
            dir.display()
        );
        self.tree.set_root(dir);
        self.show_sidebar = true;
    }

    fn open_folder_dialog(&mut self, ctx: &egui::Context) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.open_folder(ctx, dir);
        }
    }

    /// Simpan dokumen `i`. Mengembalikan `true` kalau berhasil.
    fn save(&mut self, i: usize) -> bool {
        match self.docs.get(i).and_then(|d| d.path.clone()) {
            Some(path) => self.save_to(i, path),
            None => self.save_as(i),
        }
    }

    fn save_as(&mut self, i: usize) -> bool {
        let Some(doc) = self.docs.get(i) else {
            return false;
        };
        let mut dialog = rfd::FileDialog::new().set_file_name(doc.title());
        if matches!(doc.content, Content::Notebook(_)) {
            dialog = dialog.add_filter("Jupyter Notebook", &["ipynb"]);
        }
        if let Some(dir) = doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .or(self.tree.root.as_deref())
        {
            dialog = dialog.set_directory(dir);
        }
        match dialog.save_file() {
            Some(path) => self.save_to(i, path),
            None => false,
        }
    }

    fn save_to(&mut self, i: usize, path: PathBuf) -> bool {
        let shown = path.display().to_string();
        match self.docs[i].save_to(path) {
            Ok(()) => {
                self.status = format!("{}: {shown}", tr("Tersimpan", "Saved"));
                self.tree.refresh();
                true
            }
            Err(e) => {
                self.status = e;
                false
            }
        }
    }

    fn save_all(&mut self) -> bool {
        (0..self.docs.len()).all(|i| !self.docs[i].dirty || self.save(i))
    }

    fn request_close(&mut self, i: usize) {
        if self.docs.get(i).is_some_and(|d| d.dirty) {
            self.pending_close = Some(i);
        } else {
            self.close_tab(i);
        }
    }

    fn close_tab(&mut self, i: usize) {
        if i < self.docs.len() {
            self.docs.remove(i);
            if self.active >= self.docs.len() {
                self.active = self.docs.len().saturating_sub(1);
            } else if self.active > i {
                self.active -= 1;
            }
        }
    }

    // ───────────────────────── Terminal ─────────────────────────

    fn run_in_terminal(&mut self, command: String) {
        self.show_terminal = true;
        self.terminal.run_command(&command);
    }

    fn run_active_file(&mut self) {
        if self.docs.is_empty() {
            return;
        }
        if self.docs[self.active].dirty && !self.save(self.active) {
            return;
        }
        let doc = &self.docs[self.active];
        let Some(path) = doc.path.clone() else { return };
        match run_command_for(&path) {
            Some(cmd) => self.run_in_terminal(cmd),
            None => {
                self.status = format!(
                    "{} .{}",
                    tr("Tidak tahu cara menjalankan file", "Don't know how to run"),
                    doc.extension()
                );
            }
        }
    }

    // ───────────────────────── UI ─────────────────────────

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let sc = |m: Modifiers, k: Key| KeyboardShortcut::new(m, k);
        let ctrl = Modifiers::COMMAND;
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let pressed = |s: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&s));

        // Kombinasi dengan Shift dicek dulu supaya tidak tertangkap sebagai Ctrl+S / Ctrl+O.
        if pressed(sc(ctrl_shift, Key::S)) {
            if !self.docs.is_empty() {
                self.save_as(self.active);
            }
        } else if pressed(sc(ctrl, Key::S)) && !self.docs.is_empty() {
            self.save(self.active);
        }
        if pressed(sc(ctrl_shift, Key::O)) {
            self.open_folder_dialog(ctx);
        } else if pressed(sc(ctrl, Key::O)) {
            self.open_file_dialog();
        }
        if pressed(sc(ctrl_shift, Key::N)) {
            self.new_notebook();
        } else if pressed(sc(ctrl, Key::N)) {
            self.new_file();
        }
        if pressed(sc(ctrl, Key::W)) && !self.docs.is_empty() {
            self.request_close(self.active);
        }
        if pressed(sc(ctrl, Key::Backtick)) || pressed(sc(ctrl, Key::J)) {
            self.show_terminal = !self.show_terminal;
            if self.show_terminal {
                self.terminal.focus();
            }
        }
        if pressed(sc(ctrl, Key::B)) {
            self.show_sidebar = !self.show_sidebar;
        }
        if pressed(sc(Modifiers::NONE, Key::F5)) {
            self.run_active_file();
        }
        if pressed(sc(ctrl, Key::Tab)) && !self.docs.is_empty() {
            self.active = (self.active + 1) % self.docs.len();
        }
    }

    fn set_language(&mut self, lang: Lang) {
        i18n::set_lang(lang);
        self.status = tr("Bahasa: Indonesia", "Language: English").into();
    }

    fn language_menu(&mut self, ui: &mut egui::Ui) {
        let current = i18n::lang();
        for l in Lang::ALL {
            if ui.radio(current == l, l.name()).clicked() && current != l {
                self.set_language(l);
                ui.close();
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui
                    .add(
                        egui::Button::new(format!("🗋 {}", tr("File baru", "New file")))
                            .shortcut_text("Ctrl+N"),
                    )
                    .clicked()
                {
                    self.new_file();
                }
                if ui
                    .add(
                        egui::Button::new(format!(
                            "📓 {}",
                            tr("Notebook Jupyter baru", "New Jupyter Notebook")
                        ))
                        .shortcut_text("Ctrl+Shift+N"),
                    )
                    .clicked()
                {
                    self.new_notebook();
                }
                if ui
                    .add(
                        egui::Button::new(format!("🗁 {}", tr("Buka file…", "Open file…")))
                            .shortcut_text("Ctrl+O"),
                    )
                    .clicked()
                {
                    self.open_file_dialog();
                }
                if ui
                    .add(
                        egui::Button::new(format!("🗀 {}", tr("Buka folder…", "Open folder…")))
                            .shortcut_text("Ctrl+Shift+O"),
                    )
                    .clicked()
                {
                    self.open_folder_dialog(ui.ctx());
                }
                ui.separator();
                let has_doc = !self.docs.is_empty();
                if ui
                    .add_enabled(
                        has_doc,
                        egui::Button::new(format!("💾 {}", tr("Simpan", "Save")))
                            .shortcut_text("Ctrl+S"),
                    )
                    .clicked()
                {
                    self.save(self.active);
                }
                if ui
                    .add_enabled(
                        has_doc,
                        egui::Button::new(tr("Simpan sebagai…", "Save as…"))
                            .shortcut_text("Ctrl+Shift+S"),
                    )
                    .clicked()
                {
                    self.save_as(self.active);
                }
                if ui
                    .add_enabled(has_doc, egui::Button::new(tr("Simpan semua", "Save all")))
                    .clicked()
                {
                    self.save_all();
                }
                ui.separator();
                if ui
                    .add_enabled(
                        has_doc,
                        egui::Button::new(tr("Tutup tab", "Close tab")).shortcut_text("Ctrl+W"),
                    )
                    .clicked()
                {
                    self.request_close(self.active);
                }
                if ui.button(tr("Keluar", "Exit")).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button(tr("Tampilan", "View"), |ui| {
                ui.checkbox(
                    &mut self.show_sidebar,
                    tr("Explorer (Ctrl+B)", "Explorer (Ctrl+B)"),
                );
                ui.checkbox(
                    &mut self.show_terminal,
                    tr("Terminal (Ctrl+`)", "Terminal (Ctrl+`)"),
                );
                ui.separator();
                egui::widgets::global_theme_preference_buttons(ui);
                ui.separator();
                ui.menu_button(format!("🌐 {}", tr("Bahasa", "Language")), |ui| {
                    self.language_menu(ui)
                });
                ui.separator();
                ui.label(tr(
                    "Zoom: Ctrl + / Ctrl - / Ctrl 0",
                    "Zoom: Ctrl + / Ctrl - / Ctrl 0",
                ));
            });
            ui.menu_button(tr("Jalankan", "Run"), |ui| {
                if ui
                    .add(
                        egui::Button::new(format!(
                            "▶ {}",
                            tr("Jalankan file aktif", "Run active file")
                        ))
                        .shortcut_text("F5"),
                    )
                    .clicked()
                {
                    self.run_active_file();
                }
                if ui
                    .button(format!(
                        "⟳ {}",
                        tr("Mulai ulang terminal", "Restart terminal")
                    ))
                    .clicked()
                {
                    self.show_terminal = true;
                    self.terminal.start(ui.ctx());
                }
            });
            ui.menu_button(tr("Bantuan", "Help"), |ui| {
                ui.label(tr(
                    "Lightstorm — code editor ringan berbasis Rust + egui.",
                    "Lightstorm — a lightweight code editor built with Rust + egui.",
                ));
                ui.separator();
                let shortcuts = [
                    ("Ctrl+N", tr("File baru", "New file")),
                    (
                        "Ctrl+Shift+N",
                        tr("Notebook Jupyter baru", "New Jupyter Notebook"),
                    ),
                    ("Ctrl+O", tr("Buka file", "Open file")),
                    ("Ctrl+Shift+O", tr("Buka folder", "Open folder")),
                    ("Ctrl+S", tr("Simpan", "Save")),
                    ("Ctrl+W", tr("Tutup tab", "Close tab")),
                    ("Ctrl+Tab", tr("Tab berikutnya", "Next tab")),
                    (
                        "Ctrl+`",
                        tr("Tampilkan/sembunyikan terminal", "Toggle terminal"),
                    ),
                    (
                        "Ctrl+B",
                        tr("Tampilkan/sembunyikan explorer", "Toggle explorer"),
                    ),
                    (
                        "F5",
                        tr(
                            "Jalankan file aktif di terminal",
                            "Run active file in the terminal",
                        ),
                    ),
                ];
                egui::Grid::new("shortcut_help")
                    .num_columns(2)
                    .show(ui, |ui| {
                        for (key, desc) in shortcuts {
                            ui.monospace(key);
                            ui.label(desc);
                            ui.end_row();
                        }
                    });
            });

            // Pemilih bahasa di pojok kanan menu bar
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(
                    format!("🌐 {}", i18n::lang().code().to_uppercase()),
                    |ui| self.language_menu(ui),
                )
                .response
                .on_hover_text(tr("Bahasa / Language", "Language / Bahasa"));
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(&self.status);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(doc) = self.docs.get(self.active) {
                    ui.label(doc.language_name());
                    ui.separator();
                    ui.label("UTF-8");
                    if matches!(doc.content, Content::Text(_)) {
                        ui.separator();
                        ui.label(format!("Ln {}, Col {}", doc.cursor.0, doc.cursor.1));
                    }
                }
            });
        });
    }

    fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let mut close = None;
        egui::ScrollArea::horizontal()
            .id_salt("tabs")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, doc) in self.docs.iter().enumerate() {
                        let title = if doc.dirty {
                            format!("• {}", doc.title())
                        } else {
                            doc.title()
                        };
                        let resp = ui.selectable_label(i == self.active, title);
                        if resp.clicked() {
                            self.active = i;
                        }
                        if resp.middle_clicked() {
                            close = Some(i);
                        }
                        if let Some(p) = &doc.path {
                            resp.on_hover_text(p.display().to_string());
                        }
                        if ui
                            .small_button("×")
                            .on_hover_text(tr("Tutup", "Close"))
                            .clicked()
                        {
                            close = Some(i);
                        }
                        ui.separator();
                    }
                });
            });
        if let Some(i) = close {
            self.request_close(i);
        }
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            ui.heading(egui::RichText::new("⚡ Lightstorm").size(32.0));
            ui.label(tr(
                "Code editor yang sederhana dan ringan",
                "A simple, lightweight code editor",
            ));
            ui.add_space(16.0);
            if ui
                .button(format!("🗋  {}  (Ctrl+N)", tr("File baru", "New file")))
                .clicked()
            {
                self.new_file();
            }
            if ui
                .button(format!(
                    "📓  {}  (Ctrl+Shift+N)",
                    tr("Notebook Jupyter baru", "New Jupyter Notebook")
                ))
                .clicked()
            {
                self.new_notebook();
            }
            if ui
                .button(format!("🗁  {}  (Ctrl+O)", tr("Buka file", "Open file")))
                .clicked()
            {
                self.open_file_dialog();
            }
            if ui
                .button(format!(
                    "🗀  {}  (Ctrl+Shift+O)",
                    tr("Buka folder", "Open folder")
                ))
                .clicked()
            {
                self.open_folder_dialog(ui.ctx());
            }
        });
    }

    fn editor_area(&mut self, ui: &mut egui::Ui) {
        if self.docs.is_empty() {
            self.welcome(ui);
            return;
        }
        self.tab_bar(ui);
        ui.separator();

        let idx = self.active;
        let work_dir = self.docs[idx]
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .or_else(|| self.tree.root.clone())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let doc = &mut self.docs[idx];
        let lang = doc.extension();
        match &mut doc.content {
            Content::Text(text) => {
                egui::ScrollArea::both()
                    .id_salt(("editor_scroll", idx))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let id = egui::Id::unique(("editor", doc.path.clone(), doc.untitled_index));
                        let (changed, cursor) = code_editor(ui, id, text, &lang, true, false);
                        doc.dirty |= changed;
                        if let Some(c) = cursor {
                            doc.cursor = c;
                        }
                    });
            }
            Content::Notebook(nb) => {
                doc.dirty |= nb.ui(ui, &work_dir);
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(i) = self.pending_close {
            let title = self.docs.get(i).map(|d| d.title()).unwrap_or_default();
            egui::Modal::new(egui::Id::unique("confirm_close")).show(ctx, |ui| {
                ui.heading(tr("Simpan perubahan?", "Save changes?"));
                ui.label(format!(
                    "\"{title}\" {}",
                    tr(
                        "memiliki perubahan yang belum disimpan.",
                        "has unsaved changes."
                    )
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(tr("Simpan", "Save")).clicked() {
                        self.pending_close = None;
                        if self.save(i) {
                            self.close_tab(i);
                        }
                    }
                    if ui.button(tr("Jangan simpan", "Don't save")).clicked() {
                        self.pending_close = None;
                        self.close_tab(i);
                    }
                    if ui.button(tr("Batal", "Cancel")).clicked() {
                        self.pending_close = None;
                    }
                });
            });
        }

        if self.confirm_exit {
            let dirty: Vec<String> = self
                .docs
                .iter()
                .filter(|d| d.dirty)
                .map(|d| d.title())
                .collect();
            egui::Modal::new(egui::Id::unique("confirm_exit")).show(ctx, |ui| {
                ui.heading(tr("Keluar dari Lightstorm?", "Exit Lightstorm?"));
                ui.label(tr(
                    "File berikut belum disimpan:",
                    "These files have unsaved changes:",
                ));
                for t in &dirty {
                    ui.label(format!("  • {t}"));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(tr("Simpan semua & keluar", "Save all & exit"))
                        .clicked()
                    {
                        self.confirm_exit = false;
                        if self.save_all() {
                            self.force_exit = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    if ui
                        .button(tr("Keluar tanpa menyimpan", "Exit without saving"))
                        .clicked()
                    {
                        self.confirm_exit = false;
                        self.force_exit = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if ui.button(tr("Batal", "Cancel")).clicked() {
                        self.confirm_exit = false;
                    }
                });
            });
        }
    }
}

impl eframe::App for LightstormApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Cegah keluar kalau masih ada file yang belum disimpan.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.force_exit
            && self.docs.iter().any(|d| d.dirty)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_exit = true;
        }

        // File yang di-drag & drop ke jendela
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for p in dropped {
            if p.is_dir() {
                self.open_folder(&ctx, p);
            } else {
                self.open_file(&p);
            }
        }

        self.handle_shortcuts(&ctx);

        // Kernel notebook di tab lain tetap diproses (output masuk, antrean sel berjalan).
        for doc in &mut self.docs {
            if let Content::Notebook(nb) = &mut doc.content {
                doc.dirty |= nb.poll_kernel();
            }
        }

        egui::Panel::top("menu_bar").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("status_bar").show(ui, |ui| self.status_bar(ui));

        if self.show_terminal {
            egui::Panel::bottom("terminal")
                .resizable(true)
                .default_size(220.0)
                .min_size(80.0)
                .show(ui, |ui| self.terminal.ui(ui));
        }

        if self.show_sidebar {
            egui::Panel::left("explorer")
                .resizable(true)
                .default_size(240.0)
                .min_size(120.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("EXPLORER");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button(egui::RichText::new("⟳").size(16.0))
                                .on_hover_text(tr("Muat ulang", "Refresh"))
                                .clicked()
                            {
                                self.tree.refresh();
                            }
                            if ui
                                .button(egui::RichText::new("🗁").size(16.0))
                                .on_hover_text(tr("Buka folder", "Open folder"))
                                .clicked()
                            {
                                self.open_folder_dialog(ui.ctx());
                            }
                        });
                    });
                    ui.separator();
                    let active = self.docs.get(self.active).and_then(|d| d.path.clone());
                    if let Some(path) = self.tree.ui(ui, active.as_deref()) {
                        self.open_file(&path);
                    }
                });
        }

        egui::CentralPanel::default().show(ui, |ui| self.editor_area(ui));

        self.dialogs(&ctx);
    }
}

/// Perintah terminal untuk menjalankan file berdasarkan ekstensinya.
fn run_command_for(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    let p = path.display();
    Some(match ext.as_str() {
        "py" | "pyw" => format!("python \"{p}\""),
        "js" | "mjs" => format!("node \"{p}\""),
        "ts" => format!("npx tsx \"{p}\""),
        "go" => format!("go run \"{p}\""),
        "rs" => match path.ancestors().find(|a| a.join("Cargo.toml").is_file()) {
            Some(dir) => format!(
                "cargo run --manifest-path \"{}\"",
                dir.join("Cargo.toml").display()
            ),
            None => format!("rustc \"{p}\""),
        },
        "ps1" => format!("powershell -NoProfile -ExecutionPolicy Bypass -File \"{p}\""),
        "bat" | "cmd" => format!("cmd /c \"{p}\""),
        "sh" => format!("sh \"{p}\""),
        _ => return None,
    })
}

/// `canonicalize` di Windows menghasilkan path `\\?\C:\...`; buang prefiks itu.
fn strip_unc(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => p,
    }
}
