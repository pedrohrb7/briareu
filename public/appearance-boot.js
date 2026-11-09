// Applies the remembered appearance (theme and mode) to <html> before the first paint, so the app
// never shows another theme first (plan rule 17). A classic script loaded first in index.html: the
// CSP allows only same-origin scripts, so it cannot be inline. It mirrors parseAppearance,
// resolveMode and applyAppearance in src/lib/appearance.ts; src/lib/appearanceBoot.test.ts checks
// that both decide the same for every stored value. Keep it this small.
(function () {
  var theme = "briareu";
  var mode = "system";
  try {
    var saved = JSON.parse(window.localStorage.getItem("briareu.appearance") || "null");
    if (
      saved &&
      saved.v === 1 &&
      (saved.theme === "briareu" || saved.theme === "quiet") &&
      (saved.mode === "system" || saved.mode === "light" || saved.mode === "dark")
    ) {
      theme = saved.theme;
      mode = saved.mode;
    }
  } catch {
    // Unreadable storage or value: the defaults, silently (rule 19).
  }
  var dark =
    mode === "dark" ||
    (mode === "system" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-color-scheme: dark)").matches);
  var root = document.documentElement;
  root.setAttribute("data-theme", theme);
  root.setAttribute("data-mode", dark ? "dark" : "light");
  root.style.colorScheme = dark ? "dark" : "light";
})();
