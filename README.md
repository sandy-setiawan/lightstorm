# ⚡ Lightstorm

A simple, lightweight desktop code editor written in Rust ([egui/eframe](https://github.com/emilk/egui), OpenGL/glow renderer).

## Features

- **Code editor**: line numbers, syntax highlighting (Rust, Python, JS/TS, C/C++, JSON, TOML, YAML, SQL, Shell), multiple tabs, and cursor position in the status bar.
- **Open & save files**: Save, Save as, Save all. Prompts for confirmation when closing a tab or the app with unsaved changes.
- **Open folders**: tree-style explorer in the left sidebar. Files and folders can also be dragged and dropped onto the window.
- **Built-in terminal**: PowerShell or cmd (Windows), `$SHELL` (Linux/macOS), with command history (↑/↓). The working directory follows the opened folder. **F5** runs the active file (Python, Node, Cargo/rustc, Go, PowerShell, Batch, sh).
- **Two languages**: Indonesian and English. Switch via the 🌐 button in the top-right corner or the *View → Language* menu. The choice is stored in `%APPDATA%\Lightstorm\language` (Linux/macOS: `~/.config/Lightstorm/language`).
- **Jupyter Notebook (`.ipynb`)**: open, edit, and run code and markdown cells directly in the editor. Text and plot output is shown below each cell, and notebook metadata is preserved when saving.

## Build & Run

```bash
cargo run --release
# or open a file/folder directly:
cargo run --release -- path/to/folder
```

The build output is at `target/release/lightstorm` (`lightstorm.exe` on Windows).

## Shortcuts

| Shortcut | Action |
|---|---|
| Ctrl+N | New file |
| Ctrl+O | Open file |
| Ctrl+Shift+O | Open folder |
| Ctrl+S / Ctrl+Shift+S | Save / Save as |
| Ctrl+W | Close tab |
| Ctrl+Tab | Next tab |
| Ctrl+` or Ctrl+J | Show/hide terminal |
| Ctrl+B | Show/hide explorer |
| F5 | Run active file in terminal |
| Ctrl + / Ctrl - | Zoom |
| Ctrl+Shift+N | New Jupyter notebook |

## Limitations

- The terminal is pipe-based, not a full terminal emulator. Regular commands and program output work normally, but full-screen interactive programs (vim, htop, REPLs with custom prompts) are not supported.
- Notebook cells are run by a lightweight built-in Python kernel (requires `python` on PATH; can be overridden with the `LIGHTSTORM_PYTHON` environment variable), not a Jupyter/IPython kernel. IPython magics other than `!` and `%pip` are ignored, `input()` is not supported, and HTML output is displayed as plain text. The *Stop* button kills the kernel, so variables are lost.

## Code Structure

```
src/
├── main.rs          # entry point & window configuration
├── app.rs           # layout, menus, tabs, shortcuts, dialogs
├── editor.rs        # document + code editor widget
├── file_tree.rs     # folder explorer
├── terminal.rs      # built-in terminal
├── i18n.rs          # language selection (Indonesian/English)
├── notebook.rs      # .ipynb parsing/rendering/saving
├── kernel.rs        # runs notebook cells via a Python process
└── kernel_driver.py # Python kernel embedded in the exe
scripts/
└── third_party_notices.py  # generates THIRD-PARTY-NOTICES.txt
```

## License

Lightstorm is dual-licensed under **MIT OR Apache-2.0**: you may choose either one. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).

Unless otherwise stated, any contribution you submit for inclusion in this project, as defined in the Apache-2.0 license, is dual-licensed as above, without any additional terms or conditions.

Licenses for third-party libraries and fonts bundled in the exe are listed in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt). Update this file whenever dependencies change with `python scripts/third_party_notices.py`.