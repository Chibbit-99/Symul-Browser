"""Read-only native-install witness for the managed Ubuntu sandbox.

Call from the real desktop fixture after its loopback renderer is live. A
nonzero/hidden/mismatched observation is not sandbox evidence. No privileged
observer, process mutation, caller-provided proc root or sandbox fallback.
"""

import json
import os
from pathlib import Path
from queue import Empty, Full, Queue
import re
import secrets
import stat
import time
from threading import Lock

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


def _worker_snapshot(browser_pid):
    """Snapshot exact nonleader worker (TID,start) pairs in each owned TGID only."""
    parents = _descendants(browser_pid)
    workers = {}
    for pid, ppid in sorted(parents.items()):
        ident = _stat(pid)
        if ppid is not None:
            _assert(ident[0] == ppid, "CEF process ancestry changed during worker capture")
        task = _PROC / str(pid) / "task"
        tids = sorted(int(p.name) for p in task.iterdir() if p.name.isdecimal())
        _assert(pid in tids and len(tids) <= _LIMIT * 4, "Unstable or excessive CEF task census")
        matched = set()
        for tid in tids:
            if tid == pid:
                continue
            source = task / str(tid)
            # Use the exact pinned Chromium Linux truncation, never a substring
            # or inherited process leader name. The scoped page challenge below
            # must make these specific nonleader task identities appear/vanish.
            comm = (source / "comm").read_bytes()
            if comm != b"DedicatedWorker\n":
                continue
            fields = dict(line.split(":", 1) for line in (source / "status").read_text().splitlines()
                          if ":" in line)
            _assert(fields["Tgid"].strip() == str(pid) and fields["Pid"].strip() == str(tid),
                    "Worker task did not belong to the sampled process thread group")
            line = (source / "stat").read_text().rsplit(")", 1)[1].split()
            born = int(line[19])
            _assert(born > 0, "Worker task lacks a valid kernel start time")
            _assert((source / "comm").read_bytes() == comm,
                    "Worker task role changed during capture")
            matched.add((tid, born))
        _assert(_stat(pid) == ident, "CEF process identity changed during worker capture")
        if matched:
            workers[pid] = (ident, frozenset(matched))
    return workers


def _await_worker_stage(browser_pid, count, retiring=None):
    """Bound kernel sampling; retry only transient exits and a low worker count."""
    until = time.monotonic() + 6
    observed = None
    while time.monotonic() < until:
        try:
            workers = _worker_snapshot(browser_pid)
        except (FileNotFoundError, ProcessLookupError):
            # A dying transient task invalidates that snapshot; never claim it.
            time.sleep(0.08)
            continue
        total = sum(len(tasks) for _, tasks in workers.values())
        observed = total
        if count:
            _assert(len(workers) <= 1 and browser_pid not in workers and total <= count,
                    "Dedicated worker proof was split, in the browser, or over count")
        if retiring is not None and workers:
            pid, identity, original = retiring
            _assert(set(workers) == {pid} and workers[pid][0] == identity
                    and workers[pid][1] <= original,
                    "Another live worker appeared during the challenged task shutdown")
        if total == count:
            return workers
        time.sleep(0.08)
    raise AssertionError(f"Owned dedicated worker count did not reach {count}; last complete sample={observed}")


def _live_worker_challenge(browser_pid, drive):
    """A real, nonce-acknowledged page must produce one then three stable workers."""
    # Baseline cannot wait away unexpected pre-existing workers.
    _assert(not _worker_snapshot(browser_pid),
            "The owned browser tree already had a dedicated worker before the local challenge")
    drive(0, 1)
    first = _await_worker_stage(browser_pid, 1)
    renderer, (identity, one) = next(iter(first.items()))
    drive(1, 3)
    grown = _await_worker_stage(browser_pid, 3)
    _assert(set(grown) == {renderer}, "Worker challenge switched renderer process")
    same_identity, three = grown[renderer]
    _assert(identity == same_identity and one < three,
            "Worker challenge did not retain the original task and renderer start identity")
    return renderer, identity, three


