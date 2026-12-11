"""Read-only native-install witness for the managed Ubuntu sandbox.

Call from the real desktop fixture after its loopback renderer is live. A
nonzero/hidden/mismatched observation is not sandbox evidence. No privileged
observer, process mutation, caller-provided proc root or sandbox fallback.
"""

import os
from pathlib import Path
import re
import stat

_PROC = Path("/proc")
_BROWSER_PATH = re.compile(r"/usr/lib/symul/versions/([a-f0-9]{40})/symul\Z")
_LIMIT = 128


def _assert(condition, message):
    if not condition:
        raise AssertionError(message)


def _stat(pid):
    # The executable comm field can legally contain whitespace or ')'.
    line = (_PROC / str(pid) / "stat").read_text()
    fields = line.rsplit(")", 1)[1].split()
    return int(fields[1]), int(fields[19])


def _child_pids(pid):
    children = set()
    for thread in (_PROC / str(pid) / "task").iterdir():
        try:
            raw = (thread / "children").read_text()
        except (FileNotFoundError, ProcessLookupError):
            continue
        children.update(int(value) for value in raw.split())
        _assert(len(children) <= _LIMIT, "CEF witness observed too many direct children")
    return children


def _descendants(root):
    parents = {root: None}
    todo = [root]
    while todo:
        pid = todo.pop()
        try:
            children = _child_pids(pid)
        except (FileNotFoundError, ProcessLookupError):
            continue
        for child in children:
            if child in parents:
                continue
            parents[child] = pid
            todo.append(child)
            _assert(len(parents) <= _LIMIT, "CEF witness exceeded the bounded owned process tree")
    return parents


def _role(pid):
    raw = (_PROC / str(pid) / "cmdline").read_bytes()
    # Chromium may put the role in argv[1] or combine executable+role in argv[0].
    # Do not use /proc/PID/comm as fallback: pinned Linux PlatformThreadBase::SetName
    # skips PR_SET_NAME for a thread-group leader, including RendererMain.
    args = raw.split(b"\0")
    tokens = args[:2] + args[0].split(b" ", 2)[:2]
    if b"--type=renderer" in tokens:
        return "renderer"
    if b"--type=zygote" in tokens:
        return "zygote"
    return "other"


def _security(pid, uid, exe, label, exe_identity, *, zygote=False):
    proc = _PROC / str(pid)
    actual = (proc / "exe").stat()
    identity = os.major(actual.st_dev), os.minor(actual.st_dev), actual.st_ino
    _assert(os.readlink(proc / "exe") == str(exe) and identity == exe_identity,
            f"Process {pid} does not execute the approved browser inode")
    # Prefer the named LSM attribute. Never treat an unreadable attribute as success.
    label_path = proc / "attr/apparmor/current"
    try:
        actual_label = label_path.read_text().rstrip("\0\r\n")
    except FileNotFoundError:
        actual_label = (proc / "attr/current").read_text().rstrip("\0\r\n")
    _assert(actual_label == f"{label} (enforce)", f"Process {pid} is not in the expected enforced profile")
    fields = dict(
        line.split(":", 1) for line in (proc / "status").read_text().splitlines() if ":" in line
    )
    configured_uids = fields["Uid"].split()
    _assert(configured_uids == [str(uid)] * 4, f"Process {pid} is not the ordinary desktop account")
    # The pinned CEF zygote may retain SYS_ADMIN *inside its new user namespace*.
    # That does not allow the top-level desktop process or renderer host capabilities.
    allowed = (1 << 21) if zygote else 0
    _assert(all(int(fields[name].strip(), 16) & ~allowed == 0 for name in ("CapEff", "CapPrm"))
            and int(fields["CapAmb"].strip(), 16) == 0,
            f"Process {pid} has unexpected ordinary-context capabilities")
    command = (proc / "cmdline").read_bytes().replace(b"\0", b" ").split()
    switches = {arg.split(b"=", 1)[0] for arg in command}
    _assert(not switches.intersection({
        b"--no-sandbox", b"--disable-seccomp-filter-sandbox", b"--disable-namespace-sandbox",
        b"--no-zygote-sandbox", b"--single-process",
    }), f"Process {pid} contains a prohibited sandbox override")
    return {
        "label": actual_label,
        "uid": uid,
        "seccomp": int(fields["Seccomp"]),
        "no_new_privs": int(fields["NoNewPrivs"]),
        "filters": int(fields["Seccomp_filters"]),
        "user_ns": os.readlink(proc / "ns/user"),
        "pid_ns": os.readlink(proc / "ns/pid"),
    }


def _cef_map(pid, expected, cef):
    matches = 0
    for line in (_PROC / str(pid) / "maps").read_text().splitlines():
        parts = line.split(maxsplit=5)
        if len(parts) != 6:
            continue
        _, access, _, dev, inode, path = parts
        if "x" not in access or not path.removesuffix(" (deleted)").endswith("/libcef.so"):
            continue
        major, minor = (int(value, 16) for value in dev.split(":", 1))
        _assert(path == str(cef) and (major, minor, int(inode)) == expected,
                f"Process {pid} maps an unapproved CEF executable inode")
        matches += 1
    _assert(matches > 0, f"Process {pid} has no executable mapping of the approved CEF")
    return str(cef)


