"""Kernel Python ringan untuk Lightstorm.

Dijalankan sebagai satu proses Python yang tetap hidup selama notebook terbuka, sehingga
variabel tetap tersimpan antar sel (seperti kernel Jupyter).

Protokol (satu objek JSON per baris):
  masuk  (stdin) : {"cell": <id>, "code": "<kode sel>"}
  keluar (stdout): {"cell": <id>, "output": {<output nbformat>}}
                   {"cell": <id>, "done": true, "execution_count": <n>}

File ini juga dipakai sebagai backend matplotlib (MPLBACKEND=module://lightstorm_kernel),
supaya plt.show() langsung mengirim gambar ke notebook.
"""

import ast
import base64
import builtins
import io
import json
import os
import subprocess
import sys
import traceback


# ───────────────────────── backend matplotlib ─────────────────────────

def _backend_show(*args, **kwargs):
    main = sys.modules.get("__main__")
    if main is not None and hasattr(main, "_flush_figures"):
        main._flush_figures()


try:
    if __name__ != "__main__":
        from matplotlib.backend_bases import FigureManagerBase as FigureManager  # noqa: F401
        from matplotlib.backends.backend_agg import FigureCanvasAgg as FigureCanvas  # noqa: F401

        show = _backend_show
except Exception:  # matplotlib tidak terpasang
    pass


# ───────────────────────── kernel ─────────────────────────

_proto = None
_current_cell = None
_namespace = {"__name__": "__main__", "__builtins__": builtins}
_count = 0


def _send(msg):
    msg["cell"] = _current_cell
    _proto.write(json.dumps(msg) + "\n")
    _proto.flush()


def _send_output(output):
    if output.get("output_type") != "stream":
        _flush_streams()  # jaga urutan: teks yang tertunda dikirim lebih dulu
    _send({"output": output})


_streams = []


def _flush_streams():
    for s in _streams:
        s.flush()


class _Stream(io.TextIOBase):
    """Pengganti sys.stdout/sys.stderr: setiap tulisan dikirim sebagai output stream."""

    def __init__(self, name):
        super().__init__()
        self._name = name
        self._buf = []
        self._size = 0
        _streams.append(self)

    @property
    def encoding(self):
        return "utf-8"

    def writable(self):
        return True

    def isatty(self):
        return False

    def write(self, text):
        if not isinstance(text, str):
            text = str(text)
        if text:
            # Ditampung dulu supaya satu print() tidak menjadi banyak pesan kecil.
            self._buf.append(text)
            self._size += len(text)
            if "\n" in text or "\r" in text or self._size > 4096:
                self.flush()
        return len(text)

    def flush(self):
        if self._buf:
            text = "".join(self._buf)
            self._buf = []
            self._size = 0
            _send({"output": {"output_type": "stream", "name": self._name, "text": text}})


def _mime_bundle(obj):
    data = {}
    try:
        data["text/plain"] = repr(obj)
    except Exception as e:  # repr bisa gagal
        data["text/plain"] = "<repr error: %s>" % e
    for method, mime in (("_repr_png_", "image/png"), ("_repr_jpeg_", "image/jpeg")):
        fn = getattr(obj, method, None)
        if callable(fn) and not isinstance(obj, type):
            try:
                raw = fn()
                if isinstance(raw, tuple):
                    raw = raw[0]
                if isinstance(raw, bytes):
                    data[mime] = base64.b64encode(raw).decode("ascii")
                    break
            except Exception:
                pass
    return data


def _display(*objs, **kwargs):
    for obj in objs:
        _send_output({"output_type": "display_data", "data": _mime_bundle(obj), "metadata": {}})


def _flush_figures():
    plt = sys.modules.get("matplotlib.pyplot")
    if plt is None:
        return
    try:
        for num in plt.get_fignums():
            fig = plt.figure(num)
            buf = io.BytesIO()
            fig.savefig(buf, format="png", bbox_inches="tight")
            _send_output({
                "output_type": "display_data",
                "data": {
                    "image/png": base64.b64encode(buf.getvalue()).decode("ascii"),
                    "text/plain": repr(fig),
                },
                "metadata": {},
            })
        plt.close("all")
    except Exception:
        traceback.print_exc()


