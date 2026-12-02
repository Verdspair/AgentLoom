import pathlib
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def detect_host_triple() -> str:
    out = subprocess.check_output(["rustc", "-vV"], text=True)
    for line in out.splitlines():
        if line.startswith("host:"):
            return line.split(":", 1)[1].strip()
    raise RuntimeError("Could not determine rustc host target triple")


def main() -> int:
    triple = detect_host_triple()
    ext = ".exe" if "windows" in triple else ""
    subprocess.check_call(
        ["cargo", "build", "--release", "-p", "loom-bin"],
        cwd=str(ROOT),
    )
    src = ROOT / "target" / "release" / f"loom{ext}"
    if not src.is_file():
        raise FileNotFoundError(f"Expected built binary at {src}")
    dst_dir = ROOT / "apps" / "desktop-mobile" / "src-tauri" / "binaries"
    dst_dir.mkdir(parents=True, exist_ok=True)
    dst = dst_dir / f"loom-{triple}{ext}"
    shutil.copy2(src, dst)
    print(f"Staged Tauri sidecar: {dst}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
