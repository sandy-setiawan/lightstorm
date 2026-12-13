//! Membaca, menampilkan, mengedit, menjalankan, dan menyimpan Jupyter Notebook (.ipynb).
//!
//! JSON asli notebook disimpan apa adanya, jadi metadata, output, dan field lain yang
//! tidak diedit di sini tetap utuh saat disimpan kembali.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use eframe::egui::{self, Key, Modifiers};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use serde_json::{Map, Value, json};

use crate::editor::code_editor;
use crate::i18n::tr;
use crate::kernel::{Kernel, Update, stream};
use crate::terminal::clean_terminal_text;

/// Batas panjang teks output yang ditampilkan per bagian (output lengkap tetap disimpan).
const MAX_SHOWN_TEXT: usize = 100_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Code,
    Markdown,
    Raw,
}

impl CellKind {
    fn from_str(s: &str) -> Self {
        match s {
            "code" => Self::Code,
            "markdown" => Self::Markdown,
            _ => Self::Raw,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Markdown => "markdown",
            Self::Raw => "raw",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Code => tr("Kode", "Code"),
            Self::Markdown => "Markdown",
            Self::Raw => "Raw",
        }
    }
}

/// Output yang sudah siap digambar.
enum Rendered {
    Text { text: String, kind: TextKind },
    Image { uri: String, bytes: Arc<[u8]> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextKind {
    Normal,
    Stderr,
    Error,
}

pub struct Cell {
    pub kind: CellKind,
    pub source: String,
    /// Objek sel asli dari file (untuk metadata, outputs, dll.)
    raw: Map<String, Value>,
    /// Hasil render tiap output, sejajar dengan `raw["outputs"]`.
    rendered: Vec<Vec<Rendered>>,
    /// Sel markdown sedang diedit (kalau tidak, markdown-nya ditampilkan ter-render).
    editing: bool,
    uid: u64,
}

impl Cell {
    fn new(kind: CellKind, uid: u64, with_id: bool) -> Self {
        let mut raw = Map::new();
        raw.insert("metadata".into(), json!({}));
        if with_id {
            raw.insert(
                "id".into(),
                Value::String(format!("{uid:08x}{:08x}", nanos())),
            );
        }
        Self {
            kind,
            source: String::new(),
            raw,
            rendered: Vec::new(),
            editing: kind == CellKind::Markdown,
            uid,
        }
    }

    fn execution_count(&self) -> Option<i64> {
        self.raw.get("execution_count").and_then(Value::as_i64)
    }

    fn has_outputs(&self) -> bool {
        !self.rendered.is_empty()
    }

    /// Hapus output; mengembalikan URI gambar yang perlu dilepas dari cache egui.
    fn clear_outputs(&mut self) -> Vec<String> {
        self.raw.insert("outputs".into(), json!([]));
        self.raw.insert("execution_count".into(), Value::Null);
        let uris = self
            .rendered
            .drain(..)
            .flatten()
            .filter_map(|r| match r {
                Rendered::Image { uri, .. } => Some(uri),
                Rendered::Text { .. } => None,
            })
            .collect();
        uris
    }

    /// Tambahkan output dari kernel. Stream berurutan dengan nama sama digabung (seperti Jupyter).
    fn push_output(&mut self, out: Value) {
        let outputs = self
            .raw
            .entry("outputs")
            .or_insert_with(|| json!([]))
            .as_array_mut();
        let Some(outputs) = outputs else { return };

        if out["output_type"] == "stream" {
            if let Some(last) = outputs.last_mut() {
                if last["output_type"] == "stream" && last["name"] == out["name"] {
                    let text = multiline(last.get("text")) + &multiline(out.get("text"));
                    last["text"] = Value::String(text);
                    let rendered = render_output(last);
                    if let Some(r) = self.rendered.last_mut() {
                        *r = rendered;
                    }
                    return;
                }
            }
        }
        self.rendered.push(render_output(&out));
        outputs.push(out);
    }
}

pub struct Notebook {
    root: Value,
    pub cells: Vec<Cell>,
    pub language: String,
    next_uid: u64,
    kernel: Option<Kernel>,
    md_cache: CommonMarkCache,
    /// Editor sel yang perlu diberi fokus pada frame berikutnya.
    focus_request: Option<u64>,
}

impl Notebook {
    fn with_root(root: Value, cells: Vec<Cell>, language: String, next_uid: u64) -> Self {
        Self {
            root,
            cells,
            language,
            next_uid,
            kernel: None,
            md_cache: CommonMarkCache::default(),
            focus_request: None,
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let root: Value = serde_json::from_str(text)
            .map_err(|e| format!("{}: {e}", tr("Notebook tidak valid", "Invalid notebook")))?;
        let cells_json = root.get("cells").and_then(Value::as_array).ok_or(tr(
            "Notebook tidak valid: field \"cells\" tidak ditemukan",
            "Invalid notebook: \"cells\" field not found",
        ))?;

        let mut next_uid = 0;
        let cells = cells_json
            .iter()
            .filter_map(|c| c.as_object())
            .map(|obj| {
                next_uid += 1;
                Cell {
                    kind: CellKind::from_str(
                        obj.get("cell_type")
                            .and_then(Value::as_str)
                            .unwrap_or("raw"),
                    ),
                    source: multiline(obj.get("source")),
                    rendered: obj
                        .get("outputs")
                        .and_then(Value::as_array)
                        .map(|o| o.iter().map(render_output).collect())
                        .unwrap_or_default(),
                    raw: obj.clone(),
                    editing: false,
                    uid: next_uid,
                }
            })
            .collect();

        let meta = &root["metadata"];
        let language = meta["kernelspec"]["language"]
            .as_str()
            .or(meta["language_info"]["name"].as_str())
            .unwrap_or("python")
            .to_lowercase();

        Ok(Self::with_root(root, cells, language, next_uid))
    }

    /// Notebook baru (nbformat 4.5, kernel Python 3) dengan satu sel kode kosong.
    pub fn new_empty() -> Self {
        Self::from_code("")
    }

    /// Notebook baru dengan satu sel kode berisi `code`.
    pub fn from_code(code: &str) -> Self {
        let root = json!({
            "cells": [],
            "metadata": {
                "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
                "language_info": {"name": "python"}
            },
            "nbformat": 4,
            "nbformat_minor": 5
        });
        let mut nb = Self::with_root(root, Vec::new(), "python".into(), 0);
        let mut cell = nb.new_cell(CellKind::Code);
        cell.source = code.to_string();
        nb.cells.push(cell);
        nb
    }

    fn needs_cell_ids(&self) -> bool {
        let major = self.root["nbformat"].as_i64().unwrap_or(4);
        let minor = self.root["nbformat_minor"].as_i64().unwrap_or(0);
        major > 4 || (major == 4 && minor >= 5)
    }

    pub fn to_json(&self) -> Result<String, String> {
        let mut root = self.root.clone();
        let cells: Vec<Value> = self
            .cells
            .iter()
            .map(|cell| {
                let mut obj = cell.raw.clone();
                obj.insert("cell_type".into(), Value::String(cell.kind.as_str().into()));
                obj.insert("source".into(), split_source(&cell.source));
                obj.entry("metadata").or_insert_with(|| json!({}));
                if cell.kind == CellKind::Code {
                    let outputs = obj.entry("outputs").or_insert_with(|| json!([]));
                    normalize_outputs(outputs);
                    obj.entry("execution_count").or_insert(Value::Null);
                } else {
                    obj.remove("outputs");
                    obj.remove("execution_count");
                }
                Value::Object(obj)
            })
            .collect();
        root["cells"] = Value::Array(cells);

        // Format seperti Jupyter: indentasi 1 spasi + newline di akhir.
        let mut buf = Vec::new();
        let fmt = serde_json::ser::PrettyFormatter::with_indent(b" ");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
        serde::Serialize::serialize(&root, &mut ser).map_err(|e| e.to_string())?;
        buf.push(b'\n');
        String::from_utf8(buf).map_err(|e| e.to_string())
    }

    fn new_cell(&mut self, kind: CellKind) -> Cell {
        self.next_uid += 1;
        Cell::new(kind, self.next_uid, self.needs_cell_ids())
    }

    // ───────────────────────── Kernel ─────────────────────────

    /// Ambil output terbaru dari kernel. Mengembalikan `true` kalau ada perubahan.
    pub fn poll_kernel(&mut self) -> bool {
        let Some(kernel) = self.kernel.as_mut() else {
            return false;
        };
        let updates = kernel.poll();
        let changed = !updates.is_empty();
        for u in updates {
            match u {
                Update::Output(uid, out) => {
                    if let Some(c) = self.cells.iter_mut().find(|c| c.uid == uid) {
                        c.push_output(out);
                    }
                }
                Update::Finished(uid, count) => {
                    if let Some(c) = self.cells.iter_mut().find(|c| c.uid == uid) {
                        c.raw.insert(
                            "execution_count".into(),
                            count.map(Value::from).unwrap_or(Value::Null),
                        );
                    }
                }
            }
        }
        changed
    }

    fn is_pending(&self, uid: u64) -> bool {
        self.kernel.as_ref().is_some_and(|k| k.is_pending(uid))
    }

    /// Jalankan sel ke-`i`. Sel markdown cukup ditampilkan ter-render.
    fn run_cell(&mut self, i: usize, ctx: &egui::Context, dir: &Path) {
        let Some(cell) = self.cells.get(i) else {
            return;
        };
        match cell.kind {
            CellKind::Markdown => {
                self.cells[i].editing = false;
                return;
            }
            CellKind::Raw => return,
            CellKind::Code => {}
        }
        if self.is_pending(cell.uid) {
            return;
        }
        if !self.kernel.as_ref().is_some_and(Kernel::is_alive) {
            match Kernel::start(dir, ctx) {
                Ok(k) => self.kernel = Some(k),
                Err(e) => {
                    let cell = &mut self.cells[i];
                    forget_images(ctx, cell.clear_outputs());
                    cell.push_output(stream("stderr", &e));
                    return;
                }
            }
        }
        let cell = &mut self.cells[i];
        forget_images(ctx, cell.clear_outputs());
        if let Some(k) = self.kernel.as_mut() {
            k.execute(cell.uid, cell.source.clone());
        }
        ctx.request_repaint();
    }

    fn kernel_status(&self, ui: &mut egui::Ui) {
        let (color, text) = match &self.kernel {
            None => (
                ui.visuals().weak_text_color(),
                tr("belum berjalan", "not started"),
            ),
            Some(k) if !k.is_alive() => (ui.visuals().error_fg_color, tr("berhenti", "stopped")),
            Some(k) if k.is_busy() => (ui.visuals().warn_fg_color, tr("sibuk", "busy")),
            Some(_) => (egui::Color32::from_rgb(80, 200, 120), tr("siap", "idle")),
        };
        ui.label(egui::RichText::new("⏺").color(color));
        ui.label(format!(
            "{} {}: {}",
            self.language,
            tr("kernel", "kernel"),
            text
        ));
    }

    // ───────────────────────── UI ─────────────────────────

    /// Menggambar notebook. `dir` adalah folder kerja kernel (folder file notebook).
    /// Mengembalikan `true` kalau isi notebook berubah.
    pub fn ui(&mut self, ui: &mut egui::Ui, dir: &Path) -> bool {
        let ctx = ui.ctx().clone();
        let mut changed = self.poll_kernel();

        // Operasi dikumpulkan dulu lalu diterapkan setelah semua sel digambar.
        enum Op {
            Delete(usize),
            MoveUp(usize),
            MoveDown(usize),
            Insert(usize, CellKind),
        }
        let mut op = None;
        let mut to_run: Vec<usize> = Vec::new();
        let mut run_all = false;

        ui.horizontal_wrapped(|ui| {
            self.kernel_status(ui);
            ui.separator();
            if ui
                .button(format!("⏩ {}", tr("Jalankan semua", "Run all")))
                .on_hover_text(tr(
                    "Jalankan semua sel dari atas",
                    "Run every cell from the top",
                ))
                .clicked()
            {
                run_all = true;
            }
            let busy = self.kernel.as_ref().is_some_and(Kernel::is_busy);
            if ui
                .add_enabled(
                    busy,
                    egui::Button::new(format!("⏹ {}", tr("Hentikan", "Stop"))),
                )
                .on_hover_text(tr(
                    "Hentikan eksekusi (kernel dimatikan, variabel akan hilang)",
                    "Stop execution (the kernel is shut down and variables are lost)",
                ))
                .clicked()
            {
                self.kernel = None;
            }
            if ui
                .add_enabled(
                    self.kernel.is_some(),
                    egui::Button::new(format!("⟳ {}", tr("Restart kernel", "Restart kernel"))),
                )
                .on_hover_text(tr(
                    "Mulai ulang kernel (semua variabel dihapus)",
                    "Restart the kernel (clears all variables)",
                ))
                .clicked()
            {
                self.kernel = None;
                match Kernel::start(dir, &ctx) {
                    Ok(k) => self.kernel = Some(k),
                    Err(e) => log_error(&e),
                }
            }
            ui.separator();
            if ui.button(format!("+ {}", tr("Kode", "Code"))).clicked() {
                op = Some(Op::Insert(self.cells.len(), CellKind::Code));
            }
            if ui.button("+ Markdown").clicked() {
                op = Some(Op::Insert(self.cells.len(), CellKind::Markdown));
            }
            if ui
                .button(format!(
                    "🗑 {}",
                    tr("Hapus semua output", "Clear all outputs")
                ))
                .clicked()
            {
                for c in &mut self.cells {
                    if c.kind == CellKind::Code {
                        forget_images(&ctx, c.clear_outputs());
                    }
                }
                changed = true;
            }
        });
        ui.separator();

        let lang = self.language.clone();
        let n = self.cells.len();
        let pending: Vec<bool> = self.cells.iter().map(|c| self.is_pending(c.uid)).collect();
        let uids: Vec<u64> = self.cells.iter().map(|c| c.uid).collect();
        let Notebook {
            cells,
            md_cache,
            focus_request,
            ..
        } = self;

        egui::ScrollArea::vertical()
            .id_salt("notebook_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, cell) in cells.iter_mut().enumerate() {
                    let editor_id = egui::Id::unique(("cell_editor", cell.uid));

                    // Shift+Enter: jalankan lalu pindah ke sel berikutnya. Ctrl+Enter: jalankan saja.
                    if ui.memory(|m| m.has_focus(editor_id)) {
                        let shift_enter = ui.input_mut(|inp| inp.consume_key(Modifiers::SHIFT, Key::Enter));
                        let ctrl_enter = ui.input_mut(|inp| inp.consume_key(Modifiers::COMMAND, Key::Enter));
                        if shift_enter || ctrl_enter {
                            to_run.push(i);
                            if shift_enter {
                                ui.memory_mut(|m| m.surrender_focus(editor_id));
                                if i + 1 < n {
                                    *focus_request = Some(uids[i + 1]);
                                } else {
                                    op = Some(Op::Insert(i + 1, CellKind::Code));
                                }
                            }
                        }
                    }
                    if *focus_request == Some(cell.uid) {
                        *focus_request = None;
                        ui.memory_mut(|m| m.request_focus(editor_id));
                    }

                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let label = match (cell.kind, pending[i], cell.execution_count()) {
                                (CellKind::Code, true, _) => "[*]".to_string(),
                                (CellKind::Code, false, Some(c)) => format!("[{c}]"),
                                (CellKind::Code, false, None) => "[ ]".to_string(),
                                _ => "   ".to_string(),
                            };
                            ui.monospace(label);
                            let mut kind = cell.kind;
                            egui::ComboBox::from_id_salt(("cell_kind", cell.uid))
                                .selected_text(kind.label())
                                .width(90.0)
                                .show_ui(ui, |ui| {
                                    for k in [CellKind::Code, CellKind::Markdown, CellKind::Raw] {
                                        ui.selectable_value(&mut kind, k, k.label());
                                    }
                                });
                            if kind != cell.kind {
                                cell.kind = kind;
                                cell.editing = kind == CellKind::Markdown;
                                changed = true;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("✖").on_hover_text(tr("Hapus sel", "Delete cell")).clicked() {
                                    op = Some(Op::Delete(i));
                                }
                                if ui
                                    .add_enabled(i + 1 < n, egui::Button::new("⏷").small())
                                    .on_hover_text(tr("Pindah ke bawah", "Move down"))
                                    .clicked()
                                {
                                    op = Some(Op::MoveDown(i));
                                }
                                if ui
                                    .add_enabled(i > 0, egui::Button::new("⏶").small())
                                    .on_hover_text(tr("Pindah ke atas", "Move up"))
                                    .clicked()
                                {
                                    op = Some(Op::MoveUp(i));
                                }
                                ui.menu_button("+", |ui| {
                                    if ui.button(tr("Sel kode di bawah", "Code cell below")).clicked() {
                                        op = Some(Op::Insert(i + 1, CellKind::Code));
                                    }
                                    if ui.button(tr("Sel markdown di bawah", "Markdown cell below")).clicked() {
                                        op = Some(Op::Insert(i + 1, CellKind::Markdown));
                                    }
                                });
                                match cell.kind {
                                    CellKind::Code => {
                                        if cell.has_outputs()
                                            && ui
                                                .small_button("🗑")
                                                .on_hover_text(tr("Hapus output sel", "Clear cell output"))
                                                .clicked()
                                        {
                                            forget_images(ui.ctx(), cell.clear_outputs());
                                            changed = true;
                                        }
                                        if ui
                                            .small_button("▶")
                                            .on_hover_text(tr(
                                                "Jalankan sel (Shift+Enter / Ctrl+Enter)",
                                                "Run cell (Shift+Enter / Ctrl+Enter)",
                                            ))
                                            .clicked()
                                        {
                                            to_run.push(i);
                                        }
                                    }
                                    CellKind::Markdown if cell.editing => {
                                        if ui
                                            .small_button("✔")
                                            .on_hover_text(tr(
                                                "Tampilkan hasil markdown (Shift+Enter)",
                                                "Render markdown (Shift+Enter)",
                                            ))
                                            .clicked()
                                        {
                                            cell.editing = false;
                                        }
                                    }
                                    CellKind::Markdown => {
                                        if ui
                                            .small_button("✏")
                                            .on_hover_text(tr("Edit markdown (klik dua kali)", "Edit markdown (double-click)"))
                                            .clicked()
                                        {
                                            cell.editing = true;
                                            *focus_request = Some(cell.uid);
                                        }
                                    }
                                    CellKind::Raw => {}
                                }
                            });
                        });

                        match cell.kind {
                            CellKind::Markdown if !cell.editing => {
                                let resp = ui
                                    .scope(|ui| {
                                        ui.set_width(ui.available_width());
                                        if cell.source.trim().is_empty() {
                                            ui.weak(tr(
                                                "Sel markdown kosong — klik dua kali untuk mengedit",
                                                "Empty markdown cell — double-click to edit",
                                            ));
                                        } else {
                                            CommonMarkViewer::new().show(ui, md_cache, &cell.source);
                                        }
                                    })
                                    .response
                                    .interact(egui::Sense::click());
                                if resp.double_clicked() {
                                    cell.editing = true;
                                    *focus_request = Some(cell.uid);
                                }
                            }
                            CellKind::Code => {
                                // Kode tidak dibungkus; baris panjang digeser dengan scroll horizontal
                                // di dalam sel, jadi sel tidak melebar melewati layar.
                                let c = egui::ScrollArea::horizontal()
                                    .id_salt(("cell_hscroll", cell.uid))
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| code_editor(ui, editor_id, &mut cell.source, &lang, false, false).0)
                                    .inner;
                                changed |= c;
                            }
                            _ => {
                                let c = code_editor(ui, editor_id, &mut cell.source, "", false, true).0;
                                changed |= c;
                            }
                        }

                        if cell.kind == CellKind::Code && cell.has_outputs() {
                            ui.separator();
                            show_outputs(ui, cell);
                        }
                    });
                    ui.add_space(4.0);
                }
                if cells.is_empty() {
                    ui.weak(tr(
                        "Notebook kosong. Tambahkan sel dengan tombol di atas.",
                        "The notebook is empty. Add a cell with the buttons above.",
                    ));
                }
            });

        if run_all {
            to_run = (0..self.cells.len()).collect();
        }
        for i in to_run {
            self.run_cell(i, &ctx, dir);
        }

        if let Some(op) = op {
            changed = true;
            match op {
                Op::Delete(i) => {
                    let mut cell = self.cells.remove(i);
                    forget_images(&ctx, cell.clear_outputs());
                }
                Op::MoveUp(i) => self.cells.swap(i, i - 1),
                Op::MoveDown(i) => self.cells.swap(i, i + 1),
                Op::Insert(i, kind) => {
                    let cell = self.new_cell(kind);
                    self.focus_request = Some(cell.uid);
                    self.cells.insert(i, cell);
                }
            }
        }
        changed
    }
}

