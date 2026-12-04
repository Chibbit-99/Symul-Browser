# Linux fixture resource baseline

This is an optional developer measurement of the Symul Linux prototype, not a CI gate, release job, benchmark of real sites, or distributable package. The starting launch proof is Symul commit `d757963bdb9de599b80e00a9cc4b00a5e4347e29`. The synthetic response bodies and redirect match that commit's `scripts/linux-smoke.sh` blob `d2037731778fbc459ef2320c96235aad051a68fc`. The normal smoke script is not modified or invoked as a measurement. The same three fixture bodies have been read back byte-for-byte in the current native menu source `064330fa217018c5ee431c8bc51ddda679f61547`; this is not a resource result.

## Run

Build the trusted local binary and matching CEF runtime using the [locked Linux development procedure](linux-development.md). Use Python 3.10+, the smoke's `xvfb-run`/Xvfb, Xauth, Openbox and xdotool, and a Linux cgroup-v2 host with a **writable delegated cgroup parent and cgroup.kill** (kernel 5.14+). The developer must be able to read every owned browser process's `/proc/PID/smaps_rollup` with the normal CEF sandbox enabled. Do not use sudo for the browser, change ptrace permissions, disable the sandbox, or set a permissive fallback. A hosted runner may lack delegation or fail the PSS permission gate.

In an already delegated user scope, set `CGROUP_PARENT` to that scope below `/sys/fs/cgroup`. On a system configured to delegate user scopes, one option is `systemd-run --user --scope -p Delegate=yes bash`; inside the new shell confirm the cgroup and ownership before running:

```sh
CGROUP_PARENT="/sys/fs/cgroup$(awk -F: '$1 == "0" && $2 == "" { print $3; exit }' /proc/self/cgroup)"
python3 scripts/linux-resource-baseline.py --self-test
python3 scripts/linux-resource-baseline.py --probe-cgroup "$CGROUP_PARENT"
python3 scripts/linux-resource-baseline.py target/debug/symul "$CEF_RUNTIME_DIR" \
  --cgroup-parent "$CGROUP_PARENT" --revision "$(git rev-parse HEAD)" \
  --build-kind debug --cef-id '158.0.0+158.0.6 locked Linux CEF'
```

`CEF_RUNTIME_DIR` is the verified extracted directory containing the actual `libcef.so`, `resources.pak` and `locales`, not the whole CEF download/cache tree. Build kind, revision and CEF ID are declared labels; the report also records actual executable and library SHA-256. Do not compare debug numbers with release numbers. The script outputs JSON to stdout and uses a temporary scratch area. Its X server, Home/XDG paths and browser profiles are all fresh and separate from the developer's desktop or browsing data. No real pages are requested; this is not a network isolation claim unless the runner externally enforces loopback-only traffic. No tools are installed by this script.

## Read the results

- Five fresh trials per condition, alternating first case (use `--trials 1` only as a quick check). Both start at `/symul-smoke`, navigate through `/symul-redirect` to `/symul-second`, and leave the same page active. The two-tab condition opens `/symul-third` in the other tab and verifies no fixture reload on switch. Each case starts sampling 15 seconds after the first tab reaches the final fixture and requires at least two seconds to settle after tab setup.
- The JSON stores five complete process-group samples per trial, with 0.5 seconds between reads, then uses the per-trial median PSS across all cgroup members and the range of those medians. It also reports the difference of the condition medians. Temporary PID changes invalidate the partial sample; permission failure, missing renderer filtering or persistently unstable membership stop the run. Browser and renderer/kernel filter checks complement, but do not constitute, a full sandbox audit. Xvfb, Openbox, the loopback server and the measurement process are outside the measured cgroup. PSS apportions shared pages; it is not summed RSS, peak memory, file cache, GPU device memory, performance, or a universal "RAM per tab" claim.
- Logical bytes are separate: app executable, actual extracted runtime regular files (unique inode, without symlinks), and the live disposable browser profile right before normal shutdown. Logs, XDG scratch outside that profile, OS libraries and developer/build caches are not included. Profile, runtime and app bytes are not compressed sizes, disk blocks, or installer sizes. No Windows behavior is measured.

Validation at preparation: exact synthetic body comparison, Python 3.10 grammar check and ten self-tests (PSS, process identity, sandbox/permissions, isolated/static modes, fixture and statistics). A full native measurement requires the separate delegated Linux environment above; no measurement numbers are claimed here.

## Optional one-time Ubuntu hosted proof

