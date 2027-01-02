// The page's working demos. Each one runs only while it is on screen (Eosin.loop / whileVisible),
// and with reduced motion each one draws its final state once.
"use strict";
(() => {
  const { root, still, $, $$, clamp, ease, dpr, whileVisible, loop, fitCanvas, onTheme, isDark } = window.Eosin;

  // ---- Theme -------------------------------------------------------------------------------
  $(".theme").addEventListener("click", () => {
    root.dataset.theme = isDark() ? "light" : "dark";
    try { localStorage.setItem("theme", root.dataset.theme); } catch {}
  });

  // ---- Reveal once on scroll -----------------------------------------------------------------
  const seen = new IntersectionObserver((es) => {
    for (const e of es) if (e.isIntersecting) { e.target.classList.add("is-in"); seen.unobserve(e.target); }
  }, { rootMargin: "0px 0px -8% 0px" });
  $$(".reveal, .focus, .measure").forEach((el) => seen.observe(el));

  // ---- Tissue ------------------------------------------------------------------------------
  const small = innerWidth < 700;
  const T = Tissue.make({ w: small ? 1400 : 2000, h: small ? 910 : 1300, seed: 7 });
  const he = T.render("he");
  const later = (fn) => (window.requestIdleCallback ? requestIdleCallback(fn, { timeout: 600 }) : setTimeout(fn, 60));

  // Draws a crop of one stain into a canvas, covering it.
  function cover(cv, stain, crop) {
    const [w, h] = fitCanvas(cv);
    const src = T.render(stain);
    const c = cv.getContext("2d");
    const [sx, sy, sw, sh] = crop || [0, 0, src.width, src.height];
    const s = Math.max(w / sw, h / sh);
    c.imageSmoothingQuality = "high";
    c.drawImage(src, sx + (sw - w / s) / 2, sy + (sh - h / s) / 2, w / s, h / s, 0, 0, w, h);
  }

  // Glands near the middle make good places for a view to visit.
  const stops = T.glands
    .filter((g) => T.mask(g.x, g.y) > 0.8)
    .sort((a, b) => Math.hypot(a.x - T.w / 2, a.y - T.h / 2) - Math.hypot(b.x - T.w / 2, b.y - T.h / 2))
    .slice(0, 24);
  const stop = (i) => stops[i % stops.length] || { x: T.w / 2, y: T.h / 2, rx: 30, ry: 20, a: 0 };

  // A view: centre and scale (CSS px per tissue px), drawn into a canvas.
  function drawView(c, src, v, w, h, r) {
    const sw = w / (v.s * r), sh = h / (v.s * r);
    c.drawImage(src, v.x - sw / 2, v.y - sh / 2, sw, sh, 0, 0, w, h);
  }
  function keepInside(v, cssW, cssH) {
    const hw = cssW / v.s / 2, hh = cssH / v.s / 2;
    v.x = clamp(v.x, Math.min(hw, T.w / 2), Math.max(T.w - hw, T.w / 2));
    v.y = clamp(v.y, Math.min(hh, T.h / 2), Math.max(T.h - hh, T.h / 2));
  }

  // Drag to pan. Calls back with the move in CSS px.
  function draggable(el, onMove, onStart, onEnd) {
    let last = null;
    el.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      last = [e.clientX, e.clientY];
      el.setPointerCapture(e.pointerId);
      onStart && onStart();
    });
    el.addEventListener("pointermove", (e) => {
      if (!last) return;
      onMove(e.clientX - last[0], e.clientY - last[1]);
      last = [e.clientX, e.clientY];
    });
    const end = () => { if (last) { last = null; onEnd && onEnd(); } };
    el.addEventListener("pointerup", end);
    el.addEventListener("pointercancel", end);
  }

  // ---- 1. Hero: a real screenshot of the app, with a loupe drifting over it -------------------
  // The image is the app itself (a public OpenSlide test slide). The page only adds a lens that
  // shows the screenshot's own pixels larger; it never draws a version of the app.
  {
    const fig = $("[data-shot]"), img = $("img", fig), cv = $("[data-loupe]", fig);
    const source = $("source", fig);
    const files = { dark: source.getAttribute("srcset"), light: img.getAttribute("src") };

    // <picture> follows the system setting; the page toggle overrides it.
    function pickShot() {
      if (!root.dataset.theme) return;
      const want = files[isDark() ? "dark" : "light"];
      source.remove();
      if (!img.src.endsWith(want)) img.src = want;
    }
    pickShot();
    onTheme(pickShot);
    // Until the screenshot files exist, show nothing rather than a broken image.
    const settle = () => { fig.hidden = !img.naturalWidth; };
    img.addEventListener("load", settle);
    img.addEventListener("error", settle);
    if (img.complete) settle();

    if (!still) {
      const c = cv.getContext("2d");
      const ZOOM = 1.8;
      const lens = { x: 0.62, y: 0.55 };                 // centre, as fractions of the image
      let aim = null;                                    // the pointer, while it is over the image
      fig.addEventListener("pointermove", (e) => {
        if (e.pointerType !== "mouse") return;
        const b = fig.getBoundingClientRect();
        aim = { x: (e.clientX - b.left) / b.width, y: (e.clientY - b.top) / b.height };
      });
      fig.addEventListener("pointerleave", () => { aim = null; });

      let prev = 0;
      loop(fig, (now) => {
        if (!img.complete || !img.naturalWidth) return;
        const [w, h, r] = fitCanvas(cv);
        const dt = prev ? Math.min(0.05, (now - prev) / 1000) : 0;
        prev = now;
        // With a mouse over the image the lens sits exactly under the pointer, with no easing,
        // as a native cursor does. Left alone, it drifts slowly.
        if (aim) {
          lens.x = aim.x;
          lens.y = aim.y;
        } else {
          const t = now / 1000;
          const k = Math.min(1, dt * 1.5);
          lens.x += (0.5 + 0.3 * Math.sin(t * 0.13) - lens.x) * k;
          lens.y += (0.55 + 0.22 * Math.sin(t * 0.19 + 1) - lens.y) * k;
        }

        const R = Math.min(w, h) * 0.17, X = lens.x * w, Y = lens.y * h;
        const sx = img.naturalWidth / w, sy = img.naturalHeight / h;   // image px per canvas px
        const half = R / ZOOM;
        c.clearRect(0, 0, w, h);
        c.save();
        c.beginPath(); c.arc(X, Y, R, 0, Math.PI * 2); c.clip();
        c.imageSmoothingQuality = "high";
        c.drawImage(img, (X - half) * sx, (Y - half) * sy, half * 2 * sx, half * 2 * sy, X - R, Y - R, R * 2, R * 2);
        c.restore();
        c.strokeStyle = "rgba(255,255,255,.75)";
        c.lineWidth = r;
        c.beginPath(); c.arc(X, Y, R, 0, Math.PI * 2); c.stroke();
        c.strokeStyle = "rgba(0,0,0,.35)";
        c.beginPath(); c.arc(X, Y, R + r, 0, Math.PI * 2); c.stroke();
      });
    }
  }

  // ---- 2. Library: the selection walks the cases the way the arrow keys do ---------------------
  later(() => {
    const box = $("[data-library]"), list = $(".cases", box), chip = $("[data-pressed]", box);
    const cases = [
      { name: "Case 04", stains: ["he", "ki67", "ck7"] },
      { name: "Case 07", stains: ["he", "ki67", "ck7", "brg1"] },
      { name: "Case 11", stains: ["he", "brg1"] },
      { name: "Case 12", stains: ["he", "ki67", "ck7", "brg1"] },
    ];
    const label = { he: "H&E", ki67: "Ki-67", ck7: "CK7", brg1: "BRG1" };
    cases.forEach((cs, i) => {
      const li = document.createElement("li");
      li.className = "case";
      li.innerHTML = `<div><b>${cs.name}</b><small>${cs.stains.length} slides</small></div><div class="slides"></div>`;
      const row = $(".slides", li);
      const g = stop(i * 7 + 2);
      for (const s of cs.stains) {
        const t = document.createElement("canvas");
        t.setAttribute("role", "img");
        t.setAttribute("aria-label", `${cs.name}, ${label[s]}`);
        row.append(t);
      }
      list.append(li);
      requestAnimationFrame(() => $$("canvas", row).forEach((t, k) => cover(t, cs.stains[k], [g.x - 260, g.y - 260, 520, 520])));
    });

    let at = [1, 0];
    function show() {
      $$(".case", list).forEach((li, i) => {
        li.classList.toggle("is-on", i === at[0]);
        $$("canvas", li).forEach((t, k) => t.classList.toggle("is-on", i === at[0] && k === at[1]));
      });
    }
    show();
    if (still) return;
    const keys = ["↓", "↓", "↓", "→", "↓", "→", "↑", "←", "←", "↑"];
    let step = 0, timer = 0;
    function press() {
      const k = keys[step++ % keys.length];
      if (k === "↓") at[1] = Math.min(at[1] + 1, cases[at[0]].stains.length - 1);
      if (k === "↑") at[1] = Math.max(at[1] - 1, 0);
      if (k === "→") at = [Math.min(at[0] + 1, cases.length - 1), 0];
      if (k === "←") at = [Math.max(at[0] - 1, 0), 0];
      chip.textContent = k;
      chip.classList.add("is-down");
      setTimeout(() => chip.classList.remove("is-down"), 160);
      show();
    }
    whileVisible(box, () => { timer = setInterval(press, 1100); }, () => clearInterval(timer));
  });

  // ---- 3. Pyramid: the coarse level lands whole, then each finer level tile by tile -------------
  later(() => {
    const fig = $("[data-pyramid]"), readout = $("[data-readout]");
    const layers = $$(".layer", fig).map((cv) => ({ cv, L: +cv.dataset.level }));   // top (3) to bottom (0)
    const labels = $$(".iso-labels span", fig);
    const g = stop(3);
    const crop = [g.x - 220, g.y - 220, 440, 440];

    // The SVG drawing: dashed lines between the layer corners and a short leader to each label.
    // Numbers match the CSS: centre x 34, half width 28.28, half height 14.14, centre y 20.14 + 20i.
    const svg = $(".iso-lines", fig), NS = "http://www.w3.org/2000/svg";
    const cx = 34, hw = 28.28, hh = 14.14, cy = (i) => 20.14 + 20 * i;
    const line = (x1, y1, x2, y2, cls) => {
      const l = document.createElementNS(NS, "line");
      Object.entries({ x1, y1, x2, y2 }).forEach(([k, v]) => l.setAttribute(k, v));
      if (cls) l.setAttribute("class", cls);
      svg.append(l);
    };
    for (let i = 0; i < 3; i++) {
      line(cx - hw, cy(i), cx - hw, cy(i + 1), "dash");
      line(cx + hw, cy(i), cx + hw, cy(i + 1), "dash");
      line(cx, cy(i) + hh, cx, cy(i + 1) + hh, "dash");
    }
    for (let i = 0; i < 4; i++) line(cx + hw + 1.5, cy(i), 66.5, cy(i));

    // Each level: the same crop, each level three times coarser than the one below it, cut into
    // 2^(3-L) tiles a side. The steps are exaggerated so the difference reads at this size.
    const sources = new Map();
    function source(L, size) {
      const key = `${L}:${size}`;
      if (!sources.has(key)) {
        const s = document.createElement("canvas");
        s.width = s.height = Math.max(4, Math.round(size / 3 ** L));
        const c = s.getContext("2d");
        c.imageSmoothingQuality = "high";
        c.drawImage(he, ...crop, 0, 0, s.width, s.height);
        sources.set(key, s);
      }
      return sources.get(key);
    }
    const tilesOf = (L) => 2 ** (3 - L);
    const state = layers.map(({ L }) => ({ order: [], shown: 0, total: tilesOf(L) ** 2 }));

    function paint(k) {
      const { cv, L } = layers[k];
      const [w] = fitCanvas(cv);
      const c = cv.getContext("2d");
      const st = state[k], n = tilesOf(L), tile = w / n, src = source(L, w);
      c.clearRect(0, 0, w, w);
      c.imageSmoothingEnabled = false;
      for (let i = 0; i < st.shown; i++) {
        const t = st.order[i], tx = t % n, ty = (t / n) | 0, sx = src.width / n;
        c.drawImage(src, tx * sx, ty * sx, sx, sx, Math.floor(tx * tile), Math.floor(ty * tile), Math.ceil(tile), Math.ceil(tile));
      }
      // The tile grid, faint, over the image.
      c.strokeStyle = isDark() ? "rgba(255,255,255,.22)" : "rgba(20,20,26,.16)";
      c.lineWidth = Math.max(1, dpr() / 2);
      c.beginPath();
      for (let i = 1; i < n; i++) { const p = Math.round(i * tile) + 0.5; c.moveTo(p, 0); c.lineTo(p, w); c.moveTo(0, p); c.lineTo(w, p); }
      c.stroke();
    }
    function setLabel(k, text) {
      labels.forEach((el, i) => el.classList.toggle("is-on", i === k));
      readout.textContent = text;
    }
    function reset() {
      state.forEach((st) => { st.order = Array.from({ length: st.total }, (_, i) => i).sort(() => Math.random() - 0.5); st.shown = 0; });
      layers.forEach((_, k) => paint(k));
    }

    if (still) {
      reset();
      state.forEach((st, k) => { st.shown = st.total; paint(k); });
      setLabel(3, "Level 0 · 64 of 64 tiles");
      addEventListener("resize", () => layers.forEach((_, k) => paint(k)));
      return;
    }

    let k = 0, hold = 0, last = 0;
    reset();
    loop(fig, (now) => {
      if (now - last < 60) return;
      last = now;
      if (hold) { if (now < hold) return; hold = 0; k = 0; reset(); }
      const st = state[k];
      // Coarse lands whole; each finer level lands a few tiles at a time.
      st.shown = k === 0 ? st.total : Math.min(st.total, st.shown + Math.max(1, st.total >> 4));
      paint(k);
      setLabel(k, `Level ${layers[k].L} · ${st.shown} of ${st.total} tiles`);
      if (st.shown >= st.total) { if (++k >= layers.length) { hold = now + 2600; k = layers.length - 1; } }
    });
    addEventListener("resize", () => layers.forEach((_, i) => paint(i)));
  });

  // ---- 4. Display: the four settings, applied to the pixels ------------------------------------
  later(() => {
    const cv = $("[data-tune]"), form = $("[data-sliders]");
    const g = stop(9);
    cv.width = 960; cv.height = 640;
    const c = cv.getContext("2d", { willReadFrequently: true });
    c.drawImage(he, g.x - 330, g.y - 220, 660, 440, 0, 0, 960, 640);
    const base = c.getImageData(0, 0, 960, 640);
    const out = c.createImageData(960, 640);
    const lut = new Uint8ClampedArray(256);
    let queued = false;

    function apply() {
      queued = false;
      const f = Object.fromEntries(new FormData(form).entries());
      const b = +f.brightness, k = +f.contrast, gm = +f.gamma, sat = +f.saturation;
      for (const inp of $$("input", form)) inp.nextElementSibling.value = (+inp.value).toFixed(2);
      for (let i = 0; i < 256; i++) {
        let v = i / 255 + b;
        v = (v - 0.5) * k + 0.5;
        v = Math.pow(clamp(v, 0, 1), 1 / gm);
        lut[i] = v * 255;
      }
      const s = base.data, d = out.data;
      for (let i = 0; i < s.length; i += 4) {
        const r = lut[s[i]], gg = lut[s[i + 1]], bb = lut[s[i + 2]];
        const y = 0.2126 * r + 0.7152 * gg + 0.0722 * bb;
        d[i] = y + (r - y) * sat; d[i + 1] = y + (gg - y) * sat; d[i + 2] = y + (bb - y) * sat; d[i + 3] = 255;
      }
      c.putImageData(out, 0, 0);
    }
    const queue = () => { if (!queued) { queued = true; requestAnimationFrame(apply); } };
    form.addEventListener("input", queue);
    form.addEventListener("reset", () => setTimeout(queue));
    form.addEventListener("submit", (e) => e.preventDefault());
    apply();
  });

  // ---- 5. Compare: four stains, linked or not -------------------------------------------------
  later(() => {
    const box = $("[data-compare]"), btn = $("[data-link]"), lbl = $("[data-link-label]");
    const panes = $$(".pane", box).map((el) => ({ el, cv: $("canvas", el), src: null, stain: $("canvas", el).dataset.stain, off: [0, 0] }));
    const v = { x: stop(2).x, y: stop(2).y, s: 1.15 };
    let linked = true, held = null;

    panes.forEach((p) => later(() => { p.src = T.render(p.stain); }));
    function setLinked(on) {
      linked = on;
      btn.setAttribute("aria-pressed", String(on));
      lbl.textContent = on ? "Linked" : "Unlinked";
      if (on) panes.forEach((p) => { p.off = [0, 0]; });
      if (still) frame(0);
    }
    btn.addEventListener("click", () => setLinked(!linked));
    addEventListener("keydown", (e) => {
      if (e.key.toLowerCase() !== "l" || e.metaKey || e.ctrlKey || e.altKey || /INPUT|TEXTAREA|SELECT/.test(e.target.tagName)) return;
      const r = box.getBoundingClientRect();
      if (r.bottom > 0 && r.top < innerHeight) setLinked(!linked);
    });

    panes.forEach((p) => draggable(p.cv, (dx, dy) => {
      if (linked) { v.x -= dx / v.s; v.y -= dy / v.s; }
      else { p.off[0] -= dx / v.s; p.off[1] -= dy / v.s; }
      if (still) frame(0);
    }, () => { held = p; p.el.classList.add("is-focus"); }, () => { held = null; p.el.classList.remove("is-focus"); }));

    function frame(now) {
      if (!still && !held) {
        v.x += Math.cos(now / 3100) * 0.35;
        v.y += Math.sin(now / 2300) * 0.25;
        if (!linked) panes.forEach((p, i) => { p.off[0] += Math.sin(now / 900 + i * 2) * 0.25; p.off[1] += Math.cos(now / 1100 + i) * 0.2; });
      }
      for (const p of panes) {
        if (!p.src) continue;
        const [w, h, r] = fitCanvas(p.cv);
        const pv = { x: v.x + p.off[0], y: v.y + p.off[1], s: v.s };
        keepInside(pv, p.cv.clientWidth, p.cv.clientHeight);
        drawView(p.cv.getContext("2d"), p.src, pv, w, h, r);
      }
    }
    if (still) { panes.forEach((p) => { p.src = T.render(p.stain); }); frame(0); addEventListener("resize", () => frame(0)); return; }
    loop(box, frame);
  });

  // ---- 6. Measure: a ruler across a gland; the readout counts up with the line ------------------
  later(() => {
    const sec = $(".measure"), cv = $("[data-measure]"), out = $("[data-microns]");
    const g = stop(5);
    // The ruler runs from x 150 to 450 of a 600-wide drawing (the SVG viewBox), so it spans half
    // the crop; the crop is centred on a gland and 260 tissue px wide.
    const crop = [g.x - 130, g.y - 65, 260, 130];
    const draw = () => cover(cv, "he", crop);
    draw();
    addEventListener("resize", draw);
    const target = 120.0;
    if (still) { out.textContent = `${target.toFixed(1)} µm`; return; }
    new IntersectionObserver(([e], o) => {
      if (!e.isIntersecting) return;
      o.disconnect();
      const t0 = performance.now() + 200;
      const tick = (now) => {
        const k = ease(clamp((now - t0) / 1400, 0, 1));
        out.textContent = `${(target * k).toFixed(1)} µm`;
        if (k < 1) requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    }, { rootMargin: "0px 0px -15% 0px" }).observe(sec);
  });

  // ---- 7. Count: a box on the Ki-67 stain; the nuclei in it are outlined and counted -----------
  // The count is the drawing's own: how many nuclei lie in the box, and how many it stained.
  later(() => {
    const fig = $("[data-count]"), base = $(".counter-tissue", fig), marks = $(".counter-marks", fig), tally = $(".tally", fig);
    const ctx = marks.getContext("2d");
    const W = 330, H = 220, STAIN = "ki67";
    const RED = "#ff2d20", BLUE = "#00a8ff";
    const inside = ([x0, y0, x1, y1]) => T.cells.filter((c) => c.x >= x0 && c.x < x1 && c.y >= y0 && c.y < y1);
    const share = (cells) => cells.filter((c) => T.isPositive(STAIN, c)).length / Math.max(1, cells.length);
    const first = (g) => [g.x - 80, g.y - 62, g.x + 70, g.y + 50];
    // Open on a field with a fair mix of both.
    const spot = stops.slice().sort((a, b) => Math.abs(share(inside(first(a))) - 0.3) - Math.abs(share(inside(first(b))) - 0.3))[0] || stop(0);
    const origin = [spot.x - W / 2, spot.y - H / 2];

    let box = first(spot), found = inside(box), grown = 0, swept = 0, drawing = false, run = 0;

    function draw() {
      const [w, , r] = fitCanvas(marks);
      const k = w / W;                                     // canvas px a tissue px
      const x1 = box[0] + (box[2] - box[0]) * grown, y1 = box[1] + (box[3] - box[1]) * grown;
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.clearRect(0, 0, marks.width, marks.height);
      ctx.setTransform(k, 0, 0, k, -origin[0] * k, -origin[1] * k);
      const upTo = box[0] + (box[2] - box[0]) * swept;
      const seen = found.filter((c) => c.x <= upTo);
      ctx.lineWidth = (1.25 * r) / k;
      for (const c of seen) {
        ctx.strokeStyle = T.isPositive(STAIN, c) ? RED : BLUE;
        T.outline(ctx, c, 1.25);
        ctx.stroke();
      }
      const accent = getComputedStyle(root).getPropertyValue("--accent");
      ctx.strokeStyle = accent;
      ctx.lineWidth = (1.5 * r) / k;
      ctx.strokeRect(box[0], box[1], x1 - box[0], y1 - box[1]);
      tally.hidden = swept === 0;
      if (tally.hidden) return;
      const n = seen.length;
      tally.textContent = n ? `${n} ${n === 1 ? "cell" : "cells"} · ${(share(seen) * 100).toFixed(1)}% positive` : "No cells found";
      const css = k / r, left = (box[0] - origin[0]) * css, top = (box[3] - origin[1]) * css + 8;
      tally.style.left = `${clamp(left, 8, Math.max(8, marks.clientWidth - tally.offsetWidth - 8))}px`;
      tally.style.top = `${clamp(top, 8, marks.clientHeight - tally.offsetHeight - 8)}px`;
    }
    function tissue() { cover(base, STAIN, [...origin, W, H]); draw(); }

    // The box opens (unless it was drawn by hand), then the outlines sweep across it.
    function play(open) {
      cancelAnimationFrame(run);
      if (still) { grown = swept = 1; draw(); return; }
      const t0 = performance.now() + (open ? 0 : -700);
      const tick = (now) => {
        grown = ease(clamp((now - t0) / 700, 0, 1));
        swept = clamp((now - t0 - 700) / 700, 0, 1);
        draw();
        if (swept < 1) run = requestAnimationFrame(tick);
      };
      run = requestAnimationFrame(tick);
    }

    let from = null;
    const at = (e) => {
      const b = marks.getBoundingClientRect();
      return [origin[0] + clamp((e.clientX - b.left) / b.width, 0, 1) * W, origin[1] + clamp((e.clientY - b.top) / b.height, 0, 1) * H];
    };
    const before = () => ({ box, found });
    let kept = before();
    marks.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      from = at(e);
      kept = before();
      marks.setPointerCapture(e.pointerId);
    });
    marks.addEventListener("pointermove", (e) => {
      if (!from) return;
      const p = at(e);
      if (!drawing && Math.hypot(p[0] - from[0], p[1] - from[1]) < 3) return;
      drawing = true;
      cancelAnimationFrame(run);
      box = [Math.min(from[0], p[0]), Math.min(from[1], p[1]), Math.max(from[0], p[0]), Math.max(from[1], p[1])];
      found = []; grown = 1; swept = 0;
      draw();
    });
    const end = (e) => {
      if (!from) return;
      from = null;
      if (!drawing) return;
      drawing = false;
      if (e.type === "pointercancel") { ({ box, found } = kept); swept = 1; draw(); return; }
      found = inside(box);
      play(false);
    };
    marks.addEventListener("pointerup", end);
    marks.addEventListener("pointercancel", end);

    tissue();
    addEventListener("resize", tissue);
    onTheme(draw);
    if (still) { play(true); return; }
    new IntersectionObserver(([e], o) => {
      if (!e.isIntersecting) return;
      o.disconnect();
      if (!drawing) setTimeout(() => { if (!from && !swept) play(true); }, 300);
    }, { rootMargin: "0px 0px -25% 0px" }).observe(fig);
  });

  // ---- 8. Keys: each key lights up with what it does --------------------------------------
  {
    const box = $("[data-keys]"), ul = $("ul", box), label = $("[data-key-label]");
    const keys = [
      ["↓", "Next slide of the case"], ["→", "Next case"], ["↩", "Open the selected slide"], ["⌘↑", "Back to the library"],
      ["1", "2.5x"], ["4", "20x"], ["5", "40x"], ["0", "Fit the slide"], ["+", "Zoom in"], ["M", "Minimap"],
      ["C", "Add the case's next slide"], ["L", "Link or unlink the slides"], ["R", "Measure"], ["T", "Count cells"], ["⇧C", "Display settings"],
      ["E", "Export the view"], ["⌘\\", "Hide or show both side panels"], ["⌘,", "Settings"], ["?", "Every shortcut"],
    ];
    for (const [k, what] of keys) {
      const li = document.createElement("li");
      const cap = document.createElement("span");
      cap.className = "keycap"; cap.title = what; cap.textContent = k;
      li.append(cap);
      ul.append(li);
    }
    const items = $$("li", ul);
    let i = 0, timer = 0;
    function next() {
      items.forEach((li, k) => li.classList.toggle("is-on", k === i));
      label.classList.add("is-out");
      const at = i;
      setTimeout(() => { label.textContent = keys[at][1]; label.classList.remove("is-out"); }, 180);
      i = (i + 1) % keys.length;
    }
    if (still) { items[0].classList.add("is-on"); }
    else whileVisible(box, () => { next(); timer = setInterval(next, 1500); }, () => clearInterval(timer));
  }

  // ---- 9. Terminal: real commands, typed once ------------------------------------------------
  {
    const box = $("[data-term]"), code = $("code", box);
    const lines = [
      ["c", "# Once: put the eosin command on your PATH"],
      ["$", "ln -sf /Applications/Eosin.app/Contents/MacOS/eosin ~/.local/bin/eosin"],
      ["c", "# Once: give your agent Eosin's tools"],
      ["$", "claude mcp add eosin -- eosin mcp"],
      ["c", "# If Eosin is closed, the agent starts it (launch_viewer)"],
      ["", ""],
      ["c", "# Or drive it yourself from a script"],
      ["$", `eosin ctl open '{"paths": ["Case 07/HE.svs"]}'`],
      ["$", `eosin ctl zoom '{"mag": 20}'`],
      ["$", `eosin ctl screenshot '{"path": "view.png"}'`],
      ["c", "# Eosin asks you before the first screenshot"],
    ];
    // Build every line once; typing only changes text, so nothing is re-created.
    const rows = lines.map(([kind]) => {
      const row = document.createElement("span");
      row.className = "ln";
      if (kind === "$") { const p = document.createElement("span"); p.className = "p"; p.textContent = "$ "; row.append(p); }
      const text = document.createElement("span");
      if (kind === "c") text.className = "c";
      row.append(text);
      code.append(row);
      return { row, text };
    });
    const caret = document.createElement("span");
    caret.className = "caret";
    // Lines not reached yet keep their space but stay hidden, so the window never jumps.
    const show = (typed) => {
      let start = 0, at = 0;
      lines.forEach(([, t], n) => {
        const reached = n === 0 || typed > start || (!t && typed >= start);
        rows[n].text.textContent = t.slice(0, Math.max(0, typed - start));
        rows[n].row.style.visibility = reached ? "visible" : "hidden";
        if (reached) at = n;
        start += t.length;
      });
      rows[at].row.append(caret);
    };
    const total = lines.reduce((a, [, t]) => a + t.length, 0);
    if (still) { show(total); caret.remove(); return; }
    show(0);
    new IntersectionObserver(([e], o) => {
      if (!e.isIntersecting) return;
      o.disconnect();
      let typed = 0;
      const step = () => {
        typed = Math.min(total, typed + 2);
        show(typed);
        const n = rows.findIndex((r) => r.row.contains(caret));
        if (typed < total) setTimeout(step, lines[n][0] === "c" ? 12 : 26);
      };
      step();
    }, { rootMargin: "0px 0px -20% 0px" }).observe(box);
  }
})();
