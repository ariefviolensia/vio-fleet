"""Nyalakan Muse Team Hub kalau mati. Dipanggil Startup saat logon.

Tanpa jendela CMD (pythonw), tanpa Task Scheduler (di PC Arif task-nya
pernah macet Queued), dan tanpa menyentuh proses lain: kalau port dipegang
program yang bukan Hub, skrip ini menulis log lalu berhenti.

Config dibaca dari hub-config.json di folder skrip ini, file yang sama
dengan yang dibaca tab Hub di Diehao. Satu sumber kebenaran, jadi alamat
atau folder yang berubah cukup diubah sekali.

Alamat bind Hub bisa telat muncul sesudah logon (Tailscale belum naik),
jadi kegagalan awal dicoba lagi sampai empat menit, bukan divonis mati.
"""
import json, os, socket, subprocess, sys, time
from pathlib import Path
from urllib.parse import urlparse

FOLDER = Path(__file__).resolve().parent
LOG = FOLDER / "autostart.log"
BATAS_DETIK = 240
PENANDA = "Muse Team Hub"


def catat(pesan):
    try:
        with LOG.open("a", encoding="utf-8") as f:
            f.write(time.strftime("%Y-%m-%d %H:%M:%S") + "  " + pesan + "\n")
    except OSError:
        pass


def probe(url, timeout=0.9):
    """'ready' | 'down' | ('foreign', detail) | ('unreachable', detail)"""
    u = urlparse(url)
    host, port = u.hostname, u.port or 8780
    try:
        with socket.create_connection((host, port), timeout=timeout) as s:
            s.settimeout(timeout)
            s.sendall(f"GET / HTTP/1.1\r\nHost: {host}:{port}\r\n"
                      "Connection: close\r\n\r\n".encode())
            data = b""
            while len(data) < 16384:
                chunk = s.recv(4096)
                if not chunk:
                    break
                data += chunk
    except ConnectionRefusedError:
        return "down", ""
    except OSError as e:
        return "unreachable", str(e)
    text = data.decode("utf-8", "replace")
    baris = text.splitlines()[0] if text.splitlines() else "bukan HTTP"
    if " 200" in baris and PENANDA in text:
        return "ready", ""
    return "foreign", baris


def main():
    cfg_path = FOLDER / "hub-config.json"
    if not cfg_path.is_file():
        catat(f"BERHENTI hub-config.json tidak ada di {FOLDER}")
        return 1
    cfg = json.loads(cfg_path.read_text(encoding="utf-8-sig"))
    url = cfg.get("url", "http://127.0.0.1:8780").rstrip("/")
    folder = Path(cfg.get("folder", ""))
    script = folder / cfg.get("script", "hub.py")
    pythonw = cfg.get("pythonw") or sys.executable
    if not Path(pythonw).is_file():
        pythonw = sys.executable

    mulai = time.time()
    percobaan = 0
    while True:
        status, detail = probe(url)
        if status == "ready":
            catat(f"OK Hub hidup di {url}" + (f" sesudah {percobaan} percobaan, "
                  f"{time.time()-mulai:.0f} detik" if percobaan else " (sudah jalan, tidak dinyalakan lagi)"))
            return 0
        if status == "foreign":
            catat(f"BERHENTI port Hub dipegang proses lain ({detail}); proses itu tidak dimatikan")
            return 1
        if time.time() - mulai > BATAS_DETIK:
            catat(f"GAGAL Hub belum naik dalam {BATAS_DETIK} detik, {percobaan} percobaan; terakhir: {status} {detail}")
            return 1
        if not script.is_file():
            catat(f"BERHENTI {script} tidak ada")
            return 1
        percobaan += 1
        flags = 0
        if os.name == "nt":
            flags = subprocess.DETACHED_PROCESS | subprocess.CREATE_NEW_PROCESS_GROUP
        log = open(FOLDER / "hub-proses.log", "a", encoding="utf-8")
        anak = subprocess.Popen(
            [pythonw, str(script), *[str(a) for a in cfg.get("args", [])]],
            cwd=str(folder), stdin=subprocess.DEVNULL, stdout=log, stderr=log,
            creationflags=flags, close_fds=True)
        catat(f"percobaan {percobaan}: Hub dinyalakan PID {anak.pid} (sebelumnya {status} {detail})".rstrip())
        # Tunggu proses ini menjawab atau keluar, baru putuskan coba lagi.
        tenggat = time.time() + 25
        while time.time() < tenggat:
            time.sleep(0.4)
            status, detail = probe(url, 0.7)
            if status in ("ready", "foreign"):
                break
            if anak.poll() is not None:
                catat(f"percobaan {percobaan}: proses Hub keluar dengan kode {anak.returncode}")
                break
        if status == "ready":
            continue
        time.sleep(3)


if __name__ == "__main__":
    sys.exit(main())
