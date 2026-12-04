/* Briareu prototype chrome: toolbar above the frame and the shared sidebar.
   Plain script, no modules, no fetch: works over http and from file://. */
(function () {
  "use strict";
  var doc = document, root = doc.documentElement, body = doc.body;
  var isIndex = body.getAttribute("data-page") === "index";
  var K_THEME = "briareu-proto-theme", K_FIT = "briareu-proto-fit", K_HOT = "briareu-proto-hotspots";

  function read(k) { try { return window.localStorage.getItem(k); } catch { return null; } }
  function write(k, v) { try { window.localStorage.setItem(k, v); } catch { /* storage can be blocked */ } }
  function query(name) {
    var m = new RegExp("[?&]" + name + "=([^&#]*)").exec(window.location.search);
    return m ? decodeURIComponent(m[1]) : null;
  }
  function esc(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/"/g, "&quot;");
  }

  /* ---- Theme: ?theme= wins, then the remembered choice, then dark ---- */
  var forced = query("theme");
  if (forced !== "light" && forced !== "dark") { forced = null; }
  var theme = forced || read(K_THEME) || "dark";
  if (theme !== "light") { theme = "dark"; }

  function applyTheme() {
    root.setAttribute("data-theme", theme);
    var frames = doc.querySelectorAll(".q");
    for (var i = 0; i < frames.length; i++) { frames[i].classList.toggle("light", theme === "light"); }
  }

  /* ---- Sidebar ---- */
  function svg(paths) {
    return '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + paths + "</svg>";
  }
  var ICON = {
    plus: svg('<path d="M8 3.5v9M3.5 8h9"/>'),
    home: svg('<path d="M2.5 7.3L8 2.7l5.5 4.6V12.5a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1z"/><path d="M6.5 13.5V9.5h3v4"/>'),
    usage: svg('<path d="M3.5 13V8.5M8 13V3M12.5 13V6"/>'),
    settings: svg('<path d="M2.5 5h5.5M11.5 5h2M2.5 11h2M8 11h5.5"/><circle cx="9.75" cy="5" r="1.75"/><circle cx="6.25" cy="11" r="1.75"/>'),
    swap: svg('<path d="M5 6.5L8 3.5l3 3M5 9.5l3 3 3-3"/>'),
    services: svg('<rect x="2.5" y="2.5" width="11" height="4.5" rx="1"/><rect x="2.5" y="9" width="11" height="4.5" rx="1"/><path d="M5 4.75h.01M5 11.25h.01"/>')
  };

  function renderSidebar(el) {
    var d = el.dataset;
    var sel = d.selected || "";
    var empty = el.hasAttribute("data-empty");
    var workers = parseInt(d.workers === undefined ? "2" : d.workers, 10);
    var leaderDot = d.leaderDot || "accent";
    var leaderCount = d.leaderCount === undefined ? "1" : d.leaderCount;
    var leaderHref = d.leaderHref || "running.html";

    function item(key, href, inner) {
      var cur = sel === key;
      return '<a class="nav-item' + (cur ? " sel" : "") + '" href="' + href + '"' + (cur ? ' aria-current="page"' : "") + ">" + inner + "</a>";
    }
    var h = "";
    h += '<div class="row brand-row"><a class="brand" href="home.html"><span class="mark" aria-hidden="true">B</span>Briareu</a>';
    h += '<a class="btn sm' + (sel === "new" ? " cur" : "") + '" href="new.html"' + (sel === "new" ? ' aria-current="page"' : "") + ">" + ICON.plus + "New</a></div>";
    /* Services (proposal, docs/features/services-view/): the containers of each host, 2 hosts in this story */
    h += '<nav class="side-section" aria-label="Home">' + item("home", "home.html", ICON.home + '<span class="grow">Home</span>') +
      item("services", "services.html", ICON.services + '<span class="grow">Services</span><span class="t3 num side-count">2</span>') + "</nav>";
    h += '<nav class="side-section" aria-labelledby="side-orch"><span class="label" id="side-orch">Orchestrations</span>';
    if (empty) {
      h += '<p class="t3 side-none">None yet</p>';
    } else {
      h += item("leader", leaderHref,
        '<span class="dot ' + esc(leaderDot) + '"></span><span class="grow ell">Add a CSV export to the sales report</span>' +
        (leaderCount ? '<span class="t3 num side-count">' + esc(leaderCount) + "</span>" : ""));
      h += item("manual", "manual.html",
        '<span class="dot run"></span><span class="grow ell">Rename the config keys</span>');
    }
    h += "</nav>";
    h += '<div class="grow"></div>';
    h += '<nav class="side-section" aria-label="App">' +
      item("usage", "usage.html", ICON.usage + '<span class="grow">Usage</span>') +
      item("settings", "settings.html", ICON.settings + '<span class="grow">Settings</span>') + "</nav>";
    if (workers > 0) {
      h += '<p class="row t3 side-workers"><span class="dot run"></span>' + workers + (workers === 1 ? " worker running" : " workers running") + "</p>";
    }
    h += '<a class="side-profile" href="profiles.html" aria-label="Switch profile. Current profile: Personal"><span class="av sm" aria-hidden="true">P</span><span class="grow ell">Personal</span>' + ICON.swap + "</a>";
    el.innerHTML = h;
    el.setAttribute("aria-label", "Briareu");
  }

  /* ---- Toolbar ---- */
  var bar = doc.createElement("nav");
  bar.className = "poc-bar";
  bar.setAttribute("aria-label", "Prototype");
  var title = body.getAttribute("data-title") || doc.title;
  var toolbar = "";
  if (!isIndex) {
    toolbar += '<a class="poc-btn" href="../index.html"><svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9.5 3.5L5 8l4.5 4.5"/></svg>Screens</a>';
  }
  toolbar += '<span class="poc-title">' + esc(title) + "</span>";
  if (!isIndex) {
    toolbar += '<button class="poc-btn" type="button" id="poc-hot" aria-pressed="false">Hotspots</button>';
  }
  toolbar += '<button class="poc-btn" type="button" id="poc-theme"></button>';
  if (!isIndex) {
    toolbar += '<button class="poc-btn" type="button" id="poc-fit" aria-pressed="false">Fit</button>';
  }
  bar.innerHTML = toolbar;
  body.insertBefore(bar, body.firstChild);

  var themeBtn = doc.getElementById("poc-theme");
  function syncThemeBtn() {
    themeBtn.textContent = "Theme: " + (theme === "light" ? "Light" : "Dark");
    themeBtn.setAttribute("aria-label", "Switch to " + (theme === "light" ? "dark" : "light") + " theme");
  }
  themeBtn.addEventListener("click", function () {
    theme = theme === "light" ? "dark" : "light";
    write(K_THEME, theme);
    applyTheme();
    syncThemeBtn();
    carryTheme();
  });

  /* ---- Hotspots ---- */
  var hotBtn = doc.getElementById("poc-hot");
  var hot = query("hotspots") === "1" || read(K_HOT) === "1";
  function syncHot() {
    body.classList.toggle("poc-hotspots", hot);
    if (hotBtn) { hotBtn.setAttribute("aria-pressed", hot ? "true" : "false"); }
  }
  if (hotBtn) {
    hotBtn.addEventListener("click", function () { hot = !hot; write(K_HOT, hot ? "1" : "0"); syncHot(); });
  }

  /* ---- Fit: scale the frame to the window ---- */
  var fitBtn = doc.getElementById("poc-fit");
  var fitOn = query("fit") === "1" || read(K_FIT) === "1";
  var frame = doc.querySelector(".poc-frame");
  var holder = doc.querySelector(".poc-holder");
  function syncFit() {
    if (!frame || !holder) { return; }
    if (fitBtn) { fitBtn.setAttribute("aria-pressed", fitOn ? "true" : "false"); }
    if (!fitOn) {
      frame.style.transform = "";
      holder.style.width = "";
      holder.style.height = "";
      return;
    }
    var w = frame.offsetWidth, h = frame.offsetHeight;
    var s = Math.min(window.innerWidth / w, (window.innerHeight - 56) / h);
    frame.style.transform = "scale(" + s + ")";
    holder.style.width = Math.floor(w * s) + "px";
    holder.style.height = Math.floor(h * s) + "px";
  }
  if (fitBtn) {
    fitBtn.addEventListener("click", function () { fitOn = !fitOn; write(K_FIT, fitOn ? "1" : "0"); syncFit(); });
    window.addEventListener("resize", function () { if (fitOn) { syncFit(); } });
  }

  /* ---- Keep ?theme= while navigating, so a forced theme sticks ---- */
  function carryTheme() {
    if (!forced) { return; }
    var links = doc.querySelectorAll("a[href]");
    for (var i = 0; i < links.length; i++) {
      var a = links[i], href = a.getAttribute("href");
      if (!href || href.charAt(0) === "#" || /^[a-z]+:/i.test(href) || href.indexOf("theme=") !== -1) { continue; }
      if (href.indexOf(".html") === -1) { continue; }
      var parts = href.split("#");
      parts[0] += (parts[0].indexOf("?") === -1 ? "?" : "&") + "theme=" + forced;
      a.setAttribute("href", parts.join("#"));
    }
  }

  var sidebars = doc.querySelectorAll("[data-sidebar]");
  for (var i = 0; i < sidebars.length; i++) { renderSidebar(sidebars[i]); }
  applyTheme();
  syncThemeBtn();
  syncHot();
  syncFit();
  carryTheme();
})();
