// The page's colours before it paints: the visitor's choice of theme (app.js keeps it in
// localStorage), else the system's, as `data-theme` on the root element, which style.css's
// dark colours follow. A classic script, run before the body is parsed, so that a dark page
// never flashes light first; app.js follows the system and the choice from then on.
(() => {
  let chosen = null;
  try {
    chosen = localStorage.getItem("vibe-rations.theme");
  } catch {}
  const dark = chosen === "dark" || (chosen !== "light" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
})();
