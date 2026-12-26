#!/usr/bin/env python3
"""Sign the newest dev and beta breadlock builds and publish pacman repos.

The key used here is only for test builds. The stable repository is signed
offline and is never touched by this script.
"""
import hashlib
import io
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import urllib.request
from pathlib import Path

REGISTRY = os.environ.get("REGISTRY", "https://git.breadway.dev/api/packages/Breadway/arch")
DEST = Path(os.environ.get("DEST", "/srv/breadway-dl"))
GNUPGHOME = os.environ.get("REPO_GNUPGHOME", str(Path.home() / ".secrets/breadway-test-repo-gnupg"))
IMAGE = os.environ.get("ARCH_IMAGE", "archlinux:latest")
KEEP = 5


def fetch(url):
    with urllib.request.urlopen(url, timeout=120) as response:
        return response.read()


def newest(group):
    """Return the fields of the most recently built breadlock in a group."""
    try:
        raw = fetch(f"{REGISTRY}/{group}/x86_64/{group}.db")
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise
    found = []
    with tarfile.open(fileobj=io.BytesIO(raw)) as db:
        for member in db.getmembers():
            if member.name.endswith("/desc"):
                blocks = db.extractfile(member).read().decode().split("\n\n")
                fields = {b.split("\n")[0].strip("%"): b.split("\n")[1] for b in blocks if "\n" in b}
                if fields.get("NAME") == "breadlock":
                    found.append(fields)
    return max(found, key=lambda f: int(f["BUILDDATE"]), default=None)


def sign(path):
    subprocess.run(["gpg", "--homedir", GNUPGHOME, "--batch", "--yes", "--detach-sign",
                    "--output", f"{path}.sig", str(path)], check=True)


def repo_add(work, repo, package):
    args = [f"{repo}.db.tar.gz"] + ([package] if package else [])
    if shutil.which("repo-add"):
        subprocess.run(["repo-add", "-q", *args], cwd=work, check=True)
    else:
        # The bare Arch image has no libarchive, which repo-add needs.
        env = dict(os.environ, BREAD_TASK_PREFIX="breadlock-repo-")
        # Root in the container: pacman cannot refresh its db as another user.
        subprocess.run(["docker", "run", "--rm",
                        "-v", f"{work}:/repo", "-w", "/repo", IMAGE, "bash", "-c",
                        "pacman -Sy --noconfirm libarchive >/dev/null 2>&1 && "
                        f"repo-add -q {' '.join(args)} && "
                        f"chown -R {os.getuid()}:{os.getgid()} /repo"], check=True, env=env)


def publish(track):
    fields = newest(f"breadlock-{track}")
    repo = f"breadway-{track}"
    target = DEST / f"arch-{track}" / "x86_64"
    if not fields:
        # No build yet: publish an empty signed repo so pacman -Sy stays clean.
        if (target / f"{repo}.db").exists():
            return
        target.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=target.parent) as temp:
            work = Path(temp)
            repo_add(work, repo, None)
            files = []
            for kind in ("db", "files"):
                archive = work / f"{repo}.{kind}.tar.gz"
                sign(archive)
                alias = work / f"{repo}.{kind}"
                alias.unlink()
                shutil.copy(archive, alias)
                shutil.copy(f"{archive}.sig", f"{alias.name}.sig")
                files += [alias.name, f"{alias.name}.sig"]
            for file in files:
                (work / file).chmod(0o644)
                os.replace(work / file, target / file)
        print(f"published empty {repo}", flush=True)
        return
    name = fields["FILENAME"]
    if Path(name).name != name or not name.startswith("breadlock-"):
        raise ValueError(f"unexpected filename {name!r}")
    target.mkdir(parents=True, exist_ok=True)
    if (target / name).exists() and (target / f"{repo}.db").exists():
        return
    with tempfile.TemporaryDirectory(dir=target.parent) as temp:
        work = Path(temp)
        package = work / name
        package.write_bytes(fetch(f"{REGISTRY}/breadlock-{track}/x86_64/{name}"))
        if hashlib.sha256(package.read_bytes()).hexdigest() != fields["SHA256SUM"]:
            raise ValueError(f"checksum mismatch for {name}")
        info = subprocess.run(["tar", "-xOf", str(package), ".PKGINFO"], check=True,
                              capture_output=True, text=True).stdout.splitlines()
        # The key is trusted by pacman, so it must never sign another package name.
        if "pkgname = breadlock" not in info or any(l.startswith(("replaces", "provides")) for l in info):
            raise ValueError(f"refusing to sign {name}: not a plain breadlock package")
        sign(package)
        repo_add(work, repo, name)
        files = [name, f"{name}.sig"]
        for kind in ("db", "files"):
            archive = work / f"{repo}.{kind}.tar.gz"
            sign(archive)
            alias = work / f"{repo}.{kind}"
            alias.unlink()
            shutil.copy(archive, alias)
            shutil.copy(f"{archive}.sig", f"{alias}.sig")
            files += [alias.name, f"{alias.name}.sig"]
        for file in files:
            (work / file).chmod(0o644)
            os.replace(work / file, target / file)
    packages = sorted(target.glob("breadlock-*.pkg.tar.zst"), key=lambda p: p.stat().st_mtime)
    for old in packages[:-KEEP]:
        old.unlink()
        Path(f"{old}.sig").unlink(missing_ok=True)
    print(f"published {name} to {repo}", flush=True)


if __name__ == "__main__":
    failed = False
    for track in ("dev", "beta"):
        try:
            publish(track)
        except Exception as error:
            print(f"ERROR {track}: {error}", file=sys.stderr, flush=True)
            failed = True
    sys.exit(failed)
