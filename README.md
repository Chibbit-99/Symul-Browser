# Symul Browser

Symul is a new desktop browser being built in Rust with Chromium Embedded Framework (CEF). This is the standalone product repository. Its history starts here, not in the earlier reference repo.

## Where things stand

The Ubuntu 22.04 developer preview has native Back, Forward, Reload/Stop, offline Home, Find in Page, and six user-opened live tabs. The [combined Ubuntu smoke](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47317038587) verified the narrow tab switcher at 320 pixels, Find in both directions, Home and Back, and a native notice that clears when a failed page recovers. [Ubuntu also verified](https://github.com/Chibbit-99/Symul-Browser/actions/runs/47317226048) that Stop halts an active load without reloading, while a separate Reload fetches again. Profiles are disposable in this preview; there is no installer, user-profile migration or release.

Use Ctrl+L to edit the address, Ctrl+T to open a tab, Ctrl+Tab to cycle, Ctrl+Shift+A to search live tabs by title, and Ctrl+W to close the active tab. The title-and-count button also opens tab search. Ctrl+F opens Find in Page; Enter and Shift+Enter move through matches, and Escape closes it. Symul defaults to a light tab strip. The developer-only `SYMUL_CHROME_THEME=dark` switches the tab strip, not the address field or site content.

An [experimental Windows x64 client DLL](https://github.com/Chibbit-99/Symul-Browser/pull/19) builds and exports the expected entry point. It has not been loaded or launched. Windows bootstrap, sandbox, and native smoke remain separate gates.

See [Linux development and launch](docs/linux-development.md) for the tested setup and [migration verification](docs/migration-verification-matrix.md) for which feature batches have independent evidence.

The [Python UI concept](https://github.com/Chibbit-99/Symul-Browser/tree/2cc77f4493d775b01f43990912dafc0c7c4cd3fe) is a design reference, not the product or a dependency. See [UI direction](docs/ui-direction.md) for how its ideas map to the Rust implementation and [feature claims](docs/feature-claims.md) for ownership and tests.

## How work moves here

Keep the existing work in its original branches until a small reviewed transfer or independent Rust implementation passes the new repository's checks. No old history, TypeScript source, Python runtime, inherited brand assets, live browser profiles or secrets belong in the product. The [migration roadmap](https://github.com/Chibbit-99/scBrowser-in-rust/blob/307f7626c671f98c80355b748a677e56e1daefa2/MIGRATION_ROADMAP.md) explains the cutover and separate approval for distributing installers.
