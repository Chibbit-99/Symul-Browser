#!/usr/bin/python3 -I
"""Install the small Symul shortcut, then fetch its browser only on first use."""

import fcntl
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import socket
import stat
import subprocess
import sys
import tempfile
import threading
import time
from contextlib import contextmanager
from email.utils import parsedate_to_datetime
from http.client import HTTPException
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

REPO = "Chibbit-99/Symul-Browser"
API = f"https://api.github.com/repos/{REPO}"
DOWNLOAD = f"https://github.com/{REPO}/releases/download/"
CDNS = {"release-assets.githubusercontent.com", "objects.githubusercontent.com"}
VERSION = r"(?:0|[1-9][0-9]{0,8})"
TAG = re.compile(rf"v({VERSION}\.{VERSION}\.{VERSION})-debian13-x64")
COMMIT = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"sha256:[0-9a-f]{64}")
BOOTSTRAP = "symul-first-use.py"
NATIVE = "symul-launcher"
DESKTOP = "org.symul.BrowserUser.desktop"
PENDING = "first-use-receipt.json"
SMALL = 128 * 1024


def need(condition, message):
    if not condition:
        raise ValueError(message)


def paths():
    need((platform.system(), platform.machine()) == ("Linux", "x86_64")
         and os.getuid() != 0 and os.getuid() == os.geteuid() and os.getgid() == os.getegid(),
         "Run as a normal Debian 13 x86-64 user, not sudo.")
    distro = platform.freedesktop_os_release()
    need((distro.get("ID"), distro.get("VERSION_ID")) == ("debian", "13"),
         "Symul's launcher currently targets Debian 13 x86-64.")
    home = Path.home().resolve(strict=True)
    info = home.stat()
    need(home.is_dir() and info.st_uid == os.getuid() and info.st_mode & 0o022 == 0,
         "Expected an owned, non-shared home directory.")
    data = Path(os.environ.get("XDG_DATA_HOME") or home / ".local/share")
    need(data.is_absolute(), "Use an absolute XDG data directory.")
    data.mkdir(mode=0o700, parents=True, exist_ok=True)
    data = data.resolve(strict=True)
    info = data.stat()
    need(data.is_dir() and info.st_uid == os.getuid() and info.st_mode & 0o022 == 0
         and not any(char.isspace() or char in ":%" for char in str(data)),
         "Expected owned, non-shared XDG data without spaces, colons or percent signs.")
    root = data / "symul"
    root.mkdir(mode=0o700, exist_ok=True)
    info = root.lstat()
    need(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid()
         and stat.S_IMODE(info.st_mode) == 0o700, "Expected a private mode-0700 Symul directory.")
    return home, root, data / "applications" / DESKTOP


