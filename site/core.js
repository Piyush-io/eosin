// Small helpers shared by field.js and site.js. Loaded first.
"use strict";

window.Eosin = (() => {
  const root = document.documentElement;
  root.classList.add("js");
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const $ = (s, el = document) => el.querySelector(s);
  const $$ = (s, el = document) => [...el.querySelectorAll(s)];
  const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
  const ease = (t) => 1 - Math.pow(1 - t, 3);
  const dpr = () => Math.min(2, window.devicePixelRatio || 1);

  // Runs `start` while the element is on screen and the tab is in front, `stop` otherwise.
  function whileVisible(el, start, stop) {
    let on = false, onScreen = false;
    const update = () => {
      const next = onScreen && !document.hidden;
      if (next !== on) { on = next; on ? start() : stop(); }
    };
    new IntersectionObserver(([e]) => { onScreen = e.isIntersecting; update(); }).observe(el);
    document.addEventListener("visibilitychange", update);
  }

  // A frame loop that only runs while its element is on screen. The first frame is drawn at
  // once, so the element never shows empty while it waits for the next frame.
  function loop(el, frame) {
    let id = 0;
    const tick = (t) => { frame(t); id = requestAnimationFrame(tick); };
    whileVisible(el, () => { if (!id) { frame(performance.now()); id = requestAnimationFrame(tick); } }, () => { cancelAnimationFrame(id); id = 0; });
  }

  // Sizes the canvas buffer to its CSS box at the device pixel ratio. Returns [w, h, ratio].
  function fitCanvas(cv) {
    const r = dpr(), w = Math.round(cv.clientWidth * r), h = Math.round(cv.clientHeight * r);
    if (cv.width !== w || cv.height !== h) { cv.width = w; cv.height = h; }
    return [w, h, r];
  }

  // Calls `fn` when the effective colour scheme changes (system setting or the page toggle).
  function onTheme(fn) {
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", fn);
    new MutationObserver(fn).observe(root, { attributes: true, attributeFilter: ["data-theme"] });
  }
  const isDark = () => (root.dataset.theme ? root.dataset.theme === "dark" : matchMedia("(prefers-color-scheme: dark)").matches);
  const token = (name) => getComputedStyle(root).getPropertyValue(name).trim();

  return { root, still, $, $$, clamp, ease, dpr, whileVisible, loop, fitCanvas, onTheme, isDark, token };
})();
