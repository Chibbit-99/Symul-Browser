# Symul Browser

Symul is a new desktop browser being built in Rust with Chromium Embedded Framework (CEF). This is the standalone product repository. Its history starts here, not in the earlier reference repo.

## Linux universal releases

On a Debian 13, Ubuntu 24.04, or Ubuntu 26.04 x86-64 desktop with curl, Python 3.11+ and working AppImage/FUSE support, paste this command as your normal user to install the **0.0.2 prerelease launcher** and its Applications shortcut. It does not install the browser:

```bash
bash -c 'set -euo pipefail; umask 077; d=$(mktemp -d); trap "rm -rf -- \"\$d\"" EXIT; app="$d/Symul-Launcher-x86_64.AppImage"; curl -fsSL --proto "=https" --proto-redir "=https" -o "$app" "$1"; printf "%s  %s\n" "$2" "$app" | sha256sum --strict --check; chmod 700 "$app"; "$app" --install-launcher' install-symul https://github.com/Chibbit-99/Symul-Browser/releases/download/v0.0.2-linux-universal/Symul-Launcher-x86_64.AppImage 9f99422c616b933ae287f44d1486a96376289adc7d6ce6522f318e310fed461d
```

Open **Symul Launcher** from Applications, choose **Prerelease** (2), and type `PRERELEASE` to download the verified package for your system. On Ubuntu, approve the initial package installation; normal browser launches are unprivileged. See the [Linux release and installation guide](docs/github-linux-universal-release.md) and [published release](https://github.com/Chibbit-99/Symul-Browser/releases/tag/v0.0.2-linux-universal).

The Debian-only quickstart below applies to older `vX.Y.Z-debian13-x64` releases and does not install Ubuntu builds.

## Installation quickstart: Debian 13 x86-64

On a Debian 13 x86-64 graphical desktop with `curl` and Python 3.10+, paste this **one Bash command** as your normal user (no `sudo`). It installs only the small Symul launcher and its Applications shortcut. It does not download the browser or CEF.

```bash
bash -c 'set -euo pipefail; tmp=$(mktemp -d); trap "rm -rf -- \"\$tmp\"" EXIT; curl -fsSL --proto "=https" --proto-redir "=https" -o "$tmp/symul-first-use.py" "$1"; printf "%s  %s\n" "$2" "$tmp/symul-first-use.py" | sha256sum --strict --check; /usr/bin/python3 -BI "$tmp/symul-first-use.py" setup' install-symul 'https://raw.githubusercontent.com/Chibbit-99/Symul-Browser/0a3948edb0a7db3983dd94752c0b144835e0aa75/scripts/symul-first-use.py' 'e3e6e6bd228afb51f0e84552ebab151a20e32a43840f051327bc02bb04d12e50'
```

Open **Symul Browser** from Applications. A terminal shows the download choices and progress on first open (a terminal app is required). **Stable** is the default. **Prerelease** warns that the build may be unstable and requires confirmation before downloading. The launcher verifies the published GitHub assets and then installs and opens the browser. Later launches use the installed browser offline; this does not enable automatic updates.

First opening requires a matching published [Debian release](https://github.com/Chibbit-99/Symul-Browser/releases), Internet access, and the [Linux runtime libraries](docs/linux-target-acceptance.md). If nothing has been released yet, you can still install the launcher. To test an unpublished browser, use the [unpublished test artifact path](#install-an-unpublished-test-artifact). For removal and profile retention, see [Per-user installer candidates](docs/per-user-installer.md). This command is not for Ubuntu or Windows. If you already uninstalled a native Symul build and kept its profile, use the [same-build recovery path](docs/per-user-installer.md#install-a-reviewed-linux-candidate) instead of trying to replace it with this first-use launcher.

**Maintainers:** [Verify a Linux candidate with CI: Release or publish from the owner-only workflow](docs/github-linux-universal-release.md#maintainers-verify-then-publish).

### Install an unpublished test artifact

This is the maintainer test path, separate from first-use downloads from public Releases. Download `debian13-x86-64-production-candidate` (with an attempt suffix on reruns) from a successful full **CI: Release** run, extract it into a fresh folder on Debian 13 x86-64, and open a Bash terminal there. Use a disposable account or graphical VM. From the folder containing `build.json`, `SHA256SUMS`, and `install.sh`, paste:

```bash
(
  set -euo pipefail
  sha256sum --strict --check SHA256SUMS
  commit=$(python3 -c 'import json; print(json.load(open("build.json"))["commit"])')
  version=$(python3 -c 'import json; print(json.load(open("build.json"))["version"])')
  [[ "$commit" =~ ^[a-f0-9]{40}$ && "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
  archive="symul-$version-linux-x86_64-${commit:0:12}.tar.gz"
  hash_for() { local hash; hash=$(awk -v name="$1" '$2 == name || $2 == "*" name {print $1}' SHA256SUMS); [[ "$hash" =~ ^[a-f0-9]{64}$ ]] && printf '%s\n' "$hash"; }
  archive_hash=$(hash_for "$archive")
  launcher_hash=$(hash_for symul-launcher)
  bootstrap_hash=$(hash_for install.sh)
  printf '%s  %s\n' "$bootstrap_hash" install.sh | sha256sum --strict --check
  sh ./install.sh install --archive "$PWD/$archive" --sha256 "$archive_hash" \
    --source-commit "$commit" --launcher "$PWD/symul-launcher" --launcher-sha256 "$launcher_hash"
)
```

That installs the tested bundle without a public release. Open **Symul Browser** from Applications, or use the verified folder’s `sh ./install.sh uninstall` to remove the browser and launcher while keeping the profile.

## Where things stand

The Ubuntu 22.04 developer preview has Back, Forward, Reload/Stop, offline Start (Home and new tabs), Find in Page, and up to six live tabs per window. The [Ubuntu browser smoke on main](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47366615981/job/145158012403) exercised a real browser with loopback pages, including the compact address field at 320 px, load failure and recovery, and Stop followed by a separate Reload.

- **Tabs:** Ctrl+T opens a tab; Ctrl+Tab and Ctrl+Shift+Tab cycle in either direction. Ctrl+Shift+A (or the title-and-count button) searches live tabs by title and, where available, verified hostname. With a page focused outside a text editor, Ctrl+1 through Ctrl+6 selects an existing tab in its current order. Ctrl+Shift+Page Up or Ctrl+Shift+Page Down moves its tab earlier or later without reloading. Ctrl+W or **Menu → Close tab** closes the active tab.
- **Recently closed:** Open it from the tab switcher to choose from up to six eligible pages you closed in this window. Ctrl+Shift+T reopens the most recent eligible page. Both open a fresh tab without restoring history or form state. The list is not saved.
- **This tab’s history:** Choose **Menu → History** to view and filter up to 12 eligible earlier pages in the active tab, by hostname or page title. The read-only snapshot excludes the current page and full addresses. Escape dismisses it, and an active-page address change clears it. No separate history database, row actions or saved snapshot. [Verified in the Ubuntu PR smoke.](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47429342634/job/145378200025)
- **Navigation and menu:** Alt+Left, Alt+Right and Alt+Home run Back, Forward and Home when the page has focus outside a text editor. Ctrl+L edits the address. Alt+F (or the Menu button) opens the Browser Menu. Escape dismisses the menu.
- **Find in Page:** Ctrl+F uses the default case-insensitive mode; Ctrl+Shift+F selects **Match case**. Switching modes keeps the current query. Enter and Shift+Enter step through matches, and Escape closes Find. [Verified in the Ubuntu PR run.](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47384082719/job/145219642953)
- **Mute a page:** Ctrl+Shift+M toggles mute for the focused page outside a text editor, independently of other tabs. Navigation resets it.
- **Session Links:** The Browser Menu can hold up to six HTTP(S) links for the current window. Enter a link manually or choose **Add site** to save the active eligible site root. It does not capture paths, queries or fragments. Adding a link does not load it; choose Open in new tab to visit it. Links are not kept after the window closes.
- **Open links:** Right-click an eligible web link and choose Open link in a new tab. This opens it separately and does not enable web popups.
- **Appearance:** The tab strip defaults to light. **Tab bar appearance** in the Browser Menu toggles light and dark for this window only. It does not recolor the address field or web pages. The developer-only `SYMUL_CHROME_THEME=dark` can start the preview in dark.

Ordinary attachments are canceled by default in the attached Ubuntu browser. Chromium can create a temporary staging file before cancellation; this is not a zero-writes guarantee. The [isolated attachment test](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47348471559/job/145094308619) found no retained download while the browser was still running or after normal exit. There is no download support or Save picker. Profiles are disposable in this developer preview. The Debian per-user installer above is a separate path with its own profile.

The [experimental Windows x64 client DLL](https://github.com/Chibbit-99/Symul-Browser/pull/19) is compile-only: it builds and exports the expected entry point, but has not been loaded or launched. Windows bootstrap, sandbox and native smoke remain separate gates.

See [Linux development and launch](docs/linux-development.md) for the tested setup and [migration verification](docs/migration-verification-matrix.md) for verified feature batches and [what the Linux size figures measure](docs/migration-verification-matrix.md#linux-development-size-evidence).

The [Python UI concept](https://github.com/Chibbit-99/Symul-Browser/tree/2cc77f4493d775b01f43990912dafc0c7c4cd3fe) is a design reference, not the product or a dependency. See [UI direction](docs/ui-direction.md) for how its ideas map to the Rust implementation and [feature claims](docs/feature-claims.md) for ownership and tests.

## How work moves here

Keep the existing work in its original branches until a small reviewed transfer or independent Rust implementation passes the new repository's checks. The Rust browser does not depend on the Python UI concept. The Debian first-use launcher uses system Python; no inherited brand assets, live browser profiles or secrets belong in the repo. The [migration roadmap](docs/legacy-evidence.md#migration-roadmap) explains the cutover and separate approval for distributing installers.
