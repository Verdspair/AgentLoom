import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def scan_rust_comments(src: str) -> list[tuple[int, str]]:
    hits: list[tuple[int, str]] = []
    i = 0
    n = len(src)
    line = 1
    while i < n:
        ch = src[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch == "r" or (ch == "b" and i + 1 < n and src[i + 1] == "r"):
            j = i + (2 if ch == "b" else 1)
            hashes = 0
            while j < n and src[j] == "#":
                hashes += 1
                j += 1
            if j < n and src[j] == '"':
                j += 1
                end_tok = '"' + "#" * hashes
                idx = src.find(end_tok, j)
                if idx == -1:
                    break
                line += src[i : idx + len(end_tok)].count("\n")
                i = idx + len(end_tok)
                continue
        if ch == '"' or (ch == "b" and i + 1 < n and src[i + 1] == '"'):
            i += 2 if ch == "b" else 1
            while i < n:
                if src[i] == "\\":
                    i += 2
                    continue
                if src[i] == "\n":
                    line += 1
                if src[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if ch == "'":
            if i + 2 < n and src[i + 1] == "\\":
                j = i + 2
                while j < n and src[j] != "'" and src[j] != "\n":
                    j += 1
                if j < n and src[j] == "'":
                    i = j + 1
                    continue
            elif i + 2 < n and src[i + 2] == "'":
                i += 3
                continue
            i += 1
            continue
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            hits.append((line, "//"))
            nl = src.find("\n", i)
            if nl == -1:
                break
            i = nl
            continue
        if ch == "/" and i + 1 < n and src[i + 1] == "*":
            hits.append((line, "/*"))
            depth = 1
            i += 2
            while i < n and depth > 0:
                if src[i] == "\n":
                    line += 1
                    i += 1
                elif src[i : i + 2] == "/*":
                    depth += 1
                    i += 2
                elif src[i : i + 2] == "*/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        i += 1
    return hits


def scan_c_style_comments(src: str) -> list[tuple[int, str]]:
    hits: list[tuple[int, str]] = []
    i = 0
    n = len(src)
    line = 1
    while i < n:
        ch = src[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch in ('"', "'", "`"):
            quote = ch
            i += 1
            while i < n:
                if src[i] == "\\":
                    i += 2
                    continue
                if src[i] == "\n":
                    line += 1
                if src[i] == quote:
                    i += 1
                    break
                i += 1
            continue
        if ch == "/" and i + 1 < n and src[i + 1] not in ("/", "*"):
            prev = src[:i].rstrip()
            if prev.endswith(("(", ",", "=", ":", "[", "!", "&", "|", "?", "{", ";", "return")):
                j = i + 1
                in_class = False
                while j < n and src[j] != "\n":
                    if src[j] == "\\":
                        j += 2
                        continue
                    if src[j] == "[":
                        in_class = True
                    elif src[j] == "]":
                        in_class = False
                    elif src[j] == "/" and not in_class:
                        j += 1
                        break
                    j += 1
                i = j
                continue
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            hits.append((line, "//"))
            nl = src.find("\n", i)
            if nl == -1:
                break
            i = nl
            continue
        if ch == "/" and i + 1 < n and src[i + 1] == "*":
            hits.append((line, "/*"))
            end = src.find("*/", i + 2)
            if end == -1:
                break
            line += src[i : end + 2].count("\n")
            i = end + 2
            continue
        i += 1
    return hits


def scan_python_comments(src: str) -> list[tuple[int, str]]:
    import io
    import tokenize

    hits: list[tuple[int, str]] = []
    for tok in tokenize.generate_tokens(io.StringIO(src).readline):
        if tok.type == tokenize.COMMENT:
            hits.append((tok.start[0], "#"))
    return hits


def check_zero_comments() -> list[str]:
    errors: list[str] = []
    for base in (ROOT / "crates", ROOT / "apps", ROOT / "scripts"):
        if not base.exists():
            continue
        for p in sorted(base.rglob("*")):
            if not p.is_file():
                continue
            if any(skip in p.parts for skip in ("node_modules", "dist", "target", ".git", "gen")):
                continue
            ext = p.suffix.lower()
            rel = str(p.relative_to(ROOT))
            text = p.read_text(encoding="utf-8", errors="ignore")
            hits: list[tuple[int, str]] = []
            if ext == ".rs":
                hits = scan_rust_comments(text)
            elif ext in (".ts", ".tsx", ".js", ".jsx", ".css"):
                hits = scan_c_style_comments(text)
            elif ext == ".html":
                hits = [(text[: m.start()].count("\n") + 1, "<!--") for m in re.finditer(r"<!--", text)]
            elif ext == ".py":
                hits = scan_python_comments(text)
            elif ext == ".nsh":
                hits = [
                    (idx, ";")
                    for idx, line in enumerate(text.splitlines(), 1)
                    if line.lstrip().startswith((";", "#"))
                ]
            if hits:
                errors.append(f"COMMENT {rel}: {hits[:5]}")
    return errors


def check_privacy() -> list[str]:
    errors: list[str] = []
    out = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"],
        cwd=str(ROOT),
        text=True,
    )
    files = [line.strip() for line in out.splitlines() if line.strip()]
    for rel in files:
        if rel.startswith("docs/research/"):
            errors.append(f"PRIVATE_RESEARCH_TRACKED: {rel}")
            continue
        if rel.startswith("apps/desktop-mobile/src-tauri/gen/"):
            errors.append(f"GENERATED_TAURI_ARTIFACT_TRACKED: {rel}")
            continue
        if rel.endswith((".lock", "pnpm-lock.yaml", ".png", ".ico", ".icns")):
            continue
        file_path = ROOT / rel
        if not file_path.is_file():
            continue
        txt = file_path.read_text(encoding="utf-8", errors="ignore")
        patterns = [
            (r"verdspair", re.I),
            (r"/Users/(?!alice|bob|dev|user|example|runner)", 0),
            (r"[A-Za-z]:\\Users\\(?!alice|bob|dev|user|example|runner)", re.I),
            (r"192\.168\.\d+\.\d+", 0),
            (r"(?:gho|ghp|ghs)_[A-Za-z0-9]{20,}", 0),
            (r"github_pat_[A-Za-z0-9_]{20,}", 0),
            (r"sk-[A-Za-z0-9]{20,}", 0),
            (r"-----BEGIN [A-Z ]*PRIVATE KEY-----\r?\n[A-Za-z0-9+/=]{24,}", 0),
        ]
        for pat, flags in patterns:
            for m in re.finditer(pat, txt, flags):
                line_no = txt[: m.start()].count("\n") + 1
                line_txt = txt.splitlines()[line_no - 1]
                if pat == r"verdspair" and "github.com/Verdspair/AgentLoom" in line_txt:
                    continue
                if pat == r"192\.168\.\d+\.\d+" and m.group(0) == "192.168.0.0" and "192.168.0.0/16" in line_txt:
                    continue
                if rel == "scripts/repo_check.py":
                    continue
                errors.append(f"PRIVACY {rel}:{line_no} matched {pat}")
    return errors


def main() -> int:
    errors = check_zero_comments() + check_privacy()
    if errors:
        for err in errors:
            print(err, file=sys.stderr)
        return 1
    print("repo_check: PASS (0 comments, 0 privacy leaks, docs/research ignored)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
