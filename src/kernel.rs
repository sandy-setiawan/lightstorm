//! Kernel Python untuk menjalankan sel notebook.
//!
//! Satu proses Python (lihat `kernel_driver.py`) tetap hidup selama notebook terbuka,
//! jadi variabel tersimpan antar sel. Kode dikirim lewat stdin, output diterima
//! sebagai JSON per baris dari stdout.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;
use serde_json::{Value, json};

use crate::i18n::tr;
use crate::terminal::kill_tree;

const DRIVER: &str = include_str!("kernel_driver.py");

enum Event {
    Message(Value),
    Stderr(String),
    Exited,
}

/// Hasil yang diteruskan ke notebook.
pub enum Update {
    /// Output baru (format nbformat) untuk sel `cell`.
    Output(u64, Value),
    /// Sel selesai dijalankan.
    Finished(u64, Option<i64>),
}

pub struct Kernel {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<Event>,
    queue: VecDeque<(u64, String)>,
    running: Option<u64>,
    alive: bool,
}

impl Kernel {
    pub fn start(cwd: &Path, ctx: &egui::Context) -> Result<Self, String> {
        let dir = std::env::temp_dir().join("lightstorm");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let script = dir.join("lightstorm_kernel.py");
        std::fs::write(&script, DRIVER).map_err(|e| e.to_string())?;

        let python = std::env::var("LIGHTSTORM_PYTHON").unwrap_or_else(|_| {
            if cfg!(windows) {
                "python".into()
            } else {
                "python3".into()
            }
        });
        let mut cmd = Command::new(&python);
        cmd.arg("-u")
            .arg(&script)
            .current_dir(cwd)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUNBUFFERED", "1")
            .env("MPLBACKEND", "module://lightstorm_kernel")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "{} \"{python}\": {e}\n{}",
                tr("Gagal menjalankan Python", "Failed to start Python"),
                tr(
                    "Pastikan Python sudah terpasang dan ada di PATH (atau atur variabel LIGHTSTORM_PYTHON).",
                    "Make sure Python is installed and on PATH (or set the LIGHTSTORM_PYTHON variable).",
                )
            )
        })?;

        let (tx, rx) = mpsc::channel();
        let stdout = child.stdout.take().expect("stdout piped");
        let stderr = child.stderr.take().expect("stderr piped");
        spawn_stdout_reader(stdout, tx.clone(), ctx.clone());
        spawn_stderr_reader(stderr, tx, ctx.clone());

        Ok(Self {
            stdin: child.stdin.take(),
            child,
            rx,
            queue: VecDeque::new(),
            running: None,
            alive: true,
        })
    }

    pub fn is_alive(&self) -> bool {
        self.alive
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some() || !self.queue.is_empty()
    }

    /// Sel sedang berjalan atau masih antre?
    pub fn is_pending(&self, cell: u64) -> bool {
        self.running == Some(cell) || self.queue.iter().any(|(c, _)| *c == cell)
    }

    pub fn execute(&mut self, cell: u64, code: String) {
        self.queue.push_back((cell, code));
    }

    /// Ambil semua kabar terbaru dari kernel dan kirim sel berikutnya kalau kernel menganggur.
    pub fn poll(&mut self) -> Vec<Update> {
        let mut updates = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Message(msg) => {
                    let Some(cell) = msg["cell"].as_u64() else {
                        continue;
                    };
                    if msg["done"].as_bool() == Some(true) {
                        updates.push(Update::Finished(cell, msg["execution_count"].as_i64()));
                        if self.running == Some(cell) {
                            self.running = None;
                        }
                    } else if let Some(out) = msg.get("output") {
                        updates.push(Update::Output(cell, out.clone()));
                    }
                }
                // Tulisan langsung ke stderr dari library C, peringatan, dll.
                Event::Stderr(text) => {
                    if let Some(cell) = self.running {
                        updates.push(Update::Output(cell, stream("stderr", &text)));
                    }
                }
                Event::Exited => {
                    self.alive = false;
                    self.stdin = None;
                    let msg = tr(
                        "Kernel berhenti. Klik \"Restart kernel\" untuk memulai lagi.\n",
                        "The kernel stopped. Click \"Restart kernel\" to start it again.\n",
                    );
                    if let Some(cell) = self.running.take() {
                        updates.push(Update::Output(cell, stream("stderr", msg)));
                        updates.push(Update::Finished(cell, None));
                    }
                    for (cell, _) in self.queue.drain(..) {
                        updates.push(Update::Finished(cell, None));
                    }
                }
            }
        }

        if self.alive && self.running.is_none() {
            if let Some((cell, code)) = self.queue.pop_front() {
                let line = json!({ "cell": cell, "code": code }).to_string();
                let ok = match self.stdin.as_mut() {
                    Some(stdin) => writeln!(stdin, "{line}")
                        .and_then(|_| stdin.flush())
                        .is_ok(),
                    None => false,
                };
                if ok {
                    self.running = Some(cell);
                } else {
                    // Proses sudah mati; event Exited akan membereskan sisanya.
                    self.queue.push_front((cell, code));
                }
            }
        }
        updates
    }
}

impl Drop for Kernel {
    fn drop(&mut self) {
        self.stdin = None;
        kill_tree(&mut self.child);
    }
}

pub fn stream(name: &str, text: &str) -> Value {
    json!({ "output_type": "stream", "name": name, "text": text })
}

fn spawn_stdout_reader(pipe: impl Read + Send + 'static, tx: Sender<Event>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let reader = BufReader::new(pipe);
        for line in reader.split(b'\n') {
            let Ok(line) = line else { break };
            if let Ok(msg) = serde_json::from_slice::<Value>(&line) {
                if tx.send(Event::Message(msg)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        }
        let _ = tx.send(Event::Exited);
        ctx.request_repaint();
    });
}

fn spawn_stderr_reader(
    mut pipe: impl Read + Send + 'static,
    tx: Sender<Event>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                    if tx.send(Event::Stderr(text)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            }
        }
    });
}