def capture_process_witness(browser_pid: int, expected_browser: Path, expected_cef: Path,
                            expected_label: str, drive_worker_stage) -> dict:
    """Return bounded positive evidence or raise an explicit, non-qualifying error."""
    _assert(callable(drive_worker_stage), "Need the local dedicated worker challenge driver")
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
        renderer, renderer_identity, live_tasks = _live_worker_challenge(browser_pid, drive_worker_stage)
        parents = _descendants(browser_pid)
        _assert(renderer in parents, "Challenged renderer left the owned process tree")
        before = []
        node = renderer
        while node != browser_pid:
            parent, start = _stat(node)
            _assert(parent == parents[node], "CEF child ancestry changed during sampling")
            before.append((node, parent, start))
            node = parent
        _assert(tuple(before[0][1:]) == renderer_identity,
                "Challenged renderer PID was reused before security capture")
        _assert(len(before) >= 2, "Challenged renderer was not behind an owned CEF zygote")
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
                "Challenged renderer did not prove user/PID namespaces and seccomp")
        # Establish the exact same live independent worker task identities at the
        # end of the protected capture, before acknowledging termination.
        _assert(_await_worker_stage(browser_pid, 3) == {renderer: (renderer_identity, live_tasks)},
                "The same three challenged workers did not remain live during security capture")
        drive_worker_stage(2, 0)
        _await_worker_stage(browser_pid, 0, retiring=(renderer, renderer_identity, live_tasks))
        _assert(_role(zygote) == "zygote" and _stat(browser_pid) == (main_parent, main_start)
                and all(_stat(pid) == (parent, start) for pid, parent, start in before),
                "CEF process identity changed before the challenged tasks disappeared")
        _assert(_load(expected_browser) == binary_identity and _load(expected_cef) == cef_identity
                and _sandbox_settings() == settings, "Managed files or policy knobs changed")
        return {
            "profile": expected_label, "kernel_policy": settings, "browser": main,
            "zygote": zygote_security, "renderer": child,
            "renderer_role_proof": {"scope": "owned-loopback-dedicated-worker",
                                    "stages": [0, 1, 3, 0]},
        }
    except PermissionError as error:
        path = error.filename or ""
        # Report only the final fixed member for diagnosis, never paths/text
        # outside the managed cohort or any raw proc contents.
        member = Path(path).name
        detail = member if member in {"exe", "current", "maps", "user", "pid", "stat",
                                     "task", "status", "comm", "cmdline", "children"} else "unknown"
        raise AssertionError(
            f"Ubuntu blocked read-only /proc sandbox evidence for this account (field: {detail}). "
            "Do not change sandbox settings or process dumpability."
        ) from error


_WORKER_STAGE_SCRIPT = b"""<script>
"use strict";
(async () => {
  const receipt = await fetch("/js" + location.pathname, {cache: "no-store"});
  if (!receipt.ok) return;
  const root = "/worker-proof" + location.pathname;
  const source = URL.createObjectURL(new Blob([
    'self.onmessage = ({data}) => self.postMessage(data);'
  ], {type: "text/javascript"}));
  const workers = [];
  try {
    for (const [stage, count] of [1, 3, 0].entries()) {
      const base = root + "/" + stage;
      const response = await fetch(base + "/next", {cache: "no-store"});
      if (!response.ok) return;
      const command = await response.json();
      if (command.count !== count || !/^[a-f0-9]{32}$/.test(command.nonce)) return;
      while (workers.length < count) workers.push(new Worker(source));
      while (workers.length > count) workers.pop().terminate();
      const replies = await Promise.all(workers.map((worker, index) => new Promise((resolve, reject) => {
        worker.onmessage = (event) => {
          const value = event.data;
          if (!event.isTrusted || value[0] !== command.nonce || value[1] !== index) {
            reject(new Error("Unexpected dedicated worker response"));
            return;
          }
          resolve(value);
        };
        worker.onerror = reject;
        worker.postMessage([command.nonce, index]);
      })));
      const responseAck = await fetch(base + "/ack", {
        method: "POST", headers: {"Content-Type": "application/json"},
        body: JSON.stringify([command.nonce, ...replies]), cache: "no-store"
      });
      if (!responseAck.ok) return;
    }
  } finally {
    for (const worker of workers) worker.terminate();
    URL.revokeObjectURL(source);
  }
})().catch(() => {});
</script>"""


