# ⚡ Lightstorm

Code editor desktop yang sederhana dan ringan, ditulis dengan Rust ([egui/eframe](https://github.com/emilk/egui), renderer OpenGL/glow).

## Fitur

- **Editor kode**: nomor baris, syntax highlighting (Rust, Python, JS/TS, C/C++, JSON, TOML, YAML, SQL, Shell), banyak tab, posisi kursor di status bar.
- **Buka & simpan file**: Simpan, Simpan sebagai, Simpan semua. Ada konfirmasi kalau menutup tab atau aplikasi saat masih ada perubahan yang belum disimpan.
- **Jupyter Notebook (.ipynb)**: buat notebook baru (Ctrl+Shift+N) atau buka yang sudah ada. Tampil per sel (kode, markdown, raw); sel bisa ditambah, dihapus, dipindah, dan diganti tipenya. Metadata dan output tetap utuh saat disimpan.
  - **Menjalankan sel**: ▶, **Shift+Enter** (jalankan lalu pindah ke sel berikutnya), **Ctrl+Enter**, atau *Jalankan semua*. Output tampil langsung di bawah sel: teks, nilai ekspresi terakhir, error/traceback, dan grafik matplotlib atau gambar (PNG/JPEG). Variabel tetap tersimpan antar sel, seperti di Jupyter. Baris `!perintah` dan `%pip install` juga didukung.
  - **Markdown** ditampilkan ter-render (judul, tebal/miring, daftar, tabel, kode, tautan). Klik dua kali atau tombol ✏ untuk mengedit, lalu ✔ / Shift+Enter untuk menampilkannya lagi.
- **Buka folder**: explorer berbentuk pohon di sisi kiri. File dan folder juga bisa di-drag & drop ke jendela.
- **Terminal bawaan**: PowerShell atau cmd (Windows), `$SHELL` (Linux/macOS), dengan riwayat perintah (↑/↓). Direktori kerjanya ikut folder yang dibuka. **F5** menjalankan file aktif (Python, Node, Cargo/rustc, Go, PowerShell, Batch, sh).
- **Dua bahasa**: Bahasa Indonesia dan English. Pilih lewat tombol 🌐 di pojok kanan atas atau menu *Tampilan → Bahasa*. Pilihan disimpan di `%APPDATA%\Lightstorm\language` (Linux/macOS: `~/.config/Lightstorm/language`).

## Build & jalankan

```bash
cargo run --release
# atau buka file/folder langsung:
cargo run --release -- path/ke/folder
```

File exe hasil build ada di `target/release/lightstorm.exe`.

## Shortcut

| Shortcut | Aksi |
|---|---|
| Ctrl+N | File baru |
| Ctrl+Shift+N | Notebook Jupyter baru |
| Ctrl+O | Buka file |
| Ctrl+Shift+O | Buka folder |
| Ctrl+S / Ctrl+Shift+S | Simpan / Simpan sebagai |
| Ctrl+W | Tutup tab |
| Ctrl+Tab | Tab berikutnya |
| Ctrl+` atau Ctrl+J | Tampilkan/sembunyikan terminal |
| Ctrl+B | Tampilkan/sembunyikan explorer |
| F5 | Jalankan file aktif di terminal |
| Ctrl + / Ctrl - | Zoom |

## Batasan

- Terminalnya berbasis pipe, bukan emulator terminal penuh. Perintah biasa dan output program berjalan normal, tapi program interaktif layar penuh (vim, htop, REPL dengan prompt khusus) tidak didukung.
- Sel notebook dijalankan oleh kernel Python ringan bawaan Lightstorm (butuh `python` di PATH; bisa diganti lewat variabel lingkungan `LIGHTSTORM_PYTHON`), bukan kernel Jupyter/IPython. Kode Python biasa berjalan normal, tapi magic IPython selain `!` dan `%pip` diabaikan, dan `input()` tidak didukung.
- *Hentikan* mematikan kernel, sehingga variabel ikut hilang (belum ada interupsi tanpa restart).
- Output HTML (mis. tabel pandas versi HTML, widget) ditampilkan sebagai teks biasa atau keterangan.

## Struktur kode

```
src/
├── main.rs       # entry point & konfigurasi jendela
├── app.rs        # layout, menu, tab, shortcut, dialog
├── editor.rs     # dokumen + widget editor kode
├── notebook.rs   # parsing/render/simpan .ipynb
├── kernel.rs     # menjalankan sel lewat proses Python
├── kernel_driver.py # kernel Python yang disematkan ke dalam exe
├── file_tree.rs  # explorer folder
├── i18n.rs       # pilihan bahasa (Indonesia/English)
└── terminal.rs   # terminal bawaan
scripts/
└── third_party_notices.py  # membuat THIRD-PARTY-NOTICES.txt
```

## Lisensi

Lightstorm dirilis di bawah lisensi ganda **MIT OR Apache-2.0**: Anda boleh memilih salah satu. Lihat [LICENSE-MIT](LICENSE-MIT) dan [LICENSE-APACHE](LICENSE-APACHE).

Kecuali dinyatakan lain, setiap kontribusi yang Anda kirimkan untuk dimasukkan ke proyek ini, sebagaimana didefinisikan dalam lisensi Apache-2.0, dilisensikan ganda seperti di atas tanpa syarat atau ketentuan tambahan.

Lisensi pustaka dan font pihak ketiga yang ikut di dalam exe tercantum di [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt). Perbarui file ini setiap kali dependensi berubah dengan `python scripts/third_party_notices.py`.
