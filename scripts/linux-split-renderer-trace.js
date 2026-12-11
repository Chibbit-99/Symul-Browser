// Synthetic loopback fixture only. All receipt state stays in this renderer.
(() => {
  "use strict";
  const options = document.currentScript.dataset;
  const role = options.pane === "A" ? 1 : 2;
  const boundaryPane = Number(options.overlayBoundary);
  const boundaryOverlay = boundaryPane === 1 || boundaryPane === 2;
  const chromeAxis = options.overlayChrome === "1";
  const widths = chromeAxis ? [586, 554] : [496, 241, 240, 487, 320];
  let phase = 0, mask = 0, unexpected = 0, resizes = 0, frames = 0, keys = 0;
  const panel = document.createElement("aside");
  panel.setAttribute("aria-hidden", "true");
  panel.style.cssText = "position:fixed;left:24px;top:112px;display:flex;pointer-events:none";
  const tiles = Array.from({length: 7}, () => {
    const tile = document.createElement("span");
    tile.style.cssText = "display:block;width:12px;height:12px";
    panel.append(tile);
    return tile;
  });
  document.body.append(panel);

  function sample() {
    if (!phase) return;
    const width = chromeAxis ? window.innerHeight : window.innerWidth;
    const index = widths.indexOf(width);
    if (index >= 0) mask |= 1 << index;
    const allowed = chromeAxis ? (phase === 1 ? [586] : [586, 554])
      : phase === 1 ? (role === 1 ? [496, 241] : [496, 240])
      : boundaryPane === 1 ? (role === 1 ? (phase === 2 ? [241, 487] : [487, 240]) : [240])
      : boundaryPane === 2 ? (role === 2 ? (phase === 2 ? [240, 487] : [487, 240]) : [241, 240])
      : (role === 1 ? [240, 487, 320] : [240]);
    if (unexpected === 0) {
      if (chromeAxis && window.innerWidth !== 496) {
        unexpected = 32768 + Math.min(window.innerWidth, 32767);
      } else if (!allowed.includes(width)) {
        unexpected = Math.min(width + 1, 65535);
      }
    }
    [10 * phase + role, width, mask, unexpected, resizes, frames, keys].forEach((value, i) => {
      tiles[i].style.backgroundColor = "#c8" + Math.min(value, 65535).toString(16).padStart(4, "0");
    });
  }

  window.addEventListener("resize", () => {
    if (!phase) return;
    resizes = Math.min(resizes + 1, 65535);
    sample();
  });
  function paint() {
    if (phase) {
      frames = Math.min(frames + 1, 65535);
      sample();
    }
    requestAnimationFrame(paint);
  }
  requestAnimationFrame(paint);
  if (chromeAxis) {
    window.addEventListener("pointerdown", event => {
      if (event.isTrusted && phase && event.clientY < 32) {
        keys |= 16;
        sample();
      }
    });
  }
  window.addEventListener("keydown", event => {
    if (!event.isTrusted || event.repeat || event.ctrlKey || event.shiftKey ||
        event.altKey || event.metaKey) return;
    if ((event.key === "m" && phase === 0) || (event.key === "v" && phase === 1) ||
        (boundaryOverlay && role === boundaryPane && event.key === "w" && phase === 2)) {
      phase++;
      mask = unexpected = resizes = frames = keys = 0;
    } else if (chromeAxis && phase) {
      if (["q", "z", "x", "F8"].includes(event.key)) keys |= 1;
      if (event.key === "u") keys |= 4;
      if (event.key === "i") keys |= 8;
    } else if (phase === 2 && event.key === "x") {
      keys |= 1;
    } else if (phase === 2 && event.key === "y") {
      keys |= 2;
    } else if (boundaryOverlay && phase >= 2 && event.key === "u") {
      keys |= 4;
    } else if (boundaryOverlay && phase >= 2 && event.key === "i") {
      keys |= 8;
    }
    sample();
  });
})();
