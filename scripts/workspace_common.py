"""Shared workspace layout, dependency normalization, and fingerprinting helpers."""
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
PUBLIC_RELEASE = ROOT / "scripts/public_release.json"
CRATES = ["meneau-" + n for n in "config core i18n text theme render window kernel editor view widgets devtools test".split()] + ["meneau"]
PUBLIC_CRATES = list(CRATES)
ARCHIVE_CRATES = ["meneau-" + n for n in "config core i18n text theme ui render window".split()] + ["meneau"]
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


def workspace_version(root=ROOT) -> str:
    manifest = tomllib.loads((Path(root) / "Cargo.toml").read_text(encoding="utf-8"))
    version = manifest.get("workspace", {}).get("package", {}).get("version")
    require(isinstance(version, str) and bool(re.fullmatch(r"\d+\.\d+\.\d+", version)),
            f"invalid workspace version {version!r}")
    return version


def validate_public_release(data: dict) -> dict:
    require(isinstance(data, dict), "public_release.json must be a JSON object")
    require(type(data.get("schema_version")) is int and data["schema_version"] == 1,
            "invalid public_release.json schema_version")
    version = data.get("version")
    require(isinstance(version, str) and bool(re.fullmatch(r"\d+\.\d+\.\d+", version)),
            f"invalid public_release.json version {version!r}")
    require(data.get("tag") == f"v{version}", "public_release.json tag drift")
    commit = data.get("commit")
    head_ok = commit == "HEAD" and version == workspace_version()
    sha_ok = isinstance(commit, str) and bool(re.fullmatch(r"[0-9a-f]{40}", commit)) and len(set(commit)) >= 4
    require(head_ok or sha_ok, "invalid public_release.json commit")
    rust_ver = data.get("rust_version")
    require(isinstance(rust_ver, str) and bool(re.fullmatch(r"\d+\.\d+(?:\.\d+)?", rust_ver)),
            "invalid public_release.json rust_version")
    date_rel = data.get("date_released")
    require(isinstance(date_rel, str) and bool(re.fullmatch(r"\d{4}-\d{2}-\d{2}", date_rel)),
            "invalid public_release.json date_released")
    return data


def public_release(path=None) -> dict:
    target = Path(path) if path is not None else PUBLIC_RELEASE
    return validate_public_release(json.loads(target.read_text(encoding="utf-8")))


def public_version(path=None) -> str:
    return public_release(path)["version"]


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


def public_crate_file(name, filename):
    """Read the released source even when the workspace has moved to a new API."""
    release = public_release()
    path = f"crates/{name}/{filename}"
    if release["version"] == workspace_version():
        return (ROOT / path).read_text(encoding="utf-8")
    return subprocess.check_output(["git", "show", f"{release['commit']}:{path}"], cwd=ROOT, encoding="utf-8")


def archive_release():
    return public_release(ROOT / "scripts/archive_031.json")


def archive_features(name):
    path = f"crates/{name}/Cargo.toml"
    ref = archive_release()["commit"]
    manifest = subprocess.check_output(["git", "show", f"{ref}:{path}"], cwd=ROOT, encoding="utf8")
    return tomllib.loads(manifest).get("features", {})


def public_features(name):
    return tomllib.loads(public_crate_file(name, "Cargo.toml")).get("features", {})
