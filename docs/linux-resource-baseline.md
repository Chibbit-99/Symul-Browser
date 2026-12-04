# Linux fixture resource baseline

This is an optional developer measurement of the Symul Linux prototype, not a CI gate, release job, benchmark of real sites, or distributable package. The starting launch proof is Symul commit `d757963bdb9de599b80e00a9cc4b00a5e4347e29`. The synthetic response bodies and redirect match that commit's `scripts/linux-smoke.sh` blob `d2037731778fbc459ef2320c96235aad051a68fc`. The normal smoke script is not modified or invoked as a measurement.

## Run

Build the trusted local binary and matching CEF runtime using the [locked Linux development procedure](linux-development.md). Use Python 3.10+, the smoke's `xvfb-run`/Xvfb, Xauth, Openbox and xdotool, and a Linux cgroup-v2 host with a **writable delegated cgroup parent and cgroup.kill** (kernel 5.14+). The developer must be able to read every owned browser process's `/proc/PID/smaps_rollup` with the normal CEF sandbox enabled. Do not use sudo for the browser, change ptrace permissions, disable the sandbox, or set a permissive fallback. A hosted runner may lack delegation or fail the PSS permission gate.

In an already delegated user scope, set `CGROUP_PARENT` to that scope below `/sys/fs/cgroup`. On a system configured to delegate user scopes, one option is `systemd-run --user --scope -p Delegate=yes bash`; inside the new shell confirm the cgroup and ownership before running:

```sh
CGROUP_PARENT="/sys/fs/cgroup$(awk -F: '$1 == "0" && $2 == "" { print $3; exit }' /proc/self/cgroup)"
python3 scripts/linux-resource-baseline.py --self-test
python3 scripts/linux-resource-baseline.py target/debug/symul "$CEF_RUNTIME_DIR" \
  --cgroup-parent "$CGROUP_PARENT" --revision "$(git rev-parse HEAD)" \
  --build-kind debug --cef-id '158.0.0 locked Linux CEF'
```

`CEF_RUNTIME_DIR` is the verified extracted directory containing the actual `libcef.so`, `resources.pak` and `locales`, not the whole CEF download/cache tree. Build kind, revision and CEF ID are declared labels; the report also records actual executable and library SHA-256. Do not compare debug numbers with release numbers. The script outputs JSON to stdout and uses a temporary scratch area. Its X server, Home/XDG paths and browser profiles are all fresh and separate from the developer's desktop or browsing data. No real pages are requested; this is not a network isolation claim unless the runner externally enforces loopback-only traffic. No tools are installed by this script.

## Read the results

- Five fresh trials per condition, alternating first case (use `--trials 1` only as a quick check). Both start at `/symul-smoke`, navigate through `/symul-redirect` to `/symul-second`, and leave the same page active. The two-tab condition opens `/symul-third` in the other tab and verifies no fixture reload on switch. Each case starts sampling 15 seconds after the first tab reaches the final fixture and requires at least two seconds to settle after tab setup.
- The JSON stores five complete process-group samples per trial, with 0.5 seconds between reads, then uses the per-trial median PSS across all cgroup members and the range of those medians. It also reports the difference of the condition medians. Temporary PID changes invalidate the partial sample; permission failure, missing renderer filtering or persistently unstable membership stop the run. Browser and renderer/kernel filter checks complement, but do not constitute, a full sandbox audit. Xvfb, Openbox, the loopback server and the measurement process are outside the measured cgroup. PSS apportions shared pages; it is not summed RSS, peak memory, file cache, GPU device memory, performance, or a universal "RAM per tab" claim.
- Logical bytes are separate: app executable, actual extracted runtime regular files (unique inode, without symlinks), and the live disposable browser profile right before normal shutdown. Logs, XDG scratch outside that profile, OS libraries and developer/build caches are not included. Profile, runtime and app bytes are not compressed sizes, disk blocks, or installer sizes. No Windows behavior is measured.

Validation at preparation: exact synthetic body comparison, Python 3.10 grammar check and eight self-tests (PSS, process identity, sandbox/permissions, fixture and statistics). A full native measurement requires the separate delegated Linux environment above; no measurement numbers are claimed here.
