//! Terminal bawaan sederhana.
//!
//! Shell (cmd / PowerShell / sh) dijalankan sebagai proses anak dengan stdin/stdout/stderr
//! di-pipe. Output dibaca oleh thread terpisah lalu dikirim lewat channel ke UI.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;

use crate::i18n::tr;

const MAX_OUTPUT: usize = 200_000;
const TRIM_TO: usize = 150_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shell {
    #[cfg(windows)]
    Cmd,
    #[cfg(windows)]
    PowerShell,
    #[cfg(not(windows))]
    Sh,
}

impl Shell {
    pub fn available() -> &'static [Shell] {
        #[cfg(windows)]
        {
            &[Shell::PowerShell, Shell::Cmd]
        }
        #[cfg(not(windows))]
        {
            &[Shell::Sh]
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            #[cfg(windows)]
            Shell::Cmd => "cmd",
            #[cfg(windows)]
            Shell::PowerShell => "PowerShell",
            #[cfg(not(windows))]
            Shell::Sh => "sh",
        }
    }

    fn command(self) -> Command {
        match self {
            #[cfg(windows)]
            Shell::Cmd => {
                let mut c = Command::new("cmd.exe");
                // Pakai UTF-8 agar karakter non-ASCII tampil benar.
                c.args(["/K", "chcp 65001 >nul"]);
                c
            }
            #[cfg(windows)]
            Shell::PowerShell => {
                let mut c = Command::new("powershell.exe");
                c.args([
                    "-NoLogo",
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-Command",
                    "-",
                ]);
                c
            }
            #[cfg(not(windows))]
            Shell::Sh => {
                let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
                Command::new(shell)
            }
        }
    }

    /// cmd.exe sudah menampilkan prompt dan perintah yang diketik, shell lain tidak.
    fn echoes_input(self) -> bool {
        #[cfg(windows)]
        {
            self == Shell::Cmd
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Perintah untuk pindah direktori.
    pub fn cd_command(self, dir: &Path) -> String {
        let d = dir.display();
        match self {
            #[cfg(windows)]
            Shell::Cmd => format!("cd /d \"{d}\""),
            #[cfg(windows)]
            Shell::PowerShell => format!("Set-Location -LiteralPath '{d}'"),
            #[cfg(not(windows))]
            Shell::Sh => format!("cd '{d}'"),
        }
    }
}

pub struct Terminal {
    pub shell: Shell,
    output: String,
    input: String,
    history: Vec<String>,
    history_pos: Option<usize>,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    tx: Sender<String>,
    rx: Receiver<String>,
    cwd: PathBuf,
    focus_input: bool,
    ctx: egui::Context,
}

impl Terminal {
    pub fn new(cwd: PathBuf, ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            shell: Shell::available()[0],
            output: String::new(),
            input: String::new(),
            history: Vec::new(),
            history_pos: None,
            child: None,
            stdin: None,
            tx,
            rx,
            cwd,
            focus_input: false,
            ctx,
        }
    }

    pub fn is_running(&self) -> bool {
        self.child.is_some()
    }

    pub fn start(&mut self, ctx: &egui::Context) {
        self.stop();
        let mut cmd = self.shell.command();
        cmd.current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        match cmd.spawn() {
            Ok(mut child) => {
                if let Some(out) = child.stdout.take() {
                    spawn_reader(out, self.tx.clone(), ctx.clone());
                }
                if let Some(err) = child.stderr.take() {
                    spawn_reader(err, self.tx.clone(), ctx.clone());
                }
                self.stdin = child.stdin.take();
                self.child = Some(child);
                self.push_output(&format!(
                    "── {} {} {} ──\n",
                    self.shell.label(),
                    tr("dimulai di", "started in"),
                    self.cwd.display()
                ));
                #[cfg(windows)]
                if self.shell == Shell::PowerShell {
                    self.write_line(
                        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8",
                    );
                }
            }
            Err(e) => self.push_output(&format!(
                "{} {}: {e}\n",
                tr("Gagal menjalankan", "Failed to start"),
                self.shell.label()
            )),
        }
    }

    pub fn stop(&mut self) {
        self.stdin = None;
        if let Some(mut child) = self.child.take() {
            kill_tree(&mut child);
        }
    }

    pub fn set_cwd(&mut self, dir: &Path) {
        self.cwd = dir.to_path_buf();
        if self.is_running() {
            let cmd = self.shell.cd_command(dir);
            self.run_command(&cmd);
        }
    }

    /// Kirim perintah ke shell (seolah-olah diketik pengguna).
    pub fn run_command(&mut self, command: &str) {
        if !self.is_running() {
            let ctx = self.ctx.clone();
            self.start(&ctx);
        }
        if !self.shell.echoes_input() {
            let prompt = format!("{}> {command}\n", self.shell.label());
            self.push_output(&prompt);
        }
        self.write_line(command);
    }

    fn write_line(&mut self, line: &str) {
        let ok = match self.stdin.as_mut() {
            Some(stdin) => writeln!(stdin, "{line}")
                .and_then(|_| stdin.flush())
                .is_ok(),
            None => false,
        };
        if !ok {
            self.push_output(tr(
                "[terminal tidak berjalan — klik \"Mulai ulang\"]\n",
                "[terminal is not running — click \"Restart\"]\n",
            ));
        }
    }

    fn push_output(&mut self, text: &str) {
        self.output.push_str(&clean_terminal_text(text));
        if self.output.len() > MAX_OUTPUT {
            let mut cut = self.output.len() - TRIM_TO;
            while !self.output.is_char_boundary(cut) {
                cut += 1;
            }
            self.output.drain(..cut);
        }
    }

    /// Ambil output baru dan cek apakah proses masih hidup.
    fn poll(&mut self) {
        while let Ok(chunk) = self.rx.try_recv() {
            self.push_output(&chunk);
        }
        if let Some(child) = self.child.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                self.child = None;
                self.stdin = None;
                self.push_output(&format!(
                    "\n── {} ({status}) ──\n",
                    tr("proses selesai", "process exited")
                ));
            }
        }
    }

    pub fn focus(&mut self) {
        self.focus_input = true;
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        if !self.is_running() && self.output.is_empty() {
            self.start(ui.ctx());
        }
        self.poll();

        ui.horizontal(|ui| {
            ui.strong("TERMINAL");
            ui.separator();
            let mut selected = self.shell;
            egui::ComboBox::from_id_salt("shell_select")
                .selected_text(selected.label())
                .show_ui(ui, |ui| {
                    for s in Shell::available() {
                        ui.selectable_value(&mut selected, *s, s.label());
                    }
                });
            if selected != self.shell {
                self.shell = selected;
                self.start(ui.ctx());
            }
            if ui
                .button(format!("⟳ {}", tr("Mulai ulang", "Restart")))
                .clicked()
            {
                self.start(ui.ctx());
            }
            if ui
                .button(format!("⏹ {}", tr("Hentikan", "Stop")))
                .on_hover_text(tr(
                    "Hentikan shell beserta program yang berjalan",
                    "Stop the shell and any running program",
                ))
                .clicked()
            {
                self.stop();
                self.push_output(tr("\n── shell dihentikan ──\n", "\n── shell stopped ──\n"));
            }
            if ui
                .button(format!("🗑 {}", tr("Bersihkan", "Clear")))
                .clicked()
            {
                self.output.clear();
            }
        });
        ui.separator();

        // Baris input diletakkan dulu di bagian bawah, lalu output mengisi sisa ruang.
        // Dengan begitu tinggi panel ditentukan oleh pengguna (drag), bukan oleh isi output,
        // sehingga panel tidak melompat-lompat ketika output bertambah.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            self.input_row(ui);
            ui.add_space(2.0);
            egui::ScrollArea::vertical()
                .id_salt("terminal_output")
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(egui::RichText::new(&self.output).monospace())
                                .selectable(true)
                                .wrap(),
                        );
                    });
                });
        });
    }

    fn input_row(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.monospace(">");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .font(egui::TextStyle::Monospace)
                    .hint_text(tr(
                        "ketik perintah lalu tekan Enter…",
                        "type a command and press Enter…",
                    ))
                    .desired_width(f32::INFINITY),
            );
            if self.focus_input {
                resp.request_focus();
                self.focus_input = false;
            }
            if resp.has_focus() {
                let (up, down) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::ArrowUp),
                        i.key_pressed(egui::Key::ArrowDown),
                    )
                });
                if up && !self.history.is_empty() {
                    let pos = match self.history_pos {
                        Some(p) => p.saturating_sub(1),
                        None => self.history.len() - 1,
                    };
                    self.history_pos = Some(pos);
                    self.input = self.history[pos].clone();
                }
                if down {
                    if let Some(p) = self.history_pos {
                        if p + 1 < self.history.len() {
                            self.history_pos = Some(p + 1);
                            self.input = self.history[p + 1].clone();
                        } else {
                            self.history_pos = None;
                            self.input.clear();
                        }
                    }
                }
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let cmd = std::mem::take(&mut self.input);
                if !cmd.trim().is_empty() && self.history.last() != Some(&cmd) {
                    self.history.push(cmd.clone());
                }
                self.history_pos = None;
                if !self.is_running() {
                    self.start(ui.ctx());
                }
                self.run_command(&cmd);
                resp.request_focus();
            }
        });
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_reader(mut pipe: impl Read + Send + 'static, tx: Sender<String>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    // Jangan memotong karakter UTF-8 di tengah.
                    let valid = match std::str::from_utf8(&pending) {
                        Ok(_) => pending.len(),
                        Err(e) if e.error_len().is_none() => e.valid_up_to(),
                        Err(_) => pending.len(),
                    };
                    let text = String::from_utf8_lossy(&pending[..valid]).into_owned();
                    pending.drain(..valid);
                    if tx.send(text).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            }
        }
    });
}

pub fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Matikan juga proses turunan (mis. python yang dijalankan dari shell).
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Buang escape code ANSI (warna dll.) dan carriage return.
pub fn clean_terminal_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {
                    chars.next();
                }
            },
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}