def _load(target):
    info = target.lstat()
    _assert(stat.S_ISREG(info.st_mode) and info.st_uid == 0 and info.st_gid == 0
            and info.st_mode & 0o6022 == 0, f"Expected a protected package file: {target}")
    return os.major(info.st_dev), os.minor(info.st_dev), info.st_ino


def _sandbox_settings():
    paths = {
        "apparmor_enabled": Path("/sys/module/apparmor/parameters/enabled"),
        "restricted_userns": Path("/proc/sys/kernel/apparmor_restrict_unprivileged_userns"),
        "kernel_userns": Path("/proc/sys/kernel/unprivileged_userns_clone"),
    }
    live = {name: path.read_text().strip() for name, path in paths.items()}
    _assert(live == {"apparmor_enabled": "Y", "restricted_userns": "1", "kernel_userns": "1"},
            "Stock Ubuntu AppArmor namespace settings were not observed")
    return live


def capture_process_witness(browser_pid: int, expected_browser: Path, expected_cef: Path,
                            expected_label: str) -> dict:
    """Return bounded positive evidence or raise an explicit, non-qualifying error."""
    uid = os.getuid()
    _assert(uid > 0 and uid == os.geteuid(), "The desktop witness runs as the ordinary account")
    match = _BROWSER_PATH.fullmatch(str(expected_browser))
    _assert(match is not None and expected_cef == expected_browser.parent / "cef/libcef.so"
            and expected_label == f"symul-managed-{match[1]}",
            "Managed profile and selected fixed CEF/browser paths do not match")
    _assert(type(browser_pid) is int and browser_pid > 0, "Need the actual browser PID")
    try:
        settings = _sandbox_settings()
        binary_identity = _load(expected_browser)
        cef_identity = _load(expected_cef)
        _assert(expected_browser.resolve(strict=True) == expected_browser
                and expected_cef.resolve(strict=True) == expected_cef,
                "The managed program or cohort resolves through a symlink")
        for parent in expected_cef.parents:
            info = parent.lstat()
            _assert(stat.S_ISDIR(info.st_mode) and info.st_uid == 0 and info.st_gid == 0
                    and info.st_mode & 0o022 == 0, "Managed CEF has a writable or unowned ancestor")
        main_parent, main_start = _stat(browser_pid)
        main = _security(browser_pid, uid, expected_browser, expected_label, binary_identity)
        main["pid"] = browser_pid
        main["start_tick"] = main_start
        main["libcef"] = _cef_map(browser_pid, cef_identity, expected_cef)
        parents = _descendants(browser_pid)
        exited = 0
        roles = {"renderer": 0, "zygote": 0, "other": 0}
        for renderer, claimed_parent in sorted(parents.items()):
            if claimed_parent is None:
                continue
            try:
                renderer_identity = _stat(renderer)
                role = _role(renderer)
                roles[role] += 1
                if role != "renderer":
                    continue
                before = []
                node = renderer
                while node != browser_pid:
                    parent, start = _stat(node)
                    _assert(parent == parents[node], "CEF child ancestry changed during sampling")
                    before.append((node, parent, start))
                    node = parent
                _assert(tuple(before[0][1:]) == renderer_identity,
                        "Renderer PID was reused during role discovery")
                _assert(len(before) >= 2, "Renderer was not observed behind an owned CEF zygote")
                zygote = before[-1][0]
                _assert(_role(zygote) == "zygote", "Missing attributable CEF zygote")
                zygote_security = _security(zygote, uid, expected_browser, expected_label,
                                            binary_identity, zygote=True)
                _assert(zygote_security["user_ns"] != main["user_ns"]
                        and zygote_security["pid_ns"] != main["pid_ns"],
                        "Observed zygote did not prove its own user/PID namespaces")
                zygote_security.update({"pid": zygote, "start_tick": before[-1][2]})
                zygote_security["libcef"] = _cef_map(zygote, cef_identity, expected_cef)
                child = _security(renderer, uid, expected_browser, expected_label, binary_identity)
                child.update({"pid": renderer, "start_tick": before[0][2]})
                child["libcef"] = _cef_map(renderer, cef_identity, expected_cef)
                _assert(child["seccomp"] == 2 and child["no_new_privs"] == 1
                        and child["filters"] > main["filters"]
                        and child["user_ns"] != main["user_ns"] and child["pid_ns"] != main["pid_ns"],
                        "Observed renderer did not prove user/PID namespaces and seccomp")
                _assert(_role(renderer) == "renderer" and _role(zygote) == "zygote"
                        and _stat(browser_pid) == (main_parent, main_start)
                        and all(_stat(pid) == (parent, start) for pid, parent, start in before),
                        "CEF process identity changed during sandbox capture")
                _assert(_load(expected_browser) == binary_identity and _load(expected_cef) == cef_identity
                        and _sandbox_settings() == settings, "Managed files or policy knobs changed")
                return {
                    "profile": expected_label, "kernel_policy": settings, "browser": main,
                    "zygote": zygote_security, "renderer": child,
                }
            except (FileNotFoundError, ProcessLookupError):
                exited += 1
        raise AssertionError(
            "No stable attributable managed renderer. Chromium can retain inherited zygote "
            f"argv after fork; observed argv roles={roles}, exited={exited}. "
            "A restricted descendant or task name alone does not qualify."
        )
    except PermissionError as error:
        raise AssertionError(
            "Ubuntu blocked read-only /proc sandbox evidence for this account. The native check "
            "cannot pass without a separately approved passive observer; do not change dumpability."
        ) from error
