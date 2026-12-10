"""Run six fresh dark-mode comparisons of the same exact compiled fixture."""
import hashlib
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys


CASES = ("stock-html-control", "stock-html-editor")
WITNESS = {"stock-html-control": "MATCHED_CONTROL", "stock-html-editor": "PROBE_VERIFIED"}
DIR = Path(__file__).resolve().parent
ENTRY = "PALETTE_PSS_FIXTURE_ENTRY "


def fixture_entry(rows, role, case):
    marks = [row for row in rows if row.startswith(ENTRY)]
    if marks == [f"{ENTRY}{role} {case} dark"]:
        return "observed"
    return "invalid" if marks else "not-observed"


def one(binary, libcef, role, case, round_no):
    env = dict(os.environ, SYMUL_FIXTURE_PSS="1")
    cmd = ["timeout", "-k", "5s", "110s", "xvfb-run", "-a", "-s",
           "-screen 0 1280x800x24 -nolisten tcp -dpi 96", sys.executable, "-IB",
           str(DIR / "linux-textfield-palette-fixture.py"), binary, libcef, role, "--" + case, "dark"]
    prefix = f"{role} {case} pair {round_no}"
    try:
        done = subprocess.run(cmd, env=env, text=True, errors="replace",
                              capture_output=True, timeout=118)
    except subprocess.TimeoutExpired as failed:
        # TimeoutExpired may retain bytes even when subprocess.run used text=True.
        output = failed.stdout or b""
        if isinstance(output, bytes):
            output = output.decode("utf-8", errors="replace")
        entry = fixture_entry(output.splitlines(), role, case)
        raise RuntimeError(f"{prefix}: case=incomplete; wrapper-exit=unavailable; "
                           f"fixture-entry={entry}; reason=wrapper-wall-timeout") from None
    except OSError:
        raise RuntimeError(f"{prefix}: case=incomplete; wrapper-exit=unavailable; "
                           "fixture-entry=not-observed; reason=wrapper-launch-failed") from None
    rows = done.stdout.splitlines()
    entry = fixture_entry(rows, role, case)
    context = f"{prefix}: wrapper-exit={done.returncode}; fixture-entry={entry}"
    if done.returncode != 0:
        raise RuntimeError(f"{context}; case=incomplete; reason=wrapper-nonzero")
    if entry != "observed":
        raise RuntimeError(f"{context}; case=incomplete; reason=fixture-entry-unverified")
    line = [row for row in rows if row.startswith("PALETTE_PSS ")]
    geometry = [m.group(1) for row in rows if (m := re.fullmatch(
        rf"PALETTE_HTML_{WITNESS[case]} {role} dark ([0-9]+ 60 496 416)", row))]
    if len(line) != 1 or len(geometry) != 1:
        raise RuntimeError(f"{context}; case=incomplete; reason=exact-receipts-missing")
    status = re.fullmatch(rf"PALETTE_PSS {case} {role} "
                          r"(?:unavailable ([a-z0-9-]+)|measured ([1-9][0-9]*) ([a-z0-9:,-]+))", line[0])
    if status is None:
        raise RuntimeError(f"{context}; case=incomplete; reason=pss-receipt-malformed")
    cause, value, roles = status.groups()
    drains = [row for row in rows if row.startswith("PALETTE_PSS_DRAIN ")]
    closed = (re.fullmatch(rf"PALETTE_PSS_DRAIN {case} {role} clean-adopted=(0|[1-9][0-9]?) empty",
                           drains[0]) if len(drains) == 1 else None)
    if (cause and drains) or (not cause and closed is None):
        raise RuntimeError(f"{context}; case=incomplete; reason=normal-close-reap-receipt-unverified")
    category = [row for row in rows if row.startswith("PALETTE_PSS_COMMANDS ")]
    counts = None
    if category:
        safe = (re.fullmatch(rf"PALETTE_PSS_COMMANDS {case} {role} "
                             r"([a-z0-9-]+:[a-z0-9-]+:[1-9][0-9]*"
                             r"(?:,[a-z0-9-]+:[a-z0-9-]+:[1-9][0-9]*)*)", category[0])
                if len(category) == 1 and len(category[0]) <= 1024 and cause else None)
        if safe is None:
            raise RuntimeError(f"{context}; case=incomplete; reason=command-categories-malformed")
        counts = safe.group(1)
    clean_reaps = closed.group(1) if closed else "unverified"
    print(f"{context}; case=receipts-recorded; pss-receipt={'unavailable' if cause else 'recorded'}; "
          f"strict-empty-drain={clean_reaps}",
          flush=True)
    return geometry[0], cause, int(value) if value else None, roles, counts


def digest(file):
    sha = hashlib.sha256()
    with open(file, "rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            sha.update(chunk)
    return sha.hexdigest()


def main(args):
    if len(args) != 2 or os.environ.get("GITHUB_ACTIONS") != "true" \
            or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise RuntimeError("only the authorized hosted disposable Linux comparison")
    binary, libcef = (str(Path(arg).resolve(strict=True)) for arg in args)
    print(f"Compared fixture SHA-256 {digest(binary)} with stock libcef SHA-256 {digest(libcef)}",
          flush=True)
    print("Every arm has the same predeclared 3.0 s untouched idle, then three complete samples; "
          "no retry or subset selection.", flush=True)
    errors, pairs = [], {role: [] for role in ("address", "search")}
    for role in pairs:
        for round_no in range(1, 4):
            order = CASES if round_no % 2 == 1 else CASES[::-1]
            result = {case: one(binary, libcef, role, case, round_no) for case in order}
            base, candidate = (result[case] for case in CASES)
            if base[0] != candidate[0]:
                raise RuntimeError("control and editor native client geometry diverged")
            if base[1] or candidate[1]:
                errors += [(role, case, receipt[1], receipt[4] or "none")
                           for case, receipt in result.items() if receipt[1]]
            else:
                pairs[role].append((base, candidate))
    if errors:
        print("PSS unavailable; no estimate. Every sample must have a complete, readable, "
              "stable owned process group and normal shutdown.")
        for role, case, reason, counts in sorted(set(errors)):
            print(f"  {role} / {case}: {reason}; owned command categories={counts}")
    else:
        for role, values in pairs.items():
            control = [base[2] for base, _ in values]
            probe = [candidate[2] for _, candidate in values]
            deltas = [a - b for a, b in zip(probe, control, strict=True)]
            proc_types = sorted({(a[3], b[3]) for a, b in values})
            print(f"{role} dark; n=3 fresh pairs; control KiB={control}; editor KiB={probe}; "
                  f"paired deltas KiB={deltas}; median delta KiB={statistics.median(deltas)}; "
                  f"process types (control, editor)={proc_types}")
    print("Only the two-window Linux synthetic fixture; no product or Windows RAM claim.")


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except RuntimeError as error:
        sys.exit(str(error))
    except (OSError, subprocess.SubprocessError):
        sys.exit("Scoped diagnostic stopped: input or wrapper receipt unavailable")
