# Linux development and launch

The per-user launcher must set `SYMUL_PROFILE_DIR` on every normal installed
launch. It points to the same profile directory across browser restarts and
bundle updates. The launcher provisions this directory on a local filesystem
under trusted parents, separate from the binary and CEF runtime. The path must
exist, be canonical, absolute and UTF-8, and be owned by the current user with
mode `0700`. A configured path that cannot be opened stops the launch.

The developer preview helper and native test fixtures use disposable profiles.
A direct developer launch without `SYMUL_PROFILE_DIR` also uses a disposable
profile.

The browser takes an exclusive `flock` on the persistent profile directory
before initializing CEF and holds it through CEF shutdown. A future launcher
can use the same directory lock when preparing a snapshot after the browser
and its subprocesses have exited. Keep the directory in place while it is
locked. A crashed browser still needs recovery checks before taking a snapshot.

## Launcher trial handoff

For a trial, the launcher sets `SYMUL_TRIAL_SOCKET` to the absolute path of a
fresh Unix stream listener inside a private directory. Launch the exact
verified browser with its expected `SYMUL_CEF_RESOURCES` and
`SYMUL_PROFILE_DIR`. Bind the accepted socket's peer credentials to that
child's PID and user, and verify the child's executable identity against the
verified bundle before accepting any status. Use a new listener per trial and
apply a startup deadline.

The browser checks that the CEF entry point lives in an executable mapping
of the selected `libcef.so`. After it installs the first window and binds a
browser, it checks that the global CEF request context is using `Default`
inside the expected profile. It then writes `SYMUL-TRIAL/1 READY` followed by
LF. A trial may only commit on that complete record from the expected child.
An early EOF, timeout, wrong peer, or invalid record leaves the previous
bundle active. The launcher must end the trial and handle any possible
profile writes before reopening an older build.

On a normal close the browser writes `SYMUL-TRIAL/1 STOPPED` followed by LF
after CEF shutdown and release of the profile lock. The launcher still
waits for the browser and its subprocesses to exit and acquires the profile
lock before taking a snapshot. The ordinary developer preview ignores the
trial socket and continues to use a disposable profile.

The [native trial fixture](../scripts/linux-launcher-trial-fixture.py) checks
the exact socket peer, rejects a mismatched runtime and a competing profile
user, and takes a snapshot under the profile lock after a clean shutdown.
It reopens both the saved copy and the original profile and checks their
different site data. The rehearsal uses one browser build. Cross-version
compatibility and launcher-managed recovery are separate acceptance checks.

The current native target is the Ubuntu 22.04 Actions runner. The [foundation smoke](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47285325205/job/144880504996) uses the locked Rust dependency graph, a fresh local CEF download directory, a disposable profile, Xvfb and Openbox. It waits for a visible window showing a local HTTP fixture, then closes it normally. It is not a Windows desktop check or an installer test.

## Reproduce the developer smoke

Use the dependency setup in [foundation.yml](../.github/workflows/foundation.yml) on Ubuntu, including a stable Rust toolchain, system CEF runtime libraries, Xvfb, Openbox and xdotool. Use a fresh CEF_PATH in a directory you control. Build with `cargo +stable build --locked --bin symul --features desktop`. The workflow shows how to locate the exact runtime, verify the resources and invoke [the smoke script](../scripts/linux-smoke.sh). No live browsing data is required.

## Launch with the verified runtime ordering

On the runner, the raw binary loaded libc ahead of CEF and CEF stopped before opening a window with `close symbol missing`. The smoke successfully launched the browser by putting **only the exact CEF library from the locked build** first, scoped to the Symul process tree.

For a trusted, already built Linux x86-64 preview, run the optional helper as your normal user from the checkout. Launch requires an X11 display; `--check` does not:

```bash
runtime=/absolute/path/to/the/locked/cef/runtime
./scripts/run-linux-preview.sh --check "$PWD/target/debug/symul" "$runtime"
./scripts/run-linux-preview.sh "$PWD/target/debug/symul" "$runtime"
```

Point at the directory that contains `libcef.so`, `archive.json` and the resource files, not the parent CEF cache. The helper requires system Python 3 and a private build path; it refuses inherited loader/sandbox overrides and ambiguous loader paths. `--check` does not run the browser. The archive name and SHA-1 are compared to the [locked CEF download receipt](https://github.com/tauri-apps/cef-rs/actions/runs/45964142721/job/140388680820). This checks local metadata consistency, not the current ELF digest, authenticity, or ABI compatibility. Use a trusted shell and the runtime from your own locked build. The helper installs and downloads nothing and does not disable the CEF sandbox.

To run the preview directly with a disposable profile:

```bash
runtime=/absolute/path/to/the/locked/cef/runtime
env -u SYMUL_PROFILE_DIR SYMUL_CEF_RESOURCES="$runtime" LD_LIBRARY_PATH="$runtime" \
  LD_PRELOAD="$runtime/libcef.so" ./target/debug/symul
```

Use only a trusted build directory, never a downloaded loose library or one from a shared writable location. The preload is not a sandbox setting. Do not export it system-wide. The current preview opens a temporary profile; no existing browser profile should be copied or passed in. The optional `--start-url=https://example.test/` selects an initial address instead of the built-in Start page.

For this launch only, `--home-url=https://example.test/` changes what the
primary normal window's Home button or Alt+Home opens. It does not load the Home
URL at launch, change the Start page, or carry the override into new windows.
You can pass one explicit flag of each kind to the preview launcher. Without
`--start-url`, launch still starts offline. No Home setting is saved. Do not
put secrets, access tokens, or private query values in either URL: command-line
arguments can appear in shell history and process listings.

Real desktop sessions outside the CI setup and a distributable launcher have not yet been verified.