Use a manually dispatched, non-required diagnostic on the standard `ubuntu-22.04` VM (not `ubuntu-slim`), only from a reviewed trusted ref. Token permissions: `contents: read` with credentials not persisted; no secrets, OIDC, issue/release/PR writes, tags, downloads for end users, or deploys. Keep the existing [#16 self-test](https://github.com/Chibbit-99/Symul-Browser/pull/16) separate. The current [hosted self-test](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47290284650/job/144896765796) did not probe native cgroups or run CEF. GitHub documents passwordless sudo on standard Linux VMs but does not guarantee an already delegated controller subtree to the workflow process. Probe in the VM actually used.

1. **Pin and build.** Check out exactly `064330fa217018c5ee431c8bc51ddda679f61547` and verify HEAD before compiling. Copy only the reviewed #16 utility blob into `RUNNER_TEMP` separately (do not switch the native source to #16's old base). Use the pinned checkout action and `cargo +stable build --locked --bin symul --features desktop` as the normal first proof. Record rustc version, Cargo.lock hash, runner image/kernel, app/libcef file hashes, and the lock's `cef` and `cef-dll-sys` versions, both `158.0.0+158.0.6` at this commit. Resolve exactly one `libcef.so` under fresh `CEF_PATH`; require its sibling `resources.pak` and `locales`; confirm the expected loader path and no missing libraries. No production runtime replacement or workflow installation.
2. **Use only runner-local helper files.** At the observed `ubuntu-22.04` image `20261129.378.1`, [the foundation log](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47290284664/job/144896766118) showed Xvfb/Xauth present and Openbox/xdotool absent before apt. For a no-global-install diagnostic, use only the existing signed Ubuntu repositories: download the following debs into `RUNNER_TEMP` via `apt-get download` and extract with `dpkg-deb -x` into a dedicated prefix:
   `openbox xdotool libid3tag0 libimlib2 libobrender32v5 libobt2v5 libpangoxft-1.0-0 libstartup-notification0 libxcb-util1 libxdo3`.
   These are the absent packages in that log, not a claim every later image matches it. If metadata needs refreshing use a temporary APT lists/cache directory, no sudo or new keys/sources. In a dedicated `PATH` prefix place local wrappers for `openbox` and `xdotool` that set `LD_LIBRARY_PATH` only for those tools to the extracted amd64 library directory. Openbox can explicitly read the extracted `etc/xdg/openbox/rc.xml`; validate helper and app library resolution before continuing. The browser keeps the utility's scoped, matching CEF preload and does not inherit helper-library paths. Stop rather than install or change host trust if the exact dependency closure differs and cannot be validated.
3. **Prerequisite and native gates.** Run only a normal runner-UID browser, Python and Xvfb. If an existing user scope is already delegated and loopback-only, use it. Otherwise, only where permitted on the disposable hosted VM, use a temporary systemd service: the admin invocation creates the isolated service, while `User=` runs the benchmark under the normal runner UID, with delegation and a private network namespace. This does not change kernel tracing settings, install packages, install privileges on a binary, run a browser as root, or allow outbound browser traffic. If this ephemeral administrative setup is unavailable or not allowed, stop the live benchmark. Example from the trusted runner shell, with absolute verified `BENCH_PY`, `BINARY`, `CEF_RUNTIME_DIR` and `HELPER_BIN`:

```sh
sudo -n systemd-run --quiet --wait --pipe --collect \
  --uid="$(id -u)" --gid="$(id -g)" \
  --property=Type=exec --property=Delegate=yes --property=PrivateNetwork=yes \
  --setenv="PATH=$HELPER_BIN:/usr/bin:/bin" \
  /bin/bash -ceu '
    rel=$(awk -F: '\''$1=="0" && $2=="" {print $3; exit}'\'' /proc/self/cgroup)
    test "$(id -u)" -ne 0 && test -n "$rel" && test "$rel" != /
    parent="/sys/fs/cgroup$rel"
    test -r /sys/fs/cgroup/cgroup.controllers
    python3 "$1" --probe-cgroup "$parent"
    python3 "$1" "$2" "$3" --cgroup-parent "$parent" \
      --require-loopback-only --revision 064330fa217018c5ee431c8bc51ddda679f61547 \
      --build-kind debug --cef-id "158.0.0+158.0.6 locked Linux CEF" --trials 1
  ' scope "$BENCH_PY" "$BINARY" "$CEF_RUNTIME_DIR"
```

The probe must create a unique child group, verify usable cleanup, migrate a same-UID synthetic child before exec and read its real `smaps_rollup`. That proves only delegation and synthetic PSS. For the trial require actual CEF renderer seccomp, full stable membership, all member PSS including the renderer, and both fixtures followed by normal shutdown. Chromium sandbox code can make zygotes/renderers non-dumpable; cgroup delegation and ordinary parenthood do not grant `/proc` memory access. Never use an allow-debugging switch, relax Yama/ptrace or use privileged tracing as a workaround. If both canary conditions pass, repeat with `--trials 5` for a reportable run and include raw samples only in a private diagnostic log. `--require-loopback-only` fails before launching if a non-loopback interface is visible. Treat a failed native gate as confirmation that this environment could not measure PSS, not benchmark data.

If PSS or cgroup delegation is blocked but the exact executable and runtime were built, an **explicit** static mode remains:

```sh
python3 "$BENCH_PY" "$BINARY" "$CEF_RUNTIME_DIR" --bytes-only \
  --revision 064330fa217018c5ee431c8bc51ddda679f61547 \
  --build-kind debug --cef-id '158.0.0+158.0.6 locked Linux CEF'
```

That mode starts no browser or helper, needs no cgroup, and returns null for PSS and live profile bytes. It is not an automatic substitute and not an installer estimate.

Policy references: [GitHub hosted VM privileges](https://docs.github.com/en/actions/reference/runners/github-hosted-runners#administrative-privileges), [systemd delegation](https://www.freedesktop.org/software/systemd/man/249/systemd.resource-control.html#Delegate=), [systemd private networking](https://www.freedesktop.org/software/systemd/man/247/systemd.exec.html#PrivateNetwork=), [kernel cgroup v2 migration rules](https://www.kernel.org/doc/html/latest/admin-guide/cgroup-v2.html), [Ubuntu APT download](https://manpages.ubuntu.com/manpages/jammy/man8/apt-get.8.html), [Chromium Linux zygote source](https://chromium.googlesource.com/chromium/chromium/+/refs/heads/main/content/zygote/zygote_main_linux.cc).
