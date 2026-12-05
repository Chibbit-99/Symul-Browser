# Image-rule ownership: fixture and remaining gate

Symul currently has no image site-rule API or saved rule store. Its Linux
`NavigationIntent` request handler in `src/linux.rs` observes main-frame
navigation; it does not enforce image subresource rules. `session_site_policy`
checks eligibility for Session Links, not content permissions. There is no
parent-site inheritance or child-rule removal behavior to exercise. The
preview uses a temporary CEF profile; that is not a saved image-rule API.

`scripts/linux-image-rule-baseline.sh` uses the existing native Linux smoke
conventions and a disposable profile. It serves the top page at
`127.0.0.1` and the frame and image at `localhost` on a different port.
The cross-origin frame reports the image's load/error and dimensions using
`postMessage`, and the parent checks both origin and frame identity before
setting its title. The script asserts the visible title and makes two requests
for the same image URL, with `Cache-Control: no-store`; it navigates away
between attempts to avoid accepting a stale title. The server only listens on
loopback. This is a **baseline without rules**, not a site-ownership test.

On the Ubuntu CEF setup described in [Linux development](linux-development.md),
with a built `target/debug/symul`, runtime variables configured and `libcef.so`
at `$runtime/libcef.so`, run:

```sh
python3 -m unittest discover -s tests -p test_image_rule_fixture.py -v
xvfb-run -a -s '-screen 0 1024x768x24 -nolisten tcp' \
  bash scripts/linux-image-rule-baseline.sh "$PWD/target/debug/symul" "$runtime/libcef.so"
```

The Python test checks only fixture endpoints and headers; it does not run a
browser. The baseline is also wired into the Ubuntu foundation workflow, but
a workflow run is needed to establish a native result for any particular
revision.

## Blocked acceptance checks

Once Symul has its own rule API and subresource enforcement, extend the native
fixture rather than simulating rules in the server:

1. Assert the initially absent rule, add an image block for the exact top-level
   site, and read it back from the actual store. Confirm the frame's image
   reports failure despite its distinct host and origin.
2. Remove that exact rule, verify the saved state, and navigate again to the
   **same** no-store image URL. Confirm a new server request and image load.
3. Save only a block for the frame/image host, verify it is stored, and confirm
   that the different top-level site still loads the image.
4. If parent-site rules are implemented, use suitable local child/parent host
   names, save both rules, remove only the child, verify both stored states and
   confirm the parent block still applies. The current loopback IP/localhost
   pair does not itself model parent-child host inheritance.

A failed load alone is not enough: the test must verify rule state as well as
the browser outcome, and distinguish a blocked image from an unreachable
fixture. There is no claim here that any of these rule checks currently pass.
