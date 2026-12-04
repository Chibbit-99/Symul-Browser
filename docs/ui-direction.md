# Symul UI direction

Reference: the user's [ui-concept snapshot](https://github.com/Chibbit-99/Symul-Browser/tree/2cc77f4493d775b01f43990912dafc0c7c4cd3fe). Treat the way the prototype feels and behaves as the design input. The implementation is Rust/CEF, not Python/Qt or a Python bridge. This document makes no claims about features already implemented.

## Core chrome

- Start with a compact horizontal tab row and a separate navigation row. Keep a clear selected state, enough room for longer titles, and a recognizable close target.
- Use a current-tab control with a title and tab count that opens a searchable switcher. When space is tight, prioritize that switcher and keep it reachable by keyboard rather than letting the tab strip crowd out navigation.
- In the navigation row, put back, forward, reload/stop and home before a clear address field. Keep the address usable when other actions overflow. Distinguish the actual loaded URL from text being edited.
- Keep bookmark, downloads, extensions and the app menu close at hand. They can arrive incrementally; don't show dead controls in the first usable builds.
- Develop a distinct Symul light/dark palette, with readable text, visible keyboard focus and modest motion. Start with normal OS window controls for the first boot proof; integrate custom window controls only after drag, resize, maximize and accessibility pass on each intended platform.
- Keep trusted browser UI separate from web content. A page must not be able to call privileged chrome actions. Use disposable synthetic pages when exercising chrome actions in CI.

## First reviewable slices

1. Confirm a native window opens, displays a local fixture, and closes with a clean, sandboxed CEF lifecycle on Linux.
2. Build the tab and address models, then verify navigation and focus with a few real tabs and URLs on a local loopback fixture.
3. Implement the compact current-tab switcher and an independently designed visual skin. Test narrow/wide widths, long titles, active/focus state, Escape and keyboard navigation.
4. Add optional commands and additional panels after the baseline. The prototype's command bar, search consolidation, and agent-monitor ideas are design proposals, not part of the first-launch gate.
