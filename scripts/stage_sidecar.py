import pathlib
import shutil
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent


def detect_host_triple() -> str:
    out = subprocess.check_output(["rustc", "-vV"], text=True)
    for line in out.splitlines():
        if line.startswith("host:"):
            return line.split(":", 1)[1].strip()
    raise RuntimeError("Could not determine rustc host target triple")


def ensure_webui_dist() -> None:
    index_html = ROOT / "apps" / "web-console" / "dist" / "index.html"
    if index_html.is_file():
        return
    pnpm_bin = shutil.which("pnpm")
    if pnpm_bin is None:
        raise FileNotFoundError(
            "apps/web-console/dist/index.html is missing and pnpm is not on PATH"
        )
    subprocess.check_call(
        [pnpm_bin, "--filter", "@agentloom/web-console", "build"],
        cwd=str(ROOT),
    )


def main() -> int:
    triple = detect_host_triple()
    ext = ".exe" if "windows" in triple else ""
    ensure_webui_dist()
    subprocess.check_call(
        [
            "cargo",
            "build",
            "--release",
            "-p",
            "loom-bin",
            "--features",
            "embed-webui",
        ],
        cwd=str(ROOT),
    )
    src = ROOT / "target" / "release" / f"loom{ext}"
    if not src.is_file():
        raise FileNotFoundError(f"Expected built binary at {src}")
    dst_dir = ROOT / "apps" / "desktop-mobile" / "src-tauri" / "binaries"
    dst_dir.mkdir(parents=True, exist_ok=True)
    dst = dst_dir / f"loom-{triple}{ext}"
    shutil.copy2(src, dst)
    print(f"Staged Tauri sidecar (embed-webui): {dst}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
