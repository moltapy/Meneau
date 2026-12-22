"""Shared workspace layout, dependency normalization, and fingerprinting helpers."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CRATES = ["meneau-" + n for n in "config core i18n text theme ui render window".split()] + ["meneau"]
RELEASE_ORDER = list(CRATES)
DOC_PAGES = """index guide/why-meneau guide/getting-started guide/views guide/reactivity
guide/layout guide/input guide/windows-tasks components/basic components/text
components/containers components/navigation advanced/extensions advanced/controlled-document
advanced/theme-i18n advanced/devtools advanced/testing advanced/automation advanced/asset-reload
api/crates api/prelude api/rustdoc cookbook/ide-layout cookbook/language-switching
cookbook/paint-only""".split()


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def atomic(path, obj):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        try:
            tmp.write((json.dumps(obj, sort_keys=True, indent=2, allow_nan=False) + "\n").encode())
            tmp.close()
            os.replace(tmp.name, path)
        finally:
            tmp.close()
            Path(tmp.name).unlink(missing_ok=True)


def _identity(items):
    return hashlib.sha256(json.dumps(items, separators=(",", ":")).encode()).hexdigest()


def production_fingerprint(root=ROOT):
    root = Path(root)
    paths = {"Cargo.toml", "Cargo.lock"}
    for crate in CRATES:
        package = root / "crates" / crate
        paths.add(f"crates/{crate}/Cargo.toml")
        paths.update(p.relative_to(root).as_posix() for p in (package / "src").rglob("*") if p.is_file())
    return _identity([
        (name, hashlib.sha256((root / name).read_bytes().replace(b"\r\n", b"\n")).hexdigest())
        for name in sorted(paths)
    ])


def dependency_table(manifest, workspace):
    """Expand inherited fields. Path-only dev dependencies disappear on publication."""
    result = {}
    sections = [("", manifest), *manifest.get("target", {}).items()]
    for target, table in sections:
        for kind in ("dependencies", "build-dependencies", "dev-dependencies"):
            for name, item in table.get(kind, {}).items():
                item = {"version": item} if isinstance(item, str) else item
                parent = workspace[name] if item.get("workspace") else {}
                if isinstance(parent, str):
                    parent = {"version": parent}
                dep = parent | item
                if kind == "dev-dependencies" and "path" in dep and "version" not in dep:
                    continue
                features = set(parent.get("features", [])) | set(item.get("features", []))
                require(dep.get("version") and not {"git", "registry", "registry-index"} & dep.keys(),
                        f"non-registry dependency: {name}")
                result[target, kind, name] = (
                    dep["version"],
                    dep.get("package", name),
                    dep.get("optional", False),
                    dep.get("default-features", True),
                    sorted(features),
                )
    return result


@contextmanager
def exclusive(lock_path=None):
    """Acquire a non-blocking OS lock released automatically when the process exits."""
    path = Path(lock_path) if lock_path is not None else ROOT / "target/workspace-exclusive.lock"
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a+b") as handle:
        handle.seek(0)
        if os.name == "nt":
            import msvcrt
            msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        handle.truncate(0)
        handle.write(b"#" + str(os.getpid()).encode())
        handle.flush()
        try:
            yield
        finally:
            handle.truncate(0)