fn show_outputs(ui: &mut egui::Ui, cell: &Cell) {
    egui::ScrollArea::vertical()
        .id_salt(("cell_output", cell.uid))
        .max_height(600.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for r in cell.rendered.iter().flatten() {
                match r {
                    Rendered::Text { text, kind } => {
                        let mut rt = egui::RichText::new(text).monospace();
                        match kind {
                            TextKind::Normal => {}
                            TextKind::Stderr => rt = rt.color(ui.visuals().warn_fg_color),
                            TextKind::Error => rt = rt.color(ui.visuals().error_fg_color),
                        }
                        ui.add(egui::Label::new(rt).selectable(true).wrap());
                    }
                    Rendered::Image { uri, bytes } => {
                        ui.add(
                            egui::Image::from_bytes(uri.clone(), bytes.clone())
                                .fit_to_original_size(1.0)
                                .max_width(ui.available_width()),
                        );
                    }
                }
            }
        });
}

fn forget_images(ctx: &egui::Context, uris: Vec<String>) {
    for uri in uris {
        ctx.forget_image(&uri);
    }
}

fn log_error(e: &str) {
    eprintln!("{e}");
}

/// Field `source`/`text` di ipynb bisa berupa string atau array string.
fn multiline(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

fn split_source(s: &str) -> Value {
    Value::Array(
        s.split_inclusive('\n')
            .map(|l| Value::String(l.into()))
            .collect(),
    )
}

/// Simpan teks stream sebagai array baris, seperti yang ditulis Jupyter.
fn normalize_outputs(outputs: &mut Value) {
    let Some(arr) = outputs.as_array_mut() else {
        return;
    };
    for o in arr {
        if o["output_type"] == "stream" {
            if let Some(Value::String(s)) = o.get("text") {
                let lines = split_source(s);
                o["text"] = lines;
            }
        }
    }
}

static IMAGE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn decode_image(v: &Value, ext: &str) -> Option<Rendered> {
    let b64: String = multiline(Some(v))
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let id = IMAGE_COUNTER.fetch_add(1, Ordering::Relaxed);
    Some(Rendered::Image {
        uri: format!("bytes://lightstorm-output-{id}.{ext}"),
        bytes: bytes.into(),
    })
}

fn text(text: String, kind: TextKind) -> Rendered {
    let text = text.trim_end_matches('\n').to_string();
    let text = if text.len() > MAX_SHOWN_TEXT {
        let mut cut = text.len() - MAX_SHOWN_TEXT;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        format!("…\n{}", &text[cut..])
    } else {
        text
    };
    Rendered::Text { text, kind }
}

/// Teks stream: terapkan `\r` (menimpa baris, mis. progress bar) dan backspace, lalu buang kode ANSI.
fn process_stream(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let seg = line.rsplit('\r').find(|p| !p.is_empty()).unwrap_or("");
        let mut buf = String::with_capacity(seg.len());
        for c in seg.chars() {
            if c == '\u{8}' {
                buf.pop();
            } else {
                buf.push(c);
            }
        }
        out.push_str(&buf);
    }
    clean_terminal_text(&out)
}