class LoopbackWorkerChallenge:
    """Static synthetic in-page API, bounded to one fixture and two launches."""

    counts = (1, 3, 0)
    phases = ("first", "reopen")

    def __init__(self, page_token, cookie):
        _assert(re.fullmatch(r"[a-f0-9]{24}", page_token) is not None,
                "Missing fixed per-fixture worker token")
        self.page_token = page_token
        self.cookie = cookie
        self.lock = Lock()
        self.errors = set()
        self.next_get = dict.fromkeys(self.phases, 0)
        self.next_ack = dict.fromkeys(self.phases, 0)
        self.commands = {phase: Queue(maxsize=1) for phase in self.phases}
        self.acks = {phase: Queue(maxsize=1) for phase in self.phases}
        self.expected = {}

    def page_script(self):
        return _WORKER_STAGE_SCRIPT

    @staticmethod
    def _reply(request, status, data=b""):
        request.send_response(status)
        request.send_header("Cache-Control", "no-store")
        if data:
            request.send_header("Content-Type", "application/json")
        request.send_header("Content-Length", str(len(data)))
        request.end_headers()
        if data:
            request.wfile.write(data)

    def handle(self, request, method):
        if not request.path.startswith("/worker-proof/"):
            return False
        match = re.fullmatch(
            rf"/worker-proof/{self.page_token}/(first|reopen)/([0-2])/(next|ack)", request.path)
        if (not match or request.headers.get("Host") != f"127.0.0.1:{request.server.server_port}"
                or request.headers.get("Cookie") != self.cookie):
            with self.lock:
                self.errors.add("unexpected worker proof request")
            self._reply(request, 409)
            return True
        phase, index, operation = match[1], int(match[2]), match[3]
        if (method, operation) == ("GET", "next"):
            with self.lock:
                if index != self.next_get[phase] or index != self.next_ack[phase]:
                    self.errors.add("unexpected worker command sequence")
                    self._reply(request, 409)
                    return True
                self.next_get[phase] += 1
            try:
                expected_index, count, nonce = self.commands[phase].get(timeout=35)
            except Empty:
                with self.lock:
                    self.errors.add("worker command not issued")
                self._reply(request, 408)
                return True
            if expected_index != index:
                with self.lock:
                    self.errors.add("worker command sent to another stage")
                self._reply(request, 409)
                return True
            self._reply(request, 200, json.dumps({"count": count, "nonce": nonce}).encode("ascii"))
            return True
        if (method, operation) == ("POST", "ack"):
            raw_length = request.headers.get("Content-Length", "")
            if (request.headers.get("Content-Type") != "application/json"
                    or not re.fullmatch(r"[1-9][0-9]{0,2}", raw_length)
                    or not 0 < int(raw_length) <= 256):
                with self.lock:
                    self.errors.add("invalid worker proof request body")
                self._reply(request, 409)
                return True
            request.connection.settimeout(4)
            raw = request.rfile.read(int(raw_length))
            with self.lock:
                expected = self.expected.get((phase, index))
                if (expected is None or index != self.next_ack[phase]
                        or self.next_get[phase] != index + 1 or raw != expected):
                    self.errors.add("invalid worker proof nonce, reply, or order")
                    self._reply(request, 409)
                    return True
                self.next_ack[phase] += 1
                try:
                    self.acks[phase].put_nowait(index)
                except Full:
                    self.errors.add("duplicate worker proof receipt")
                    self._reply(request, 409)
                    return True
            self._reply(request, 204)
            return True
        with self.lock:
            self.errors.add("unapproved worker proof method")
        self._reply(request, 409)
        return True

    def drive(self, phase, index, count):
        _assert(phase in self.phases and type(index) is int and 0 <= index < len(self.counts)
                and type(count) is int and count == self.counts[index], "Unexpected local witness stage")
        with self.lock:
            _assert(not self.errors and (phase, index) not in self.expected
                    and index == self.next_ack[phase], "Worker proof already failed or out of order")
            nonce = secrets.token_hex(16)
            content = [nonce, *[[nonce, i] for i in range(count)]]
            # Require canonical Browser JSON bytes matching every exact reply.
            self.expected[(phase, index)] = json.dumps(content, separators=(",", ":")).encode("ascii")
            self.commands[phase].put_nowait((index, count, nonce))
        try:
            seen = self.acks[phase].get(timeout=8)
        except Empty as error:
            with self.lock:
                details = ", ".join(sorted(self.errors)) or "no exact acknowledged worker response"
            raise AssertionError(f"Loopback worker stage {index} ({count} tasks) failed: {details}") from error
        with self.lock:
            _assert(seen == index and not self.errors, "Worker proof sequence failed")

    def complete(self, phase):
        with self.lock:
            _assert(not self.errors and self.next_get[phase] == len(self.counts)
                    and self.next_ack[phase] == len(self.counts)
                    and self.commands[phase].empty() and self.acks[phase].empty(),
                    "Incomplete, extra, or invalid local dedicated-worker proof requests")
