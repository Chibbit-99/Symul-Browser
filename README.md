# Symul Browser

Symul is a new desktop browser being built in Rust with Chromium Embedded Framework (CEF). This is the standalone product repository. Its history starts here, not in the earlier reference repo.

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

Ordinary attachments are canceled by default in the attached Ubuntu browser. Chromium can create a temporary staging file before cancellation; this is not a zero-writes guarantee. The [isolated attachment test](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47348471559/job/145094308619) found no retained download while the browser was still running or after normal exit. There is no download support or Save picker. Profiles are disposable in this preview. There is no installer, user-profile migration or release.

The [experimental Windows x64 client DLL](https://github.com/Chibbit-99/Symul-Browser/pull/19) is compile-only: it builds and exports the expected entry point, but has not been loaded or launched. Windows bootstrap, sandbox and native smoke remain separate gates.

See [Linux development and launch](docs/linux-development.md) for the tested setup and [migration verification](docs/migration-verification-matrix.md) for verified feature batches and [what the Linux size figures measure](docs/migration-verification-matrix.md#linux-development-size-evidence).

The [Python UI concept](https://github.com/Chibbit-99/Symul-Browser/tree/2cc77f4493d775b01f43990912dafc0c7c4cd3fe) is a design reference, not the product or a dependency. See [UI direction](docs/ui-direction.md) for how its ideas map to the Rust implementation and [feature claims](docs/feature-claims.md) for ownership and tests.

## How work moves here

Keep the existing work in its original branches until a small reviewed transfer or independent Rust implementation passes the new repository's checks. No old history, TypeScript source, Python runtime, inherited brand assets, live browser profiles or secrets belong in the product. The [migration roadmap](https://github.com/Chibbit-99/scBrowser-in-rust/blob/307f7626c671f98c80355b748a677e56e1daefa2/MIGRATION_ROADMAP.md) explains the cutover and separate approval for distributing installers.
