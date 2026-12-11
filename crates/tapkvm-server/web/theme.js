// Light or dark (D80). Loaded in <head> without `defer`, so the choice is
// applied before the page is drawn (no flash of the other theme).
//
// The stylesheet's dark styles apply when <html data-theme="dark">. The
// choice ("light", "dark", or "auto" = the same as this device) is kept in
// this browser only.
"use strict";
(function () {
  const KEY = "tapkvm-theme";
  const mq = window.matchMedia("(prefers-color-scheme: dark)");
  const choice = () => { try { const v = localStorage.getItem(KEY); return v === "light" || v === "dark" ? v : "auto"; } catch { return "auto"; } };
  const apply = () => { const c = choice(); document.documentElement.dataset.theme = c === "auto" ? (mq.matches ? "dark" : "light") : c; };
  apply();
  mq.addEventListener("change", apply);
  window.tapkvmTheme = {
    choice,
    /** auto → light → dark → auto; returns the new choice. */
    next() {
      const n = { auto: "light", light: "dark", dark: "auto" }[choice()];
      try { if (n === "auto") localStorage.removeItem(KEY); else localStorage.setItem(KEY, n); } catch { /* private mode: stays automatic */ }
      apply();
      return n;
    },
  };
})();
