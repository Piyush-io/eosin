// Draws a made-up piece of tissue: one layout of glands, stroma and nuclei, rendered in
// several stains. Nothing here comes from a patient slide.
//
// The aim is a microscope look, not an illustration: muted stain colours, small irregular
// nuclei with uneven chromatin, thin epithelium around uneven lumens, fine collagen fibres
// and a slight optical softness.
"use strict";

window.Tissue = (() => {
  const rng = (seed) => () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };

  // Smooth value noise in 0..1, period 256 cells.
  function valueNoise(seed, cell) {
    const r = rng(seed);
    const g = new Float32Array(256 * 256);
    for (let i = 0; i < g.length; i++) g[i] = r();
    const s = (t) => t * t * (3 - 2 * t);
    return (x, y) => {
      x /= cell; y /= cell;
      const xi = Math.floor(x), yi = Math.floor(y);
      const xf = s(x - xi), yf = s(y - yi);
      const x0 = xi & 255, x1 = (xi + 1) & 255, y0 = (yi & 255) * 256, y1 = ((yi + 1) & 255) * 256;
      const a = g[y0 + x0], b = g[y0 + x1], c = g[y1 + x0], d = g[y1 + x1];
      return a + (b - a) * xf + (c - a) * yf + (a - b - c + d) * xf * yf;
    };
  }

  function fbm(seed, cell, octaves) {
    const layers = Array.from({ length: octaves }, (_, i) => valueNoise(seed + i * 101, cell / 2 ** i));
    return (x, y) => {
      let v = 0, amp = 0.5, sum = 0;
      for (const n of layers) { v += n(x, y) * amp; sum += amp; amp *= 0.5; }
      return v / sum;
    };
  }

  const smooth = (a, b, x) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t); };

  // How each stain colours the same structures, as r, g, b. Muted on purpose: real stains are
  // pastel on bright glass, and nuclei are dark blue-violet rather than saturated purple.
  const STAINS = {
    he:   { glass: [241, 238, 241], stroma: [222, 176, 199], fiber: [196, 132, 168], epi: [210, 166, 196], lumen: [244, 240, 243],
            neg: [76, 58, 118], dark: [52, 38, 92], pos: null },
    ki67: { glass: [240, 238, 235], stroma: [225, 220, 220], fiber: [206, 200, 203], epi: [219, 213, 216], lumen: [242, 240, 237],
            neg: [116, 124, 164], dark: [92, 100, 146], pos: [104, 68, 40] },
    ck7:  { glass: [240, 238, 235], stroma: [226, 221, 221], fiber: [208, 201, 204], epi: [184, 142, 104], lumen: [242, 240, 237],
            neg: [112, 120, 162], dark: [92, 100, 146], pos: null },
    brg1: { glass: [240, 238, 235], stroma: [224, 219, 219], fiber: [205, 199, 202], epi: [218, 212, 215], lumen: [242, 240, 237],
            neg: [114, 122, 164], dark: [92, 100, 146], pos: [98, 64, 38] },
  };

  function make({ w, h, seed = 7 }) {
    const r = rng(seed);
    const shape = fbm(seed, w * 0.32, 4);
    const grain = fbm(seed + 9, 26, 3);
    const shade = valueNoise(seed + 17, 220);
    const flow = valueNoise(seed + 3, 170);
    const lymph = valueNoise(seed + 5, 120);
    const hot = valueNoise(seed + 11, 150);
    const loss = valueNoise(seed + 13, 260);

    const mask = (x, y) => {
      const ex = (x - w / 2) / (w * 0.47), ey = (y - h / 2) / (h * 0.45);
      return shape(x, y) * 1.15 + 0.42 - (ex * ex + ey * ey) * 0.62;
    };

    // Glands: uneven loops, kept apart from each other, inside the tissue. `edge(t)` is the
    // outline's radius factor at angle t, so no two glands share the same shape.
    const glands = [];
    for (let i = 0; i < 1200 && glands.length < Math.round((w * h) / 15000); i++) {
      const x = r() * w, y = r() * h;
      if (mask(x, y) < 0.72) continue;
      const rx = 12 + r() * 30, ry = rx * (0.5 + r() * 0.45), a = r() * Math.PI;
      if (glands.some((g) => Math.hypot(g.x - x, g.y - y) < g.rx + rx + 14)) continue;
      const p1 = r() * 6.3, p2 = r() * 6.3, k1 = 0.06 + r() * 0.1, k2 = 0.03 + r() * 0.07;
      glands.push({ x, y, rx, ry, a, edge: (t) => 1 + k1 * Math.sin(3 * t + p1) + k2 * Math.sin(5 * t + p2) });
    }
    const inGland = (x, y, pad) => glands.some((g) => {
      const c = Math.cos(-g.a), s = Math.sin(-g.a), dx = x - g.x, dy = y - g.y;
      const u = (dx * c - dy * s) / (g.rx + pad), v = (dx * s + dy * c) / (g.ry + pad);
      return u * u + v * v < 1;
    });
    const onGland = (g, t, k) => {
      const e = g.edge(t) * k, px = Math.cos(t) * g.rx * e, py = Math.sin(t) * g.ry * e;
      const c = Math.cos(g.a), s = Math.sin(g.a);
      return [g.x + px * c - py * s, g.y + px * s + py * c];
    };

    // Nuclei. Each carries what every stain needs to know about it, and its own outline jitter.
    const cells = [];
    const jitter = () => Array.from({ length: 7 }, () => 0.82 + r() * 0.36);
    for (const g of glands) {
      const per = Math.PI * (g.rx + g.ry);
      const n = Math.round(per / 4.4);
      for (let k = 0; k < n; k++) {
        const t = (k / n) * Math.PI * 2 + (r() - 0.5) * 0.06;
        const [x, y] = onGland(g, t, 0.83 + (r() - 0.5) * 0.06);
        cells.push({ x, y, rx: 1.3 + r() * 0.6, ry: 2.4 + r() * 1.1, a: Math.atan2(y - g.y, x - g.x) + Math.PI / 2,
                     kind: "epi", p: r(), q: r(), j: jitter() });
      }
    }
    const tries = Math.round(w * h * 0.0055);
    for (let i = 0; i < tries; i++) {
      const x = r() * w, y = r() * h;
      const m = mask(x, y);
      if (m < 0.52 || r() > smooth(0.52, 0.7, m) || inGland(x, y, 4)) continue;
      const isLymph = r() < 0.1 + smooth(0.62, 0.8, lymph(x, y)) * 0.6;
      cells.push(isLymph
        ? { x, y, rx: 1.7 + r() * 0.4, ry: 1.8 + r() * 0.4, a: r() * 3, kind: "lymph", p: r(), q: r(), j: jitter() }
        : { x, y, rx: 0.7 + r() * 0.45, ry: 2.6 + r() * 2.2, a: flow(x, y) * Math.PI * 2 + (r() - 0.5) * 0.5, kind: "fib", p: r(), q: r(), j: jitter() });
    }

    const positive = {
      ki67: (c) => c.kind !== "lymph" && c.p < 0.05 + smooth(0.55, 0.85, hot(c.x, c.y)) * 0.55,
      brg1: (c) => c.kind === "lymph" || c.p < 0.92 * smooth(0.3, 0.42, loss(c.x, c.y)),
    };

    const rgb = (c, a = 1, k = 1) => `rgba(${c[0] * k | 0},${c[1] * k | 0},${c[2] * k | 0},${a})`;
    const cache = new Map();

    function blob(ctx, c, grow) {
      const cs = Math.cos(c.a), sn = Math.sin(c.a);
      ctx.beginPath();
      for (let i = 0; i < 7; i++) {
        const t = (i / 7) * Math.PI * 2, e = c.j[i] * grow;
        const px = Math.cos(t) * c.rx * e, py = Math.sin(t) * c.ry * e;
        const X = c.x + px * cs - py * sn, Y = c.y + px * sn + py * cs;
        i ? ctx.lineTo(X, Y) : ctx.moveTo(X, Y);
      }
      ctx.closePath();
    }

    function render(name) {
      if (cache.has(name)) return cache.get(name);
      const st = STAINS[name];
      const cv = document.createElement("canvas");
      cv.width = w; cv.height = h;
      const ctx = cv.getContext("2d");
      ctx.fillStyle = rgb(st.glass);
      ctx.fillRect(0, 0, w, h);

      // Stroma at half size: colour with patchy uptake, fine grain and a soft tissue edge.
      const hw = w >> 1, hh = h >> 1;
      const half = document.createElement("canvas");
      half.width = hw; half.height = hh;
      const hc = half.getContext("2d");
      const img = hc.createImageData(hw, hh);
      for (let y = 0; y < hh; y++) {
        for (let x = 0; x < hw; x++) {
          const X = x * 2, Y = y * 2;
          const a = smooth(0.5, 0.6, mask(X, Y));
          const v = (grain(X, Y) - 0.5) * 0.42 + (shade(X, Y) - 0.5) * 0.18;
          const i = (y * hw + x) * 4;
          for (let ch = 0; ch < 3; ch++) img.data[i + ch] = Math.max(0, Math.min(255, st.stroma[ch] * (1 + v * 0.4)));
          img.data[i + 3] = a * 255;
        }
      }
      hc.putImageData(img, 0, 0);
      ctx.imageSmoothingQuality = "high";
      ctx.drawImage(half, 0, 0, w, h);

      // Collagen fibres: many thin wavy strands along the flow field.
      const fr = rng(seed + 21);
      ctx.lineWidth = 0.6;
      ctx.strokeStyle = rgb(st.fiber, 0.2);
      for (let i = 0; i < (w * h) / 420; i++) {
        let x = fr() * w, y = fr() * h;
        if (mask(x, y) < 0.56) continue;
        ctx.beginPath();
        ctx.moveTo(x, y);
        for (let k = 0; k < 7; k++) {
          const a = flow(x, y) * Math.PI * 2 + Math.sin(k * 1.7 + x) * 0.25;
          x += Math.cos(a) * 6; y += Math.sin(a) * 6;
          ctx.lineTo(x, y);
        }
        ctx.stroke();
      }

      // Glands: a thin band of epithelium around an uneven lumen.
      const path = (g, k) => {
        ctx.beginPath();
        for (let i = 0; i <= 40; i++) {
          const [X, Y] = onGland(g, (i / 40) * Math.PI * 2, k);
          i ? ctx.lineTo(X, Y) : ctx.moveTo(X, Y);
        }
        ctx.closePath();
      };
      for (const g of glands) {
        ctx.fillStyle = rgb(st.epi, name === "ck7" ? 0.8 : 0.95);
        path(g, 1); ctx.fill();
        ctx.fillStyle = rgb(st.lumen);
        path(g, 0.7); ctx.fill();
        ctx.strokeStyle = rgb(st.fiber, 0.25);
        ctx.lineWidth = 0.5;
        ctx.stroke();
      }

      // Nuclei: uneven outlines, uneven darkness, a little chromatin texture.
      const pos = positive[name];
      const cr = rng(seed + 33);
      for (const c of cells) {
        const isPos = pos && pos(c);
        const col = isPos ? st.pos : c.kind === "lymph" ? st.dark : st.neg;
        const tone = 0.86 + c.q * 0.3;
        ctx.fillStyle = rgb(col, isPos ? 0.9 : 0.62 + c.q * 0.25, tone);
        blob(ctx, c, isPos ? 1.1 : 1);
        ctx.fill();
        if (c.p > 0.55) {
          ctx.fillStyle = rgb(col, 0.7, 0.7);
          ctx.fillRect(c.x + (cr() - 0.5) * c.rx, c.y + (cr() - 0.5) * c.ry, 0.8, 0.8);
        }
      }

      // A slight optical softness, where the browser supports canvas filters.
      if ("filter" in ctx) {
        const soft = document.createElement("canvas");
        soft.width = w; soft.height = h;
        const sc = soft.getContext("2d");
        sc.filter = "blur(0.45px)";
        sc.drawImage(cv, 0, 0);
        cache.set(name, soft);
        return soft;
      }
      cache.set(name, cv);
      return cv;
    }

    // The nuclei as drawn, for the counting demo: where each is, its outline, and whether a stain
    // marks it.
    const isPositive = (name, c) => Boolean(positive[name] && positive[name](c));
    return { w, h, glands, mask, render, cells, outline: blob, isPositive };
  }

  return { make };
})();