fn render_output(o: &Value) -> Vec<Rendered> {
    match o["output_type"].as_str().unwrap_or("") {
        "stream" => {
            let kind = if o["name"] == "stderr" {
                TextKind::Stderr
            } else {
                TextKind::Normal
            };
            vec![text(process_stream(&multiline(o.get("text"))), kind)]
        }
        "execute_result" | "display_data" => {
            let data = &o["data"];
            if let Some(img) = data.get("image/png").and_then(|v| decode_image(v, "png")) {
                vec![img]
            } else if let Some(img) = data.get("image/jpeg").and_then(|v| decode_image(v, "jpg")) {
                vec![img]
            } else if let Some(t) = data.get("text/plain") {
                vec![text(
                    clean_terminal_text(&multiline(Some(t))),
                    TextKind::Normal,
                )]
            } else if data.get("text/html").is_some() {
                vec![text(
                    tr(
                        "[output HTML — tidak ditampilkan]",
                        "[HTML output — not shown]",
                    )
                    .into(),
                    TextKind::Normal,
                )]
            } else {
                vec![text("[output]".into(), TextKind::Normal)]
            }
        }
        "error" => {
            let tb = o["traceback"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            let t = if tb.is_empty() {
                format!(
                    "{}: {}",
                    o["ename"].as_str().unwrap_or("Error"),
                    o["evalue"].as_str().unwrap_or("")
                )
            } else {
                tb
            };
            vec![text(clean_terminal_text(&t), TextKind::Error)]
        }
        _ => Vec::new(),
    }
}

fn nanos() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"{
 "cells": [
  {"cell_type": "markdown", "id": "a1", "metadata": {}, "source": ["# Judul\n", "teks"]},
  {"cell_type": "code", "execution_count": 3, "id": "b2", "metadata": {"tags": ["x"]},
   "outputs": [{"output_type": "stream", "name": "stdout", "text": ["halo\n"]}],
   "source": "print('halo')"}
 ],
 "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"}},
 "nbformat": 4,
 "nbformat_minor": 5
}"##;

    fn texts(cell: &Cell) -> Vec<String> {
        cell.rendered
            .iter()
            .flatten()
            .filter_map(|r| match r {
                Rendered::Text { text, .. } => Some(text.clone()),
                Rendered::Image { .. } => None,
            })
            .collect()
    }

    #[test]
    fn parse_and_roundtrip() {
        let mut nb = Notebook::parse(SAMPLE).unwrap();
        assert_eq!(nb.language, "python");
        assert_eq!(nb.cells.len(), 2);
        assert_eq!(nb.cells[0].source, "# Judul\nteks");
        assert_eq!(texts(&nb.cells[1]), vec!["halo".to_string()]);

        nb.cells[1].source.push_str("\nprint(2)");
        let cell = nb.new_cell(CellKind::Code);
        nb.cells.push(cell);
        let out: Value = serde_json::from_str(&nb.to_json().unwrap()).unwrap();

        let cells = out["cells"].as_array().unwrap();
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[1]["source"], json!(["print('halo')\n", "print(2)"]));
        assert_eq!(cells[1]["metadata"]["tags"], json!(["x"]));
        assert_eq!(cells[1]["outputs"][0]["text"], json!(["halo\n"]));
        assert_eq!(cells[2]["outputs"], json!([]));
        assert!(cells[2]["id"].is_string());
        assert!(cells[0].get("outputs").is_none());
        assert_eq!(out["metadata"]["kernelspec"]["name"], "python3");
    }

    #[test]
    fn new_notebook_is_valid() {
        let nb = Notebook::from_code("print(1)\nprint(2)");
        let out: Value = serde_json::from_str(&nb.to_json().unwrap()).unwrap();
        assert_eq!(out["nbformat"], 4);
        assert_eq!(out["metadata"]["kernelspec"]["name"], "python3");
        let cell = &out["cells"][0];
        assert_eq!(cell["cell_type"], "code");
        assert_eq!(cell["source"], json!(["print(1)\n", "print(2)"]));
        assert_eq!(cell["outputs"], json!([]));
        assert!(cell["id"].is_string());
        assert_eq!(
            Notebook::parse(&nb.to_json().unwrap()).unwrap().cells.len(),
            1
        );
    }

    #[test]
    fn stream_outputs_merge_and_save_as_lines() {
        let mut nb = Notebook::new_empty();
        let cell = &mut nb.cells[0];
        cell.push_output(stream("stdout", "a\n"));
        cell.push_output(stream("stdout", "b\n"));
        cell.push_output(stream("stderr", "warn\n"));
        cell.push_output(
            json!({"output_type": "execute_result", "execution_count": 1,
            "data": {"text/plain": "42"}, "metadata": {}}),
        );
        assert_eq!(texts(cell), vec!["a\nb", "warn", "42"]);

        let out: Value = serde_json::from_str(&nb.to_json().unwrap()).unwrap();
        let outputs = &out["cells"][0]["outputs"];
        assert_eq!(outputs.as_array().unwrap().len(), 3);
        assert_eq!(outputs[0]["text"], json!(["a\n", "b\n"]));
    }

    #[test]
    fn png_output_is_decoded() {
        // PNG 1x1 piksel
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let r = render_output(&json!({"output_type": "display_data",
            "data": {"image/png": png, "text/plain": "<Figure>"}, "metadata": {}}));
        assert!(matches!(&r[0], Rendered::Image { bytes, .. } if bytes.starts_with(b"\x89PNG")));
    }

    #[test]
    fn carriage_return_overwrites_line() {
        assert_eq!(process_stream("0\r1\r2\r\ndone\r\n"), "2\ndone\n");
        assert_eq!(process_stream("ab\u{8}c"), "ac");
    }

    /// Menjalankan kernel Python sungguhan. Butuh Python (+ matplotlib) di PATH:
    /// `cargo test -- --include-ignored`
    #[test]
    #[ignore]
    fn kernel_runs_cells_with_shared_state() {
        let mut nb = Notebook::new_empty();
        nb.cells[0].source = "data = [3, 1, 4]\nprint('n =', len(data))".into();
        for src in [
            "sum(data)",
            "import matplotlib.pyplot as plt\nplt.plot(data)\nplt.show()",
            "data[10]",
            "!echo dari-shell",
        ] {
            let mut c = nb.new_cell(CellKind::Code);
            c.source = src.into();
            nb.cells.push(c);
        }
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir();
        for i in 0..nb.cells.len() {
            nb.run_cell(i, &ctx, &dir);
        }
        let start = std::time::Instant::now();
        while nb.cells.iter().any(|c| nb.is_pending(c.uid)) {
            assert!(start.elapsed().as_secs() < 60, "kernel timeout");
            nb.poll_kernel();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        assert_eq!(texts(&nb.cells[0]), vec!["n = 3"]);
        assert_eq!(nb.cells[0].execution_count(), Some(1));
        assert_eq!(texts(&nb.cells[1]), vec!["8"]); // variabel dari sel sebelumnya
        assert!(matches!(nb.cells[2].rendered[0][0], Rendered::Image { .. }));
        assert!(matches!(&nb.cells[3].rendered[0][0],
            Rendered::Text { text, kind: TextKind::Error } if text.contains("IndexError")));
        assert_eq!(texts(&nb.cells[4]), vec!["dari-shell"]);

        // Output tersimpan dalam format nbformat
        let out: Value = serde_json::from_str(&nb.to_json().unwrap()).unwrap();
        assert_eq!(out["cells"][1]["outputs"][0]["data"]["text/plain"], "8");
        assert_eq!(out["cells"][3]["outputs"][0]["ename"], "IndexError");
    }

    #[test]
    fn strips_ansi() {
        assert_eq!(clean_terminal_text("\u{1b}[31mErr\u{1b}[0m\r\n"), "Err\n");
    }
}