def regular(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    need(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
         and info.st_nlink == 1 and info.st_mode & 0o022 == 0,
         f"Unexpected file at {path.name}; nothing was replaced.")
    return info


def read_small(path):
    if regular(path) is None:
        return None
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        raw = stream.read(SMALL + 1)
    need(len(raw) <= SMALL, f"Oversized local file: {path.name}.")
    return raw


def write_new(path, content):
    with tempfile.NamedTemporaryFile(dir=path.parent) as staged:
        staged.write(content)
        staged.flush()
        os.fsync(staged.fileno())
        os.link(staged.name, path, follow_symlinks=False)
    descriptor = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


@contextmanager
def first_use_lock(root):
    flags = os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC
    with os.fdopen(os.open(root / ".first-use.lock", flags, 0o600), "r+b") as lock:
        info = os.fstat(lock.fileno())
        need(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_nlink == 1
             and stat.S_IMODE(info.st_mode) == 0o600, "Unexpected first-use lock file.")
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError("Another Symul launcher window is preparing the browser.") from None
        yield


def existing(root):
    # Neither a surprising symlink nor an incomplete selection may initiate a download.
    selected = regular(root / "installed-selection")
    first = regular(root / "first-build")
    if selected is None and first is None:
        return None
    launcher = root / NATIVE
    need(regular(launcher) is not None and os.access(launcher, os.X_OK),
         "An existing Symul selection has no usable native launcher. Recover it separately.")
    return launcher


def desktop_entry(bootstrap):
    raw = str(bootstrap)
    need(not any(ord(char) < 32 or ord(char) == 127 for char in raw), "Unsafe desktop path.")
    command = raw.replace("\\", "\\\\\\\\").replace("%", "%%")
    for char in ('"', '$', '\x60'):
        command = command.replace(char, "\\\\" + char)
    exec_line = f'/usr/bin/python3 -BI "{command}" open'
    return ("[Desktop Entry]\nType=Application\nName=Symul Browser\n"
            f"Exec={exec_line}\nIcon=web-browser\nTerminal=true\nCategories=Network;WebBrowser;\n"
            "Actions=Prerelease;\n\n[Desktop Action Prerelease]\n"
            f"Name=Install prerelease (unstable)\nExec={exec_line} --prerelease\n").encode()


def setup(source):
    _, root, desktop = paths()
    with first_use_lock(root):
        if existing(root) is not None:
            print("Symul already has a browser selection. No files or shortcut were replaced.")
            return
        target = root / BOOTSTRAP
        data = read_small(source)
        need(data, "The local first-use launcher source is missing.")
        entry = desktop_entry(target)
        desktop.parent.mkdir(mode=0o700, exist_ok=True)
        info = desktop.parent.lstat()
        need(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid() and info.st_mode & 0o022 == 0,
             "Expected an owned, non-shared applications directory.")
        old_target, old_entry = read_small(target), read_small(desktop)
        need(old_target in (None, data) and old_entry in (None, entry),
             "A launcher or shortcut already exists with different contents. Nothing was replaced.")
        if old_target is None:
            write_new(target, data)
        if old_entry is None:
            write_new(desktop, entry)
    print("Launcher installed. Open Symul Browser from Applications to download the browser.")


class AssetRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        next_url = urlsplit(newurl)
        need((req.full_url.startswith(DOWNLOAD) or req.host in CDNS)
             and next_url.scheme == "https" and next_url.netloc in CDNS and not next_url.fragment,
             "Unexpected GitHub release redirect.")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def get(url):
    return build_opener(ProxyHandler({}), AssetRedirect()).open(
        Request(url, headers={"User-Agent": "Symul-Debian-First-Use/1"}), timeout=30,
    )


def unique(pairs):
    result = {}
    for key, value in pairs:
        need(key not in result, "Duplicate release metadata key.")
        result[key] = value
    return result


def decode(raw):
    return json.loads(raw, object_pairs_hook=unique)


def release_api_stage(path):
    if path.startswith("/releases?"):
        return "release-list-api"
    if path.startswith("/releases/tags/"):
        return "release-tag-api"
    if path.startswith("/git/ref/tags/"):
        return "release-tag-ref-api"
    return "release-other-api"


def release_asset_stage(name):
    if name == "linux-universal.json":
        return "release-manifest-asset"
    if re.fullmatch(r"ubuntu-2[46]\.04-producer\.json", name):
        return "release-producer-asset"
    if re.fullmatch(r"ubuntu-2[46]\.04-acceptance\.json", name):
        return "release-acceptance-asset"
    if re.fullmatch(r"symul-[0-9.]+-ubuntu-2[46]\.04-amd64\.deb", name):
        return "release-package-asset"
    return "release-other-asset"


def release_http_error(stage, error, *, now=None):
    """Report selected, bounded HTTP facts, never an error URL or raw headers."""
    if stage not in {"release-list-api", "release-tag-api", "release-tag-ref-api", "release-other-api",
                     "release-manifest-asset", "release-producer-asset", "release-acceptance-asset",
                     "release-package-asset", "release-other-asset"}:
        stage = "release-request"
    headers = error.headers or {}
    status = error.code if type(error.code) is int and 100 <= error.code <= 599 else 500
    now = int(time.time() if now is None else now)
    limit = 24 * 60 * 60

    def seconds(value):
        return int(value) if isinstance(value, str) and re.fullmatch(r"[0-9]{1,10}", value) else None

    retry = headers.get("Retry-After")
    wait = seconds(retry)
    if wait is None and isinstance(retry, str) and len(retry) <= 64:
        try:
            date = parsedate_to_datetime(retry)
            if date.tzinfo is not None:
                wait = int(date.timestamp()) - now
        except (TypeError, ValueError, OverflowError, OSError):
            pass
    wait = wait if wait is not None and 0 <= wait <= limit else None

    if status in (403, 429) and stage.endswith("-api") and headers.get("X-RateLimit-Remaining") == "0":
        classification = "rate-limit-primary"
        if wait is None:
            reset = seconds(headers.get("X-RateLimit-Reset"))
            if reset is not None and 0 <= reset - now <= limit:
                wait = reset - now
    elif status == 429:
        classification = "rate-limited"
    elif status in (403, 503) and wait is not None:
        classification = "retry-after-requested"
    elif status == 403:
        classification = "forbidden-unclassified"
    else:
        classification = "http-failure"

    message = f"HTTP Error {status}: {stage} ({classification})."
    if classification in ("rate-limit-primary", "rate-limited", "retry-after-requested"):
        message += " Try again later." if wait is None else f" Wait {max(1, wait)} seconds before trying again."
    return ValueError(message)


def api(path):
    try:
        with get(API + path) as response:
            raw = response.read(1024 * 1024 + 1)
    except HTTPError as error:
        raise release_http_error(release_api_stage(path), error) from None
    need(len(raw) <= 1024 * 1024, "Oversized GitHub response.")
    return decode(raw)


def release_identity(info, prerelease):
    need(isinstance(info, dict) and info.get("draft") is False
         and info.get("prerelease") is prerelease and isinstance(info.get("published_at"), str)
         and info["published_at"] and type(info.get("id")) is int and info["id"] > 0,
         "Expected a published release in the selected channel.")
    tag = info.get("tag_name")
    match = TAG.fullmatch(tag) if isinstance(tag, str) else None
    need(match, "Unexpected Debian 13 release tag.")
    return tag, match[1]


def latest_release(prerelease):
    versions = {}
    for page in range(1, 11):
        releases = api(f"/releases?per_page=100&page={page}")
        need(isinstance(releases, list) and len(releases) <= 100, "Invalid release list.")
        for info in releases:
            need(isinstance(info, dict), "Invalid release record.")
            tag = info.get("tag_name")
            if (isinstance(tag, str) and TAG.fullmatch(tag)
                    and info.get("draft") is False and info.get("prerelease") is prerelease):
                _, version = release_identity(info, prerelease)
                key = tuple(map(int, version.split(".")))
                need(key not in versions, "Conflicting Debian release versions.")
                versions[key] = (tag, info["id"])
        if len(releases) < 100:
            break
    else:
        raise ValueError("Release listing exceeds the safe scan limit; nothing was downloaded.")
    need(versions, "No published Debian 13 x86-64 release in this channel.")
    return versions[max(versions)]


def asset(release, tag, name, limit):
    assets = release.get("assets")
    need(isinstance(assets, list) and len(assets) <= 64
         and all(isinstance(item, dict) for item in assets), "Invalid release asset list.")
    matches = [item for item in assets if item.get("name") == name]
    need(len(matches) == 1, f"Expected exactly one release asset named {name}.")
    record = matches[0]
    size, digest = record.get("size"), record.get("digest")
    url = DOWNLOAD + tag + "/" + name
    need(record.get("state") == "uploaded" and record.get("browser_download_url") == url
         and type(size) is int and 0 < size <= limit and isinstance(digest, str)
         and DIGEST.fullmatch(digest), f"Invalid GitHub asset metadata for {name}.")
    return url, size, digest


class DownloadCancelled(Exception):
    """A browser payload download stopped at the user's request."""


def check_download_cancelled(cancelled):
    if cancelled is not None and cancelled.is_set():
        raise DownloadCancelled()


@contextmanager
def interruptible_body(response, cancelled):
    if cancelled is None:
        yield
        return

    # Shut down only this already-established response. Closing the buffered
    # HTTPResponse in another thread could wait for its reader lock. A
    # duplicate socket descriptor interrupts a blocked HTTP/TLS body read
    # without touching urllib internals or waiting for its idle timeout.
    check_download_cancelled(cancelled)
    # fromfd owns its own descriptor; the family hint is unused by shutdown.
    with socket.fromfd(response.fileno(), socket.AF_INET, socket.SOCK_STREAM) as channel:
        finished = threading.Event()

        def interrupt():
            while not finished.is_set():
                if cancelled.wait(0.05):
                    try:
                        if not finished.is_set():
                            channel.shutdown(socket.SHUT_RDWR)
                    except OSError:
                        pass  # The exact response may already have closed.
                    return

        watcher = threading.Thread(target=interrupt, name="symul-download-cancel")
        watcher.start()
        try:
            yield
        finally:
            finished.set()
            watcher.join()


def download(info, target, *, on_bytes=None, cancelled=None):
    url, size, digest = info
    check_download_cancelled(cancelled)
    if on_bytes is None:
        print(f"Downloading {target.name} ({(size + 1023) // 1024:,} KiB)…", flush=True)
    else:
        on_bytes(0, size)
    sha, total = hashlib.sha256(), 0
    try:
        try:
            response = get(url)
        except (OSError, HTTPException):
            check_download_cancelled(cancelled)
            raise
        with response, interruptible_body(response, cancelled), target.open("xb") as stream:
            while True:
                check_download_cancelled(cancelled)
                try:
                    block = response.read(1024 * 1024)
                except (OSError, HTTPException):
                    check_download_cancelled(cancelled)
                    raise
                check_download_cancelled(cancelled)
                if not block:
                    break
                total += len(block)
                need(total <= size, f"Download exceeded declared size: {target.name}.")
                sha.update(block)
                stream.write(block)
                if on_bytes is not None:
                    on_bytes(total, size)
    except HTTPError as error:
        check_download_cancelled(cancelled)
        raise release_http_error(release_asset_stage(target.name), error) from None
    check_download_cancelled(cancelled)
    need(total == size and "sha256:" + sha.hexdigest() == digest,
         f"Size or SHA-256 mismatch: {target.name}.")


def confirm_preview(tag):
    print(f"Warning: {tag} is an unstable prerelease and may lose data or fail to launch.",
          flush=True)
    need(sys.stdin.isatty() and input("Type PRERELEASE to continue: ") == "PRERELEASE",
         "Prerelease installation was cancelled. No release assets were downloaded.")


def stage(home, root, prerelease):
    receipt_path = root / PENDING
    raw = read_small(receipt_path)
    previous = decode(raw) if raw is not None else None
    if raw is None:
        need(not any(os.path.lexists(root / name) for name in (NATIVE, "versions", "profiles")),
             "Found incomplete or existing browser data without a first-use receipt. Nothing changed.")
        tag, release_id = latest_release(prerelease)
    else:
        need(isinstance(previous, dict) and previous.get("prerelease") is prerelease
             and isinstance(previous.get("tag"), str) and TAG.fullmatch(previous["tag"])
             and type(previous.get("release_id")) is int and previous["release_id"] > 0,
             "An unfinished first-use install must retry through its original release channel.")
        tag, release_id = previous["tag"], previous["release_id"]
    release = api(f"/releases/tags/{tag}")
    actual_tag, version = release_identity(release, prerelease)
    need(actual_tag == tag and release["id"] == release_id, "GitHub release identity changed.")
    if prerelease:
        confirm_preview(tag)
    with tempfile.TemporaryDirectory(prefix=".symul-first-use-", dir=home) as work:
        folder = Path(work)
        build_info = asset(release, tag, "build.json", SMALL)
        if previous is not None:
            need(previous.get("build_digest") == build_info[2], "The pinned build metadata changed.")
        download(build_info, folder / "build.json")
        build = decode((folder / "build.json").read_bytes())
        need(isinstance(build, dict), "Malformed build metadata.")
        commit = build.get("commit")
        need(type(build.get("schema")) is int and build["schema"] == 1
             and (build.get("version"), build.get("platform"), build.get("architecture"),
                  build.get("mode")) == (version, "debian-13", "x86_64", "manual")
             and isinstance(commit, str) and COMMIT.fullmatch(commit),
             "The authenticated build does not match this Debian release.")
        tag_ref = api(f"/git/ref/tags/{tag}")
        target = tag_ref.get("object") if isinstance(tag_ref, dict) else None
        need(isinstance(target, dict) and tag_ref.get("ref") == f"refs/tags/{tag}"
             and target.get("type") == "commit" and target.get("sha") == commit,
             "The exact GitHub release tag does not identify the authenticated build commit.")
        archive = f"symul-{version}-linux-x86_64-{commit[:12]}.tar.gz"
        bootstrap_info = asset(release, tag, "install.sh", 1024**2)
        launcher_info = asset(release, tag, NATIVE, 64 * 1024**2)
        archive_info = asset(release, tag, archive, 3 * 1024**3)
        receipt = {"tag": tag, "release_id": release_id, "prerelease": prerelease, "commit": commit,
                   "build_digest": build_info[2], "bootstrap_digest": bootstrap_info[2],
                   "launcher_digest": launcher_info[2], "archive_digest": archive_info[2]}
        need(previous is None or previous == receipt, "The pinned installation assets changed.")
        for name, info in (("install.sh", bootstrap_info), (NATIVE, launcher_info),
                           (archive, archive_info)):
            download(info, folder / name)
        # A separate stock install may have completed during the downloads.
        launcher = existing(root)
        if launcher is not None:
            return launcher
        if previous is None:
            write_new(receipt_path, json.dumps(receipt, sort_keys=True).encode())
        print("Verified release bytes. Installing Symul for this user…", flush=True)
        subprocess.run(
            ["/bin/sh", str(folder / "install.sh"), "install", "--archive", str(folder / archive),
             "--sha256", archive_info[2][7:], "--source-commit", commit, "--launcher",
             str(folder / NATIVE), "--launcher-sha256", launcher_info[2][7:]],
            stdin=subprocess.DEVNULL, check=True,
        )
        launcher = existing(root)
        need(launcher is not None, "Stock installer did not record a launcher and first build.")
    return launcher


def choose_channel():
    need(sys.stdin.isatty(), "Open Symul Browser from Applications to choose a release.")
    print("Symul download channel:\n  1. Stable (default)\n  2. Prerelease (unstable)\n  Q. Cancel",
          flush=True)
    choice = input("Choose a channel [1]: ").strip().lower()
    need(choice in ("", "1", "2"), "Installation cancelled. No release assets were downloaded.")
    return choice == "2"


def open_browser(prerelease, source):
    home, root, _ = paths()
    need(source == root / BOOTSTRAP and regular(source) is not None,
         "Open the installed Symul Browser launcher from Applications.")
    with first_use_lock(root):
        launcher = existing(root)
        if launcher is not None:
            need(not prerelease, "Symul already has a browser selection; prerelease did not replace it.")
        else:
            launcher = stage(home, root, prerelease or choose_channel())
    # The stock launcher takes its own directory lock and verifies browser readiness.
    subprocess.run([str(launcher), "--installed"], check=True)


def main():
    args = sys.argv[1:]
    os.umask(0o077)
    try:
        if args == ["setup"]:
            setup(Path(__file__).resolve(strict=True))
        elif args in (["open"], ["open", "--prerelease"]):
            open_browser("--prerelease" in args, Path(__file__).resolve(strict=True))
        else:
            raise ValueError("Usage: symul-first-use.py setup | open [--prerelease]")
    except HTTPError as error:
        raise ValueError(f"GitHub release lookup/download failed (HTTP {error.code}).") from None


if __name__ == "__main__":
    try:
        main()
    except (OSError, URLError, ValueError, EOFError, subprocess.CalledProcessError) as error:
        print(f"Symul launcher stopped: {error}", file=sys.stderr)
        if sys.argv[1:2] == ["open"] and sys.stdin.isatty():
            try:
                input("Press Enter to close.")
            except (EOFError, KeyboardInterrupt):
                pass
        sys.exit(1)
