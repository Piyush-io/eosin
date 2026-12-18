// The page's ambient field: a faint hairline grid, a few sparse dashes, and some slow clusters
// of grey glyphs that drift across it, denser glyphs at a cluster's core. It stays low in
// contrast and yields to text. Everything is drawn here; nothing comes from a slide.
"use strict";

(() => {
  const { still, $, $$, clamp, dpr, whileVisible, onTheme, isDark } = window.Eosin;
  const cv = $("[data-field]");
  if (!cv) return;
  const c = cv.getContext("2d");

  const RAMP = ".,:-=+*#%@";
  const LOOKS = {
    light: { grid: "rgba(0,0,0,0.045)", ink: "#2a2a2e", tile: "rgba(0,0,0,0.05)", gain: 0.55 },
    dark: { grid: "rgba(255,255,255,0.045)", ink: "#d6d6da", tile: "rgba(255,255,255,0.05)", gain: 0.5 },
  };
  const ACCENT = { light: "#b3245d", dark: "#f07aae" };
  let theme = isDark() ? "dark" : "light", look = LOOKS[theme];

  // Clusters swim on slow paths that leave and re-enter the screen (positions in screen
  // fractions). Each body is a trail of past head positions, thick at the front, thin behind.
  const schools = [
    { ax: 0.46, ay: 0.34, fx: 0.031, fy: 0.047, px: 0.4, py: 1.9, cx: 0.5, cy: 0.45, len: 46, wide: 2.6, accent: true },
    { ax: 0.5, ay: 0.38, fx: 0.023, fy: 0.037, px: 2.6, py: 0.3, cx: 0.5, cy: 0.5, len: 40, wide: 2.2 },
    { ax: 0.48, ay: 0.36, fx: 0.027, fy: 0.021, px: 4.1, py: 3.3, cx: 0.5, cy: 0.5, len: 42, wide: 2.0 },
    { ax: 0.44, ay: 0.4, fx: 0.019, fy: 0.033, px: 1.2, py: 5.0, cx: 0.5, cy: 0.48, len: 34, wide: 1.7 },
  ];
  const SPACING = 0.8;   // field seconds between two samples of a body
  const pos = (s, t) => [s.cx + s.ax * Math.sin(t * s.fx + s.px) + 0.12 * Math.sin(t * s.fx * 2.7 + s.py),
                         s.cy + s.ay * Math.sin(t * s.fy + s.py) + 0.1 * Math.cos(t * s.fy * 2.3 + s.px)];

  let cell = 22, cols = 0, rows = 0, W = 0, H = 0, r = 1;
  let level = new Float32Array(0), owner = new Uint8Array(0);
  const grid = document.createElement("canvas");
  const atlas = document.createElement("canvas");   // row 0: ink glyphs, row 1: accent glyphs
  const pointer = { x: -1e4, y: -1e4, k: 0, on: false };

  // Each tile keeps its own glyph jitter, so the grid reads as fixed and the clusters reveal it.
  const hash = (x, y, k) => {
    let h = (x * 374761393 + y * 668265263 + k * 2147483647) | 0;
    h = Math.imul(h ^ (h >>> 13), 1274126177);
    return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
  };

  function resize() {
    r = dpr();
    W = innerWidth; H = innerHeight;
    cell = W < 600 ? 18 : 22;
    cv.width = Math.round(W * r); cv.height = Math.round(H * r);
    cols = Math.ceil(W / cell) + 1; rows = Math.ceil(H / cell) + 1;
    level = new Float32Array(cols * rows);
    owner = new Uint8Array(cols * rows);
    paint();
  }

  // The grid and the glyph atlas depend on size and theme only, so they are drawn once.
  function paint() {
    grid.width = cv.width; grid.height = cv.height;
    const g = grid.getContext("2d");
    g.strokeStyle = look.grid;
    g.lineWidth = 1;
    g.beginPath();
    for (let x = 0; x <= cols; x++) { const X = Math.round(x * cell * r) + 0.5; g.moveTo(X, 0); g.lineTo(X, grid.height); }
    for (let y = 0; y <= rows; y++) { const Y = Math.round(y * cell * r) + 0.5; g.moveTo(0, Y); g.lineTo(grid.width, Y); }
    g.stroke();

    const s = Math.round(cell * r);
    atlas.width = s * RAMP.length; atlas.height = s * 2;
    const a = atlas.getContext("2d");
    a.font = `400 ${Math.round(cell * 0.62 * r)}px "JetBrains Mono", ui-monospace, Menlo, monospace`;
    a.textAlign = "center"; a.textBaseline = "middle";
    [look.ink, ACCENT[theme]].forEach((col, row) => {
      a.fillStyle = col;
      for (let i = 0; i < RAMP.length; i++) a.fillText(RAMP[i], i * s + s / 2, row * s + s / 2 + r);
    });
  }

  function stamp(px, py, rad, si) {
    const x0 = Math.max(0, Math.floor((px - rad) / cell)), x1 = Math.min(cols - 1, Math.ceil((px + rad) / cell));
    const y0 = Math.max(0, Math.floor((py - rad) / cell)), y1 = Math.min(rows - 1, Math.ceil((py + rad) / cell));
    for (let y = y0; y <= y1; y++) {
      for (let x = x0; x <= x1; x++) {
        const d = Math.hypot((x + 0.5) * cell - px, (y + 0.5) * cell - py);
        if (d >= rad) continue;
        // A ragged edge: the cut-off wobbles per tile so the outline is cellular, not round.
        const v = (1 - d / rad) * (0.7 + 0.6 * hash(x, y, 1));
        const i = y * cols + x;
        if (v > level[i]) { level[i] = v; owner[i] = si; }
      }
    }
  }

  // Words come first: tiles behind elements marked data-field-quiet fade almost out, with a
  // soft edge one tile wide.
  const quiet = $$("[data-field-quiet]");
  function quieten() {
    for (const el of quiet) {
      const b = el.getBoundingClientRect();
      if (b.bottom < 0 || b.top > H) continue;
      const x0 = Math.max(0, Math.floor((b.left - cell) / cell)), x1 = Math.min(cols - 1, Math.ceil((b.right + cell) / cell));
      const y0 = Math.max(0, Math.floor((b.top - cell) / cell)), y1 = Math.min(rows - 1, Math.ceil((b.bottom + cell) / cell));
      for (let y = y0; y <= y1; y++) {
        for (let x = x0; x <= x1; x++) {
          const cx = (x + 0.5) * cell, cy = (y + 0.5) * cell;
          const out = Math.max(b.left - cx, cx - b.right, b.top - cy, cy - b.bottom, 0) / cell;
          level[y * cols + x] *= 0.12 + 0.88 * clamp(out, 0, 1);
        }
      }
    }
  }

  // How strongly the field shows: full in the opening and the closing, quiet in between.
  let strength = 1, target = 1;
  const loud = new Set();
  const io = new IntersectionObserver((es) => {
    for (const e of es) e.isIntersecting ? loud.add(e.target) : loud.delete(e.target);
    target = loud.size ? 1 : 0.35;
    if (still) redrawStill();
  }, { rootMargin: "-10% 0px -10% 0px" });
  $$("[data-field-loud]").forEach((el) => io.observe(el));

  function draw(t) {
    level.fill(0);
    for (let si = 0; si < schools.length; si++) {
      const s = schools[si];
      for (let k = 0; k < s.len; k++) {
        const [fx, fy] = pos(s, t - k * SPACING);
        const u = k / s.len;
        const wide = s.wide * Math.sin(Math.PI * Math.pow(1 - u, 0.6)) + 0.6;
        stamp(fx * W, fy * H, wide * cell, si);
      }
    }
    if (pointer.k > 0.01) stamp(pointer.x, pointer.y, 3 * cell * pointer.k, 1);
    quieten();

    c.setTransform(1, 0, 0, 1, 0, 0);
    c.clearRect(0, 0, cv.width, cv.height);
    c.globalAlpha = 0.6 + 0.4 * strength;
    c.drawImage(grid, 0, 0);

    const s = Math.round(cell * r), dash = RAMP.indexOf("-");
    for (let y = 0; y < rows; y++) {
      for (let x = 0; x < cols; x++) {
        const i = y * cols + x, v = level[i] * strength;
        const X = Math.round(x * cell * r), Y = Math.round(y * cell * r);
        if (v < 0.05) {
          // Sparse dashes that come and go slowly, like the grid breathing.
          const h = hash(x, y, 3);
          if (h < 0.03) {
            const a = (0.1 + 0.12 * Math.sin(t * 0.35 + h * 400)) * (0.5 + 0.5 * strength);
            if (a > 0.02) { c.globalAlpha = a; c.drawImage(atlas, dash * s, 0, s, s, X, Y, s, s); }
          }
          continue;
        }
        const g = Math.min(RAMP.length - 1, Math.floor(v * RAMP.length * (0.75 + 0.35 * hash(x, y, 5))));
        if (v > 0.55) { c.globalAlpha = (v - 0.55) * 1.4 * look.gain; c.fillStyle = look.tile; c.fillRect(X + r, Y + r, s - r, s - r); }
        const accent = schools[owner[i]].accent && v > 0.75 && hash(x, y, 9) < 0.07;
        c.globalAlpha = Math.min(1, (0.15 + v * 0.85) * look.gain * (accent ? 1.6 : 1));
        c.drawImage(atlas, g * s, accent ? s : 0, s, s, X, Y, s, s);
      }
    }
    c.globalAlpha = 1;
  }

  // Field time runs slowly so the field drifts. At T0 all four clusters are on screen and clear
  // of the opening's words (checked offline), so the still frame is also the first frame.
  const T0 = 2;
  let id = 0, last = 0, clock = T0, prev = 0;
  function tick(now) {
    id = requestAnimationFrame(tick);
    if (now - last < 33) return;        // about 30 frames a second is enough for a slow drift
    const dt = prev ? Math.min(0.1, (now - prev) / 1000) : 0;
    prev = now; last = now;
    clock += dt;
    strength += (target - strength) * Math.min(1, dt * 2.5);
    pointer.k += ((pointer.on ? 1 : 0) - pointer.k) * Math.min(1, dt * 4);
    draw(clock);
  }
  const start = () => { if (!id) { prev = 0; id = requestAnimationFrame(tick); } };
  const stop = () => { cancelAnimationFrame(id); id = 0; };
  // Reduced motion: one still frame, drawn again only when the page moves under it (scroll,
  // resize, theme), so quiet zones and strength still follow the text.
  function redrawStill() { strength = target; draw(T0); }

  resize();
  onTheme(() => { theme = isDark() ? "dark" : "light"; look = LOOKS[theme]; paint(); if (still) redrawStill(); });
  addEventListener("resize", () => { resize(); if (still) redrawStill(); });
  // The glyphs use the web mono; draw the atlas again once it has loaded.
  if (document.fonts) document.fonts.ready.then(() => { paint(); if (still) redrawStill(); });

  if (still) {
    redrawStill();
    addEventListener("scroll", redrawStill, { passive: true });
    return;
  }
  addEventListener("pointermove", (e) => {
    if (e.pointerType !== "mouse") return;
    pointer.x = e.clientX; pointer.y = e.clientY; pointer.on = true;
  }, { passive: true });
  document.documentElement.addEventListener("pointerleave", () => { pointer.on = false; });
  draw(clock);
  whileVisible(cv, start, stop);
})();