def _shell(cmd):
    """Menjalankan baris `!perintah` dan mengalirkan outputnya ke sel."""
    sys.stdout.flush()
    proc = subprocess.Popen(
        cmd,
        shell=True,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    for raw in iter(proc.stdout.readline, b""):
        sys.stdout.write(raw.decode("utf-8", errors="replace"))
    proc.wait()


def _pip_command(args):
    return '"%s" -m pip %s' % (sys.executable, args)


def _transform(code):
    """Dukungan sederhana untuk sintaks khusus Jupyter (`!cmd`, `%pip`, magic lain diabaikan)."""
    lines = []
    for line in code.split("\n"):
        stripped = line.lstrip()
        indent = line[: len(line) - len(stripped)]
        if stripped.startswith("!"):
            lines.append(indent + "__ls_shell(" + repr(stripped[1:]) + ")")
        elif stripped.startswith("%pip ") or stripped.startswith("%conda "):
            args = stripped.split(" ", 1)[1]
            lines.append(indent + "__ls_shell(" + repr(_pip_command(args)) + ")")
        elif stripped.startswith("%"):
            lines.append(indent + "pass  # " + stripped)
        else:
            lines.append(line)
    return "\n".join(lines)


def _send_error(etype, evalue, tb):
    text = "".join(traceback.format_exception(etype, evalue, tb)).rstrip("\n")
    _send_output({
        "output_type": "error",
        "ename": etype.__name__,
        "evalue": str(evalue),
        "traceback": text.split("\n"),
    })


def _run(code):
    global _count
    _count += 1
    name = "<cell %d>" % _count
    source = _transform(code)
    try:
        tree = ast.parse(source, name, "exec")
    except SyntaxError as e:
        _send_error(type(e), e, None)
        return

    # Seperti Jupyter: nilai ekspresi terakhir ditampilkan, kecuali diakhiri ';'.
    last = None
    if tree.body and isinstance(tree.body[-1], ast.Expr) and not source.rstrip().endswith(";"):
        last = ast.Expression(tree.body.pop().value)

    try:
        exec(compile(tree, name, "exec"), _namespace)
        if last is not None:
            value = eval(compile(last, name, "eval"), _namespace)
            if value is not None:
                _namespace["_"] = value
                _send_output({
                    "output_type": "execute_result",
                    "execution_count": _count,
                    "data": _mime_bundle(value),
                    "metadata": {},
                })
    except BaseException:
        etype, evalue, tb = sys.exc_info()
        _send_error(etype, evalue, tb.tb_next if tb is not None else None)
    _flush_figures()
    _flush_streams()


def _input_not_supported(prompt=""):
    raise RuntimeError("input() tidak didukung di notebook Lightstorm / input() is not supported")


def main():
    global _proto, _current_cell

    # Pisahkan jalur protokol dari stdin/stdout biasa, supaya program lain (os.system,
    # library C) tidak bisa membaca permintaan atau merusak pesan JSON.
    requests = os.fdopen(os.dup(0), "r", encoding="utf-8")
    _proto = os.fdopen(os.dup(1), "w", encoding="utf-8")
    devnull = os.open(os.devnull, os.O_RDONLY)
    os.dup2(devnull, 0)
    os.dup2(2, 1)

    sys.stdin = io.StringIO()
    sys.stdout = _Stream("stdout")
    sys.stderr = _Stream("stderr")
    builtins.input = _input_not_supported
    builtins.display = _display
    _namespace["__ls_shell"] = _shell

    # Impor diselesaikan dari folder notebook (seperti Jupyter), bukan folder script ini.
    here = os.path.dirname(os.path.abspath(__file__))
    sys.path = [""] + [p for p in sys.path if os.path.abspath(p or ".") != here] + [here]

    for line in requests:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except ValueError:
            continue
        _current_cell = req.get("cell")
        _run(req.get("code", ""))
        _send({"done": True, "execution_count": _count})
        _current_cell = None


if __name__ == "__main__":
    main()
