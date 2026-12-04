/* Briareu prototype: the run engine. One script for every screen that shows the story's run:
   the Map (2D fallback and 3D), the worker panel, the event dock and Services.
   A screen declares its scene on <body data-scene> and only draws the parts it has an element for.
   The view state lives in the URL hash (#w=s2&tab=files&mode=replay&t=650), so Back, Forward,
   reload and links from other screens all land on the same state.
   Plain script, no modules, no fetch: works over http and from file://.
   The Map and Services scene code comes from the claude.ai artifact "Briareu: Mapa com robôs" (2026-12-03). */
(function () {
const body = document.body;
const DUMMY = {};
/* A screen that lacks a part gets a detached element in its place, so the scene code runs unchanged. */
const $ = id => document.getElementById(id) || DUMMY[id] || (DUMMY[id] = document.createElement("div"));

const WORDS = {queued:"Queued",starting:"Starting",running:"Running",waiting:"Waiting",succeeded:"Succeeded",failed:"Failed",cancelled:"Cancelled",interrupted:"Interrupted",idle:"Idle",dormant:"Dormant"};
const KINDS = {plan:"accent",state:"idle",file:"success",command:"idle",tool:"idle",message:"idle",denial:"warning",question:"info"};
const show = Object.fromEntries(Object.keys(KINDS).map(k => [k, true]));
const esc = s => String(s).replace(/[&<>"']/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const stateAt = (w, t) => { let s = w.seg[0][1]; for (const [tt, ss] of w.seg) if (tt <= t) s = ss; return s; };

/* ---- The story ---- */
const H = (h, m, s) => h * 3600 + m * 60 + (s || 0);
const WT = "~/.local/share/dev.briareu.desktop/worktrees/";
const leader = (seg, cost, box) => ({id:"L", title:"Leader", sub:"claude code · opus-5-5", model:"claude-opus-5-5", cost, r:0, a:0, dep:null, leader:1, seg, box});
const worker = (o) => Object.assign({dep:"L", attempt:1, files:[]}, o);

/* Live run, 13:20 to 13:35: s1 accepted and applied, s2 running, s3 asks, s4 blocked. Board, Activity and Map. */
const LIVE_EV = [
 [60,"L","plan","Proposed plan v1: 4 subtasks"],[300,"L","plan","Plan v2 approved: 4 subtasks, s3 edited by you"],
 [330,"s1","state","Started from 4f2a91c"],[410,"s1","file","src/server/reports.ts  +6 -3"],[520,"s1","command","npm test -- reports"],
 [572,"s1","state","Accepted into the orchestration branch at 4c1e0b2"],
 [620,"s2","state","Started from 4f2a91c"],[640,"s2","file","src/server/csv.ts  added +86"],
 [650,"s3","state","Started after s1, from 4c1e0b2"],[652,"s3","message","I will read the report toolbar first to see how actions are wired."],
 [653,"s3","tool","read src/client/SalesReport.tsx"],[657,"s3","command",'grep "showArchived" src/'],
 [660,"s1","state","Applied to your folder"],
 [700,"s2","denial","Denied: curl https://registry.npmjs.org (network not allowed)"],
 [720,"s2","command","npm test -- csv"],
 [750,"s3","question","Asked the leader: should the export include archived sales?"],
 [752,"L","question","Forwarded the question from s3 to you"]];
const LIVE_W = [
 leader([[0,"running"],[60,"idle"],[300,"running"],[330,"idle"],[750,"running"],[762,"idle"]],"$0.22",
  {status:"idle · waiting for your answer to s3", text:"Plan v2, 4 subtasks. The leader forwarded the question from s3 and waits for your answer.", link:["Open the leader's activity","activity.html"]}),
 worker({id:"s1",title:"Export endpoint",sub:"sonnet",model:"claude-sonnet-5-5",cost:"$0.16",r:140,a:200,time:"4m 02s",
  seg:[[0,"queued"],[330,"starting"],[332,"running"],[572,"succeeded"]],last:"accepted 4c1e0b2",
  from:["4f2a91c","the base commit"],branch:"export-endpoint",
  box:{status:"accepted · 4c1e0b2 · applied to your folder at 13:31", text:"Streams CSV with the report's filters, reusing SalesQuery. npm test passed."},
  files:[["M","src/server/reports.ts","+6 -3"],["M","src/server/routes.ts","+2"]]}),
 worker({id:"s2",title:"CSV formatter",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.03",r:140,a:330,time:"2m 31s",
  seg:[[0,"queued"],[620,"starting"],[626,"running"]],last:"npm test -- csv",
  from:["4f2a91c","the base commit"],branch:"csv-formatter",
  box:{status:"running · npm test -- csv", text:"Writing toCsvRows and its unit tests. One network call was denied; it went on without it."},
  files:[["A","src/server/csv.ts","+86"]]}),
 worker({id:"s3",title:"Export button",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.01",r:205,a:125,dep:"s1",time:"4m 52s",
  seg:[[0,"queued"],[650,"starting"],[652,"running"],[750,"waiting"]],last:"waiting for your answer",
  from:["4c1e0b2","with s1"],branch:"export-button",
  box:{status:"waiting for your answer · 3 min", text:"Should the export include archived sales? The report hides them unless \"Show archived\" is on.", link:["Answer above","running.html"]}}),
 worker({id:"s4",title:"Endpoint tests",sub:"haiku",model:"claude-haiku-5-5",cost:"–",r:250,a:55,dep:"s3",
  seg:[[0,"queued"]],last:"blocked by s3",after:"s1, s3",
  box:{status:"blocked by s3", text:"Starts when s3 Export button is accepted. Integration tests for the export endpoint: filters, empty result, commas and quotes in names."}})];

/* The rest of the run, to 14:00: the answer, the replan (v3: s3 changed, s5 added) and the summary. */
const FINAL_EV = LIVE_EV.concat([
 [960,"L","message","You answered: archived rows only when \"Show archived\" is on"],[962,"s3","message","Following the active filters: archived rows only with Show archived."],
 [1000,"s2","state","Accepted into the orchestration branch at 9d03aa7"],
 [1260,"L","message","You: keep the export button out of the mobile toolbar"],[1300,"L","plan","Proposed plan v3: s3 changed, s5 added"],
 [1380,"L","plan","Plan v3 approved"],[1385,"s3","state","Restarted as attempt 2 from 9d03aa7"],
 [1520,"s3","file","src/client/SalesReport.tsx  +3 -1"],[1700,"s3","state","Accepted into the orchestration branch at b52c7e1"],
 [1710,"s4","state","Started from b52c7e1"],[1712,"s5","state","Started from b52c7e1"],[1900,"s5","file","README.md  +5"],
 [1960,"s5","state","Accepted into the orchestration branch at c08e4d1"],[2050,"s4","file","tests/export.test.ts  added +118"],
 [2200,"s4","command","npm test -- export"],[2280,"s4","state","Accepted into the orchestration branch at e71b5f0"],
 [2340,"L","command","npm test, npm run lint: passed"],[2400,"L","plan","Sent the summary: ready to apply"]]);
const VIEW = ["View changes","summary.html"];
const FINAL_W = [
 leader([[0,"running"],[60,"idle"],[300,"running"],[330,"idle"],[750,"running"],[762,"idle"],[960,"running"],[970,"idle"],[1260,"running"],[1300,"idle"],[1380,"running"],[1390,"idle"],[2300,"running"],[2400,"idle"]],"$0.33",
  {status:"idle · summary sent", text:"Ready to apply. The export follows the active filters, archived rows only when \"Show archived\" is on, as you answered. Both checks pass.", link:["Open the leader's activity","activity.html"]}),
 worker({id:"s1",title:"Export endpoint",sub:"sonnet",model:"claude-sonnet-5-5",cost:"$0.16",r:140,a:200,seg:[[0,"queued"],[330,"starting"],[332,"running"],[572,"succeeded"]],
  from:["4f2a91c","the base commit"],branch:"export-endpoint",box:{status:"accepted · in your folder", text:"Streams CSV with the report's filters, reusing SalesQuery.", link:VIEW},
  files:[["M","src/server/reports.ts","+6 -3"],["M","src/server/routes.ts","+2"]]}),
 worker({id:"s2",title:"CSV formatter",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.05",r:140,a:330,seg:[[0,"queued"],[620,"starting"],[626,"running"],[1000,"succeeded"]],
  from:["4f2a91c","the base commit"],branch:"csv-formatter",box:{status:"accepted · 9d03aa7", text:"RFC 4180 quoting, ISO dates, dot decimals; 14 unit tests.", link:VIEW},
  files:[["A","src/server/csv.ts","+86"],["A","src/server/csv.test.ts","+142"]]}),
 worker({id:"s3",title:"Export button",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.06",r:205,a:125,dep:"s1",attempt:2,
  seg:[[0,"queued"],[650,"starting"],[652,"running"],[750,"waiting"],[960,"running"],[1385,"starting"],[1388,"running"],[1700,"succeeded"]],
  from:["9d03aa7","with s1 and s2"],branch:"export-button-2",box:{status:"accepted · b52c7e1 · attempt 2", text:"In the toolbar, hidden below 640 px. Second attempt, after your change.", link:VIEW},
  files:[["M","src/client/SalesReport.tsx","+3 -1"],["A","docs/images/export-button.png","binary"]]}),
 worker({id:"s4",title:"Endpoint tests",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.07",r:250,a:55,dep:"s3",seg:[[0,"queued"],[1710,"starting"],[1712,"running"],[2280,"succeeded"]],
  from:["b52c7e1","with s1 to s3"],branch:"endpoint-tests",box:{status:"accepted · e71b5f0", text:"6 integration tests: filters, empty result, commas and quotes.", link:VIEW},
  files:[["A","tests/export.test.ts","+118"]]}),
 worker({id:"s5",title:"README section",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.02",r:250,a:170,dep:"s3",from_t:1380,seg:[[0,"queued"],[1712,"starting"],[1714,"running"],[1960,"succeeded"]],
  from:["b52c7e1","with s1 to s3"],branch:"readme-section",box:{status:"accepted · c08e4d1", text:"\"Exporting the report\" under Reports.", link:VIEW},
  files:[["M","README.md","+5"]]})];

/* The leader's change at 13:41:40, before you approve it: s3 brief changed, s5 added. */
const REPLAN_W = FINAL_W.map(w => Object.assign({}, w, {from_t:undefined}));
Object.assign(REPLAN_W[0], {box:{status:"idle · waiting for your approval", text:"You, 4 min ago: keep the export button out of the mobile toolbar. s3 is running with the old brief, so it has to change. s5 adds the README section.", link:["Back to the list","replan.html"]}});
Object.assign(REPLAN_W[3], {chg:"brief changed", box:{status:"running now, approving restarts it as attempt 2", text:"Add an \"Export CSV\" button to the report toolbar that calls the endpoint with the active filters and downloads the file. Disable it while it loads. Hide it below 640 px wide; the mobile toolbar keeps its current actions.", link:["Back to the list","replan.html"]}, attempt:1, from:["4c1e0b2","with s1"], branch:"export-button", files:[]});
Object.assign(REPLAN_W[4], {box:{status:"unchanged · after s1, s3", text:"Integration tests for the export endpoint: filters, empty result, commas and quotes in names."}, files:[]});
Object.assign(REPLAN_W[5], {chg:"added", seg:[[0,"queued"]], box:{status:"added · after s3", text:"Document the CSV export in README.md under \"Reports\": the button, the endpoint, the columns and how filters apply.", link:["Back to the list","replan.html"]}, files:[]});

/* The plan before you approve it, 13:23: every robot asleep on its ring. */
const PLAN_W = [
 leader([[0,"running"],[60,"idle"]],"$0.18",{status:"idle · waiting for your approval", text:"The report already filters with SalesQuery, so the endpoint reuses it. The CSV writing runs in parallel with the endpoint. The button needs the endpoint's route, and the tests cover both.", link:["Back to the list","plan.html"]}),
 worker({id:"s1",title:"Export endpoint",sub:"sonnet-5-5",model:"claude-sonnet-5-5",cost:"at once",r:140,a:200,seg:[[0,"queued"]],plan:1,
  box:{status:"planned · runs at once", text:"Add GET /api/reports/sales/export that returns the report under the current filters as CSV (UTF-8, header row, RFC 4180 quoting). Reuse SalesQuery. Check with npm test.", link:["Edit in the list","plan.html"]}}),
 worker({id:"s2",title:"CSV formatter",sub:"haiku-5-5",model:"claude-haiku-5-5",cost:"at once",r:140,a:330,seg:[[0,"queued"]],plan:1,
  box:{status:"planned · runs at once", text:"Create src/server/csv.ts with toCsvRows(rows, columns): quoting, escaping, ISO dates, decimals with a dot. Unit tests in csv.test.ts.", link:["Edit in the list","plan.html"]}}),
 worker({id:"s3",title:"Export button",sub:"haiku-5-5",model:"claude-haiku-5-5",cost:"after 1",r:205,a:125,dep:"s1",seg:[[0,"queued"]],plan:1,chg:"edited",
  box:{status:"planned · after 1 Export endpoint · edited by you", text:"Add an \"Export CSV\" button to the report toolbar that calls the endpoint with the active filters and downloads the file. Disable it while it loads.", link:["Edit in the list","plan.html"]}}),
 worker({id:"s4",title:"Endpoint tests",sub:"haiku-5-5",model:"claude-haiku-5-5",cost:"after 1, 3",r:250,a:55,dep:"s3",seg:[[0,"queued"]],plan:1,
  box:{status:"planned · after 1, 3", text:"Integration tests for the export endpoint: filters, empty result, commas and quotes in names.", link:["Edit in the list","plan.html"]}})];

/* The manual orchestration, 13:50:58 to 13:57:03: no leader, 2 at a time, every worker from the base commit. */
const MANUAL_EV = [
 [0,"m1","state","Started from 4f2a91c"],[3,"m2","state","Started from 4f2a91c"],
 [4,"m2","message","I will find every place the old keys appear."],[5,"m2","command",'grep -rn "db_url" fixtures/'],
 [22,"m2","tool","read fixtures/staging.yml"],[60,"m1","tool","read src/config/load.ts"],
 [73,"m2","denial","Denied: sed -i 's/db_url/database_url/g' fixtures/*.yml"],[74,"m2","message","That command is not allowed. I will edit the files one by one."],
 [150,"m1","file","src/config/load.ts  +24 -18"],[194,"m1","state","Finished"],[196,"m3","state","Started from 4f2a91c"],
 [252,"m2","message","Done. The four fixture files use the new keys and keep their comments."],[260,"m3","file","docs/config.md  +12 -12"],
 [300,"m1","state","Applied to your folder with conflict markers in src/config/load.ts"],[315,"m2","state","Finished"],
 [316,"m4","state","Started from 4f2a91c"],[330,"m3","command","npm test"],[331,"m4","tool","read .env.example"]];
const MBASE = ["4f2a91c","the base commit"];
const MANUAL_W = [
 worker({id:"m1",title:"Config loader",sub:"sonnet",model:"claude-sonnet-5-5",cost:"$0.38",r:205,a:225,dep:null,seg:[[0,"starting"],[2,"running"],[194,"succeeded"]],last:"Applied",
  from:MBASE,branch:"rename-the-config-loader-keys",wtid:"9e8d7c6b",box:{status:"finished · applied with conflict markers", text:"Renamed the keys in the loader and kept a fallback for the old names. Applied to your folder with conflict markers in src/config/load.ts: resolve them in your editor."},
  files:[["M","src/config/load.ts","+24 -18"]]}),
 worker({id:"m2",title:"YAML fixtures",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.27",r:205,a:315,dep:null,seg:[[0,"queued"],[3,"starting"],[4,"running"],[315,"succeeded"]],last:"finished",
  from:MBASE,branch:"update-the-yaml-fixtures",wtid:"9e8d7c6b",box:{status:"finished · 1 min ago", text:"Renamed the keys in 4 fixture files and kept the comments. It was denied sed once and edited the files one by one.", note:"Not in your folder yet. Applying adds 4 files as uncommitted changes, combined with what you have there.", action:"Apply this result"},
  files:[["M","fixtures/dev.yml","+3 -3"],["M","fixtures/staging.yml","+3 -3"],["M","fixtures/prod.yml","+3 -3"],["M","fixtures/test.yml","+2 -2"]]}),
 worker({id:"m3",title:"Docs examples",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.15",r:205,a:45,dep:null,seg:[[0,"queued"],[195,"starting"],[196,"running"]],last:"npm test",
  from:MBASE,branch:"docs-examples",wtid:"9e8d7c6b",box:{status:"running · npm test", text:"Updating the examples in docs/config.md to the new keys."},files:[["M","docs/config.md","+12 -12"]]}),
 worker({id:"m4",title:"Env variables",sub:"haiku",model:"claude-haiku-5-5",cost:"$0.03",r:205,a:135,dep:null,seg:[[0,"queued"],[315,"starting"],[316,"running"]],last:"read .env.example",
  from:MBASE,branch:"env-variables",wtid:"9e8d7c6b",box:{status:"running · read .env.example", text:"Renaming the environment variables that feed the config keys."}})];

const SCENES = {
 live:     {start:H(13,20), now:900,  span:960,  spent:.43, budget:2, slots:4, rings:[140,205,250], sel:"s3", W:LIVE_W,   EV:LIVE_EV},
 plan:     {start:H(13,20), now:180,  span:960,  spent:.18, budget:2, slots:4, rings:[140,205,250], sel:null, W:PLAN_W,   EV:LIVE_EV.filter(e => e[0] <= 60), preview:1},
 replan:   {start:H(13,20), now:1300, span:2400, spent:.51, budget:2, slots:4, rings:[140,205,250], sel:"s3", W:REPLAN_W, EV:FINAL_EV.filter(e => e[0] <= 1300), preview:1},
 final:    {start:H(13,20), now:2400, span:2400, spent:.69, budget:2, slots:4, rings:[140,205,250], sel:null, W:FINAL_W,  EV:FINAL_EV},
 manual:   {start:H(13,50,58), now:365, span:960, spent:.83, budget:0, slots:2, rings:[205], sel:"m2", W:MANUAL_W, EV:MANUAL_EV, noLeader:1},
 services: {start:H(13,20), now:900, span:960, spent:0, budget:0, slots:4, rings:[140,205,250], sel:null, W:[], EV:[]}};
const SC = SCENES[body.dataset.scene] || SCENES.live;
const start = SC.start, NOW = SC.now, EV = SC.EV;
let W = SC.W;
const visible = t => SC.W.filter(w => !(w.from_t > t));
const fmt = t => { const s = start + t; return [s / 3600 | 0, (s / 60 | 0) % 60, s % 60].map(n => String(n).padStart(2, "0")).join(":"); };
const spentAt = t => t >= NOW ? SC.spent : +(SC.spent * t / NOW).toFixed(2);
const budgetText = s => SC.budget ? `$${s.toFixed(2)} of $${SC.budget.toFixed(2)}` : `$${s.toFixed(2)}, no budget`;
const tagNote = w => w.chg ? `<span style="color:var(--accent)">${esc(w.chg)}</span>` : esc(w.cost);
const DEF = {
 sel: body.dataset.sel === undefined ? SC.sel : (body.dataset.sel === "none" ? null : body.dataset.sel),
 repo: !!body.dataset.repo,
 ssel: body.dataset.repo ? "worker-1" : "__host"};
let itab = "events";
let setStyleFn = null;

/* ---- The worker panel: the same inspector as Board and Running ---- */
const APP = {running:"run",starting:"run",waiting:"wait",succeeded:"ok",failed:"fail",interrupted:"warn"};
const ICON = {
 stop:'<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><rect x="4" y="4" width="8" height="8" rx="1.5"></rect></svg>',
 close:'<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8"></path></svg>',
 copy:'<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1.5"></rect><path d="M10.5 3.5v-.5A1.5 1.5 0 0 0 9 1.5H3A1.5 1.5 0 0 0 1.5 3v6A1.5 1.5 0 0 0 3 10.5h.5"></path></svg>',
 folder:'<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M1.5 4.5a1 1 0 0 1 1-1h3l1.5 1.5h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-10a1 1 0 0 1-1-1z"/></svg>'};
const small = (label, icon) => `<button class="ib" type="button" aria-label="${label}" title="${label}" style="width: 22px; height: 22px;">${icon}</button>`;
function evLine(k, d) {
 if (k === "question") return `<span class="col" style="gap: 2px;"><span class="st wait">asked</span><span>${esc(d.replace(/^Asked the leader: |^Forwarded /, ""))}</span></span>`;
 if (k === "denial") return `<span class="col" style="gap: 2px;"><span class="st warn">denied</span><span class="mono t2 ell">${esc(d.replace(/^Denied: /, ""))}</span></span>`;
 return `<span class="${["command","tool","file"].includes(k) ? "mono t2" : "t2"}">${esc(d)}</span>`;
}
function renderInspector() {
 const el = $("insp"), w = W.find(v => v.id === sel);
 if (!w) { el.hidden = true; el.innerHTML = ""; return; }
 el.hidden = false;
 const st = stateAt(w, T), cls = APP[st] || "", atNow = T >= NOW, b = w.box || {};
 const wtid = w.wtid || "1a2b3c4d";
 let status;
 if (atNow && b.status) {
  status = `<div class="col" style="gap: 8px; padding: 12px 14px; border-radius: 10px; background: var(--surface);"><span class="st ${cls}">${esc(b.status)}</span>` +
   (b.text ? `<p style="font-size: 13px; line-height: 20px;">${esc(b.text)}</p>` : "") + (b.note ? `<p class="t2">${esc(b.note)}</p>` : "") +
   (b.action ? `<button class="btn primary" type="button" style="align-self: flex-start;">${esc(b.action)}</button>` : "") +
   (b.link ? `<a class="link" href="${b.link[1]}" style="align-self: flex-start;">${esc(b.link[0])}</a>` : "") + `</div>`;
 } else {
  status = `<div class="col" style="gap: 8px; padding: 12px 14px; border-radius: 10px; background: var(--surface);"><span class="st ${cls}">${WORDS[st].toLowerCase()} at ${fmt(T).slice(0, 5)}</span><p class="t2">Replay: the panel shows the worker as it was at this moment.</p></div>`;
 }
 let facts = `<dt>Model</dt><dd class="mono">${esc(w.model)}</dd>`;
 if (w.leader) facts += `<dt>Cost</dt><dd class="num">${esc(w.cost)}</dd>`;
 else if (w.plan || st === "queued") facts += `<dt>Runs</dt><dd>${esc(w.after ? "after " + w.after : w.dep && w.dep !== "L" ? "after " + w.dep : "at once")}</dd>`;
 else facts += `<dt>Attempt</dt><dd class="num">${w.attempt}</dd><dt>Started from</dt><dd><span class="mono">${esc(w.from[0])}</span><span class="t3">${esc(w.from[1])}</span></dd>` +
  `<dt>Branch</dt><dd><span class="mono ell">briareu/${wtid}/${esc(w.branch)}</span>${small("Copy branch name", ICON.copy)}</dd>` +
  `<dt>Worktree</dt><dd><span class="mono ell" title="${WT}${wtid}/${esc(w.branch)}">&hellip;/${wtid}/${esc(w.branch)}</span>${small("Open folder", ICON.folder)}${small("Copy worktree path", ICON.copy)}</dd>`;
 const busy = ["running","starting","waiting"].includes(st) && !w.leader && !SC.preview;
 let html = `<div class="col" style="gap: 14px; padding: 18px 20px 14px;"><div class="row"><span class="dot ${cls || "idle"}"></span>` +
  `<h2 id="ins-title" class="grow ell" style="font-size: 15px; font-weight: 600;">${esc(w.title)}</h2>${w.leader ? "" : `<span class="t3 mono">${w.id}</span>`}` +
  (busy ? `<button class="ib" type="button" aria-label="Stop this worker">${ICON.stop}</button>` : "") +
  `<button class="ib" type="button" data-close aria-label="Close">${ICON.close}</button></div>${status}<dl class="kv">${facts}</dl></div>`;
 if (!SC.preview) {
  const tabs = ["events","raw","files"];
  if (!tabs.includes(itab)) itab = "events";
  html += `<div class="tabs" role="tablist" aria-label="Worker details">` + tabs.map(t => `<button class="tab" role="tab" aria-selected="${itab === t}" type="button" data-itab="${t}">${t[0].toUpperCase() + t.slice(1)}</button>`).join("") + `</div>`;
  const evs = EV.filter(e => e[1] === w.id && e[0] <= T);
  let pane;
  if (itab === "events") pane = evs.length ? evs.map(([t,,k,d]) => `<div class="ev"><span class="time">${fmt(t)}</span>${evLine(k, d)}</div>`).join("") : `<p class="t3" style="padding: 8px 20px;">No events yet.</p>`;
  else if (itab === "raw") pane = evs.length ? `<pre class="mono t2" style="margin: 0; padding: 8px 20px; white-space: pre-wrap; word-break: break-all;">${evs.map(([t,,k,d]) => esc(JSON.stringify({ts:fmt(t), type:k, text:d}))).join("\n")}</pre>` : `<p class="t3" style="padding: 8px 20px;">No output yet.</p>`;
  else pane = w.files.length ? `<div class="col" style="padding: 4px 20px;">` + w.files.map(([k, p, n]) => `<div class="fl"><span class="k k-${k.toLowerCase()}" aria-hidden="true">${k}</span><span class="grow ell">${esc(p)}</span><span class="t3 num">${esc(n)}</span></div>`).join("") + `</div>` : `<p class="t3" style="padding: 8px 20px;">No files changed${atNow ? " yet" : " at this moment"}.</p>`;
  html += `<div class="col" style="padding: 8px 0; gap: 2px; overflow: auto; min-height: 0;">${pane}</div>`;
 }
 el.innerHTML = html;
}
$("insp").addEventListener("click", e => {
 const t = e.target.closest("[data-itab]");
 if (t) { itab = t.dataset.itab; render(); return; }
 if (e.target.closest("[data-close]")) { sel = null; render(); }
});
function syncSel() {
 document.querySelectorAll(".card[data-id]").forEach(c => { const on = c.dataset.id === sel; c.classList.toggle("sel", on); c.setAttribute("aria-pressed", on); });
 document.querySelectorAll("#evs tr[data-id]").forEach(r => r.classList.toggle("on", r.dataset.id === sel));
}
document.addEventListener("click", e => { const c = e.target.closest(".card[data-id]"); if (c) { sel = c.dataset.id; render(); } });

/* ---- Scene code from the artifact (robots, 2D map, Services, 3D) ---- */


function antenna(st){
  const c='fill="var(--st)"';
  switch(st){
    case "running":return `<circle class="halo" cx="40" cy="6" r="6" fill="var(--halo)"/><circle cx="40" cy="6" r="3.5" ${c}/>`;
    case "starting":return `<path class="arc" d="M43.5 6a3.5 3.5 0 1 1-3.5-3.5" fill="none" stroke="var(--st)" stroke-width="1.8"/>`;
    case "waiting":return `<circle cx="40" cy="6" r="3.2" fill="none" stroke="var(--st)" stroke-width="2.6"/>`;
    case "succeeded":return `<circle cx="40" cy="6" r="3.8" ${c}/>`;
    case "failed":return `<rect x="37" y="3" width="6" height="6" ${c} transform="rotate(45 40 6)"/>`;
    case "cancelled":return `<rect x="36.5" y="2.5" width="7" height="7" rx="1" ${c}/>`;
    case "interrupted":return `<rect x="36" y="2.5" width="2.6" height="7" ${c}/><rect x="41.4" y="2.5" width="2.6" height="7" ${c}/>`;
    case "dormant":return `<circle cx="40" cy="6" r="3.5" fill="none" stroke="var(--st)" stroke-width="1.5" stroke-dasharray="2 1.6"/>`;
    default:return `<circle cx="40" cy="6" r="3.5" fill="none" stroke="var(--st)" stroke-width="1.5"/>`;
  }
}
function eyes(st){
  switch(st){
    case "queued":case "idle":case "dormant":return `<path class="eyel" d="M30 28h6M44 28h6"/>`;
    case "succeeded":return `<path class="eyel" d="M30 29l3-3 3 3M44 29l3-3 3 3"/>`;
    case "failed":return `<path class="eyel" d="M30 24l6 6M36 24l-6 6M44 24l6 6M50 24l-6 6"/>`;
    case "cancelled":return `<path class="eyel" d="M31 27h4M45 27h4" opacity=".5"/>`;
    case "interrupted":return `<path class="eyel" d="M37 23v9M43 23v9"/>`;
    case "waiting":return `<rect class="eye" x="31" y="22" width="5" height="6" rx="2"/><rect class="eye" x="45" y="22" width="5" height="6" rx="2"/>`;
    default:return `<rect class="eye" x="31" y="24" width="5" height="7" rx="2"/><rect class="eye" x="45" y="24" width="5" height="7" rx="2"/>`;
  }
}
function robot(st,leader,size){
  const desk=leader
    ?`<rect class="term" x="27" y="54" width="26" height="22" rx="3"/><path class="m-tl" d="M31 60h14M31 65h18M31 70h10"/>`
    :`<rect class="term" x="20" y="62" width="40" height="14" rx="2.5"/><g><path class="m-tl" d="M24 66h12"/><path class="m-tl" d="M24 70h20"/><path class="m-tl" d="M24 74h8"/></g>`;
  const raise=st==="waiting";
  const armR=raise?`<path class="arm armR" d="M55 47 L64 36 L66 26"/><circle cx="66" cy="24" r="3" class="shell"/>`
    :`<path class="arm armR" d="M55 47 L58 58 L52 64"/>`;
  const armL=`<path class="arm armL" d="M25 47 L22 58 L28 64"/>`;
  const bub=raise?`<g class="bub"><rect x="60" y="2" width="16" height="14" rx="5" class="shell"/><text x="68" y="13" text-anchor="middle" font-size="10" font-family="var(--mono)" fill="var(--st)">?</text></g>`:"";
  const hs=leader?`<path d="M16 30 A24 24 0 0 1 64 30" fill="none" stroke="var(--line2)" stroke-width="2.4"/><rect x="12" y="24" width="7" height="12" rx="3" class="shell"/><rect x="61" y="24" width="7" height="12" rx="3" class="shell"/><path d="M15 36 q2 8 10 9" fill="none" stroke="var(--line2)" stroke-width="1.6"/>`:"";
  return `<svg class="r-${st} s-${st}" width="${size}" height="${size*84/80}" viewBox="0 0 80 84" role="img" aria-label="${WORDS[st]}">
   <line class="ant" x1="40" y1="16" x2="40" y2="9"/>${antenna(st)}
   <rect class="shell" x="25" y="40" width="30" height="22" rx="7"/>${armL}${armR}
   <rect class="shell" x="18" y="15" width="44" height="27" rx="10"/><rect class="visor" x="23" y="20" width="34" height="15" rx="6"/>${eyes(st)}${hs}${desk}${bub}</svg>`;
}
// sheet
$("sheet").innerHTML=[["queued","Queued, asleep"],["starting","Starting up"],["running","Typing at the terminal"],["waiting","Hand raised, asking"],["succeeded","Done, eyes smiling"],["failed","Eyes crossed out"],["cancelled","Switched off"],["interrupted","Paused"]]
 .map(([s,d])=>`<div class="m-card">${robot(s,0,72)}<span class="m-sw s-${s}"><span class="m-dot s-${s}"></span> ${WORDS[s]}</span><p>${d}</p></div>`).join("")
 +[["idle","Leader idle, headphones on"],["running","Leader coordinating"],["dormant","Leader paused"]]
 .map(([s,d])=>`<div class="m-card">${robot(s,1,72)}<span class="m-sw s-${s}"><span class="m-dot s-${s}"></span> Leader ${WORDS[s].toLowerCase()}</span><p>${d}</p></div>`).join("");

// map
const fig=$("fig"),sv=$("sv"),bots=$("bots");
let USE3D=false;const V0={yaw:-.35,el:.55,zoom:1,px:0,py:0};let V={...V0};let T=NOW,mode="live",sel=DEF.sel;
const R=300,DIST=950;
function geom(f=fig){const w=f.clientWidth,h=f.clientHeight,e=V.el;
 const s=.82*V.zoom*Math.min((w/2-20)/(R+40),(h/2-10)/((R+40)*Math.sin(e)+70));const g={w,h,e,s,f:s*DIST,cx:w/2+(V.px||0),cy:h/2};let lo=1e9,hi=-1e9;for(let a=0;a<360;a+=15){const [x,y]=pol(R+60,a);for(const z of [-22,40]){const q=P(g,x,y,z);lo=Math.min(lo,q.y);hi=Math.max(hi,q.y)}}g.cy+=h/2-(lo+hi)/2+8+(V.py||0);return g}
/* The SVG map moves sideways too: right-drag or Shift-drag, Shift and the arrow keys; kept within half the view */
const panTo=(v,f,px,py)=>{v.px=Math.max(-f.clientWidth/2,Math.min(f.clientWidth/2,px));v.py=Math.max(-f.clientHeight/2,Math.min(f.clientHeight/2,py))};
const panKey=(v,f,k)=>{const d={ArrowLeft:[40,0],ArrowRight:[-40,0],ArrowUp:[0,40],ArrowDown:[0,-40]}[k];if(d)panTo(v,f,(v.px||0)+d[0],(v.py||0)+d[1]);return !!d};
function P(g,x,y,z=0){const xr=x*Math.cos(V.yaw)-y*Math.sin(V.yaw),yr=x*Math.sin(V.yaw)+y*Math.cos(V.yaw);
 const up=-yr*Math.sin(g.e)+z*Math.cos(g.e),near=yr*Math.cos(g.e)+z*Math.sin(g.e),k=g.f/(DIST-near);
 return{x:+(g.cx+xr*k).toFixed(1),y:+(g.cy-up*k).toFixed(1),d:near,k}}
const pol=(r,a)=>[r*Math.cos(a*Math.PI/180),r*Math.sin(a*Math.PI/180)];
const pos=w=>pol(w.r,w.a);
const pts=a=>a.map(p=>p.x+","+p.y).join(" ");
function arc(g,r,a0,a1,z=0){let p=[];for(let i=0;i<=48;i++){const a=a0+(a1-a0)*i/48,[x,y]=pol(r,a);p.push(P(g,x,y,z))}return pts(p)}
function ring(g,r,z=0){return arc(g,r,0,360,z)}
function poly(g,x,y,rad,z,n,off){return[...Array(n)].map((_,i)=>{const a=(i*360/n+off)*Math.PI/180;return P(g,x+rad*Math.cos(a),y+rad*Math.sin(a),z)})}
// solid with lit sides and a soft cast shadow
function prism(g,top,bot,cx,cy,fill,stroke,sw,shadow=true,topOp=1){let o="";const n=top.length,c=P(g,cx,cy).d;
 if(shadow)o+=`<polygon points="${pts(bot.map(p=>({x:p.x+10*p.k/g.s*.9,y:p.y+6*p.k/g.s*.9})))}" fill="rgb(0 0 0/.32)" filter="url(#bl)"/>`;
 for(let i=0;i<n;i++){const j=(i+1)%n;if((top[i].d+top[j].d)/2<c-.5)continue;
  const ex=top[j].x-top[i].x,ey=top[j].y-top[i].y,len=Math.hypot(ex,ey)||1,lit=.06+.34*Math.max(0,(-ex/len*.8+ey/len*.2));
  o+=`<polygon points="${pts([top[i],top[j],bot[j],bot[i]])}" fill="var(--pedside)"/><polygon points="${pts([top[i],top[j],bot[j],bot[i]])}" fill="#000" opacity="${lit.toFixed(2)}"/>`}
 return o+`<polygon points="${pts(top)}" fill="${fill}" fill-opacity="${topOp}" stroke="${stroke}" stroke-width="${sw}"/>`}
const DEFS=`<defs><filter id="bl" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="5"/></filter>
 <radialGradient id="pl" cx="50%" cy="40%" r="60%"><stop offset="0" stop-color="var(--plane)"/><stop offset="1" stop-color="var(--pedside)"/></radialGradient>
 <linearGradient id="beam" x1="0" y1="1" x2="0" y2="0"><stop offset="0" stop-color="var(--accent)" stop-opacity=".55"/><stop offset="1" stop-color="var(--accent)" stop-opacity="0"/></linearGradient></defs>`;
// floor: thick disc, gradient top, grid
function floor(g,rings){let o=DEFS;
 o+=`<polygon points="${ring(g,R+22,-22)}" fill="var(--pedside)" stroke="var(--line)"/>`;
 o+=`<polygon points="${ring(g,R+22,-22)}" fill="#000" opacity=".25"/>`;
 o+=`<polygon points="${ring(g,R+22,0)}" fill="url(#pl)" stroke="var(--line2)"/>`;
 for(const r of rings)o+=`<polyline points="${ring(g,r)}" fill="none" stroke="var(--grid)" stroke-dasharray="3 4"/>`;
 for(let a=0;a<360;a+=30){const [x0,y0]=pol(40,a),[x1,y1]=pol(R+22,a),p=P(g,x0,y0),q=P(g,x1,y1);o+=`<line x1="${p.x}" y1="${p.y}" x2="${q.x}" y2="${q.y}" stroke="var(--grid)"/>`}
 return o}
// translucent wall around the disc; front half goes on the overlay
function wall(g,hgt,hot,front){let o="";for(let a=0;a<360;a+=6){const [x0,y0]=pol(R+22,a),[x1,y1]=pol(R+22,a+6),mid=P(g,...pol(R+22,a+3)).d;
  if(front!==(mid>0))continue;const q=[P(g,x0,y0,0),P(g,x1,y1,0),P(g,x1,y1,hgt),P(g,x0,y0,hgt)],on=hot&&hot(a);
  o+=`<polygon points="${pts(q)}" fill="${on?"var(--ink2)":"var(--grid)"}" fill-opacity="${on?(front?.3:.45):(front?.12:.3)}" stroke="var(--line2)" stroke-opacity="${front?.25:.4}" stroke-width=".8"/>`}
 return o}
function beam(g,x,y,z){const a=P(g,x,y,z),b=P(g,x,y,z+120);const w=4*a.k/g.s;return `<polygon points="${a.x-w},${a.y} ${a.x+w},${a.y} ${b.x+w*.4},${b.y} ${b.x-w*.4},${b.y}" fill="url(#beam)"/>`}
function liftLine(g,a,b,za,zb,lift){let p=[];for(let i=0;i<=24;i++){const t=i/24;p.push(P(g,a[0]+(b[0]-a[0])*t,a[1]+(b[1]-a[1])*t,za+(zb-za)*t+Math.sin(Math.PI*t)*lift))}return pts(p)}
const WALL=30;
function draw(){
 if(USE3D||!fig.clientWidth)return;
 const g=geom();let o=floor(g,SC.rings),fr="";
 const active=W.filter(w=>!w.leader&&["starting","running","waiting"].includes(stateAt(w,T))).length;
 for(let i=0;i<SC.slots;i++){const q=360/SC.slots,a0=i*q+4,a1=i*q+q-4;o+=`<polyline points="${arc(g,268,a0,a1)}" fill="none" stroke="${i<active?"var(--running)":"var(--line)"}" stroke-width="${i<active?4:3}" stroke-linecap="round"/>`}
 const spent=spentAt(T),hot=SC.budget?a=>((a+90+360)%360)<360*spent/SC.budget:null;
 o+=wall(g,WALL,hot,false);fr+=wall(g,WALL,hot,true);
 fr+=`<polyline points="${ring(g,R+22,WALL)}" fill="none" stroke="var(--line2)" stroke-opacity=".7"/>`;
 for(let m=0;m<16;m++){const a=-90+m*22.5,[lx,ly]=pol(R+56,a),l=P(g,lx,ly);
  if(m%4==0)o+=`<text x="${l.x}" y="${l.y+4}" text-anchor="middle" font-size="10" font-family="var(--mono)" fill="var(--ink3)">${fmt(Math.round(m*SC.span/16)).slice(0,5)}</text>`;
  const [x0,y0]=pol(R+22,a),p=P(g,x0,y0,WALL),q=P(g,x0,y0,WALL+(m%4?5:10));fr+=`<line x1="${p.x}" y1="${p.y}" x2="${q.x}" y2="${q.y}" stroke="var(--line2)"/>`}
 for(const [t,,k] of EV){if(t>T||!show[k])continue;const a=-90+t/SC.span*360,[x,y]=pol(R+22,a),p=P(g,x,y,WALL),col=KINDS[k]=="idle"?"var(--ink3)":`var(--${KINDS[k]})`;
  fr+=k=="denial"?`<rect x="${p.x-3}" y="${p.y-3}" width="6" height="6" fill="${col}" transform="rotate(45 ${p.x} ${p.y})"/>`:`<circle cx="${p.x}" cy="${p.y}" r="${k=="question"?3.6:2.6}" fill="${k=="question"?"var(--surf)":col}" stroke="${col}" stroke-width="${k=="question"?2:0}"/>`}
 if(mode=="replay"){const a=-90+T/SC.span*360,c=P(g,0,0);o+=`<polygon points="${c.x},${c.y} ${arc(g,R+22,a-16,a)}" fill="var(--halo)"/>`;
  const [ex,ey]=pol(R+22,a);o+=`<polygon points="${pts([P(g,0,0,0),P(g,ex,ey,0),P(g,ex,ey,WALL),P(g,0,0,40)])}" fill="var(--running)" fill-opacity=".18"/>`}
 const H=w=>w.leader?28:16;
 for(const w of W){if(!w.dep)continue;const d=W.find(v=>v.id==w.dep),st=stateAt(w,T);
  const col=w.dep=="L"?"var(--line2)":(st=="queued"?"var(--idle)":`var(--${({running:"running",starting:"running",waiting:"info",succeeded:"success"})[st]||"idle"})`);
  o+=`<polyline points="${liftLine(g,pos(d),pos(w),H(d),H(w),w.dep=="L"?26:60)}" fill="none" stroke="${col}" stroke-width="${w.dep=="L"?1.2:2.2}" ${w.dep=="L"||st=="queued"?'stroke-dasharray="4 4"':""}/>`}
 const order=W.map(w=>({w,d:P(g,...pos(w)).d})).sort((a,b)=>a.d-b.d);
 for(const {w} of order){const [x,y]=pos(w),rad=w.leader?36:26;
  o+=prism(g,poly(g,x,y,rad,H(w),6,30),poly(g,x,y,rad,0,6,30),x,y,"var(--ped)",w.id==sel?"var(--accent)":"var(--line)",w.id==sel?2:1);
  if(w.id==sel)o+=beam(g,x,y,H(w))}
 sv.innerHTML=o;$("sv2").innerHTML=fr;
 bots.innerHTML=order.map(({w},i)=>{const [x,y]=pos(w),p=P(g,x,y,H(w)),st=stateAt(w,T),sc=Math.max(.6,Math.min(1.7,p.k/g.s*Math.sqrt(V.zoom)));
  const size=(w.leader?80:62)*sc;
  return `<button class="bot" data-id="${w.id}" aria-pressed="${w.id==sel}" aria-label="${esc(w.title)}, ${WORDS[st]}" style="left:${p.x-size/2-40}px;top:${p.y-size*84/80+6*sc}px;width:${size+80}px;z-index:${i+1}">${robot(st,w.leader,size)}
  <span class="m-tag"><b>${w.leader?"":w.id+" "}${esc(w.title)}</b><i class="s-${st}"><span class="m-dot s-${st}"></span><span class="m-sw s-${st}">${WORDS[st]}</span><span style="color:var(--ink3)">${tagNote(w)}</span></i></span></button>`}).join("");
 $("bud").textContent=budgetText(spent);$("slots").textContent=`${active} of ${SC.slots}`;
}
function rows(){
 $("evs").innerHTML=EV.filter(e=>e[0]<=T&&show[e[2]]).reverse().map(([t,id,k,d])=>{const w=W.find(v=>v.id==id);const col=KINDS[k]=="idle"?"var(--ink2)":`var(--${KINDS[k]})`;
  return `<tr class="hit" data-id="${id}"><td>${fmt(t)}</td><td>${esc(w.leader?"Leader":id+" "+w.title)}</td><td style="color:${col}">${k}</td><td class="${["command","tool","file"].includes(k)?"mono":""}">${esc(d)}</td></tr>`}).join("");
}
function insp(){renderInspector()}
function chips(){$("chips").innerHTML=Object.keys(KINDS).map(k=>`<button class="m-chip" aria-pressed="${show[k]}" data-k="${k}">${k} <span class="num">${EV.filter(e=>e[2]==k&&e[0]<=T).length}</span></button>`).join("")}
function render(){draw();rows();insp();chips()}
const ro=new ResizeObserver(draw);ro.observe(fig);
// interactions
let drag=null;
fig.addEventListener("contextmenu",e=>e.preventDefault());
fig.addEventListener("pointerdown",e=>{if(USE3D||e.target.closest(".bot"))return;drag={x:e.clientX,y:e.clientY,yaw:V.yaw,el:V.el,pan:e.button===2||e.shiftKey,px:V.px||0,py:V.py||0};fig.setPointerCapture(e.pointerId)});
fig.addEventListener("pointermove",e=>{if(!drag)return;if(drag.pan){panTo(V,fig,drag.px+e.clientX-drag.x,drag.py+e.clientY-drag.y);draw();return}V.yaw=drag.yaw+(e.clientX-drag.x)/220;V.el=Math.max(.3,Math.min(1.35,drag.el-(e.clientY-drag.y)/260));draw()});
fig.addEventListener("pointerup",()=>drag=null);
fig.addEventListener("wheel",e=>{if(USE3D)return;e.preventDefault();V.zoom=Math.max(.6,Math.min(2.2,V.zoom*(e.deltaY<0?1.08:.93)));draw()},{passive:false});
fig.addEventListener("dblclick",e=>{if(USE3D||e.target.closest(".bot"))return;V={...V0};draw()});
fig.addEventListener("keydown",e=>{if(USE3D){if(e.target==fig&&ORCH3.key(e))e.preventDefault();return}if(e.shiftKey&&e.target==fig&&panKey(V,fig,e.key)){e.preventDefault();draw();return}const m={ArrowLeft:()=>V.yaw-=.12,ArrowRight:()=>V.yaw+=.12,ArrowUp:()=>V.el=Math.min(1.35,V.el+.08),ArrowDown:()=>V.el=Math.max(.3,V.el-.08),"+":()=>V.zoom=Math.min(2.2,V.zoom*1.1),"-":()=>V.zoom=Math.max(.6,V.zoom/1.1),"0":()=>V={...V0}}[e.key];if(m&&e.target==fig){e.preventDefault();m();draw()}});
bots.addEventListener("click",e=>{const b=e.target.closest(".bot");if(b){sel=b.dataset.id;render()}});
$("evs").addEventListener("click",e=>{const r=e.target.closest("tr");if(r){sel=r.dataset.id;render()}});
$("chips").addEventListener("click",e=>{const c=e.target.closest(".m-chip");if(c){show[c.dataset.k]=!show[c.dataset.k];render()}});
$("reset").onclick=()=>{if(USE3D)return ORCH3.reset();V={...V0};draw()};
let timer=null;
function setMode(m){mode=m;$("mLive").setAttribute("aria-checked",m=="live");$("mRep").setAttribute("aria-checked",m=="replay");$("rep").hidden=m=="live";$("rep").style.display=m=="live"?"none":"inline-flex";
 if(m=="live"){clearInterval(timer);timer=null;$("play").textContent="Play";T=NOW;$("t").value=NOW}else{T=0;$("t").value=0}$("tl").textContent=fmt(T);render()}
$("mLive").onclick=()=>setMode("live");$("mRep").onclick=()=>setMode("replay");
$("rep").style.display="none";
// ---- Services ----
const SW={running:["running","Running · healthy"],unhealthy:["unhealthy","Running · unhealthy"],restarting:["starting","Restarting"],exited0:["cancelled","Exited (0)"],exited1:["failed","Exited (1)"],paused:["interrupted","Paused"]};
const HOSTS={
 local:{meta:"local · this computer · docker context default",docker:"Docker 27.3",res:{os:"Ubuntu 24.04",kind:"Workstation",cores:8,cpu:31,mem:[12.4,32],disk:[188,512],up:"4 days",ip:"127.0.0.1"},groups:[{id:"sales",x:-178,y:60,repo:1}],
  c:[
   {n:"app-1",g:"sales",dx:-72,dy:-50,img:"sales-app:dev",st:"running",cpu:4.1,mem:212,lim:1024,ports:"3000→3000",up:"2h 14m",rs:0,health:"GET /health 200 every 10s",
    log:[["i","13:31:02","listening on :3000"],["i","13:31:40","GET /reports/sales 200 41ms"],["i","13:32:05","GET /reports/sales/export.csv 200 118ms"],["w","13:32:06","slow query: SalesQuery.all 96ms"]]},
   {n:"db-1",g:"sales",dx:72,dy:-50,img:"postgres:17",st:"running",cpu:1.2,mem:88,lim:512,ports:"5432 (internal)",up:"2h 14m",rs:0,health:"pg_isready every 5s",
    log:[["i","11:18:44","database system is ready to accept connections"],["i","13:20:10","checkpoint complete: wrote 42 buffers"]]},
   {n:"worker-1",g:"sales",dx:0,dy:62,img:"sales-worker:dev",st:"restarting",cpu:0,mem:0,lim:256,ports:"–",up:"restarting",rs:4,health:"none",
    log:[["i","13:33:50","starting report worker"],["e","13:33:51","Error: Cannot find module './sales-query'"],["e","13:33:51","    at Module._resolveFilename (node:internal/modules)"],["i","13:33:52","exited with code 1, restart 4 of 5"]]},
   {n:"ollama",g:null,x:175,y:-115,img:"ollama/ollama:0.9",st:"running",cpu:0.3,mem:1840,lim:8192,ports:"11434→11434",up:"3 days",rs:0,health:"none",
    log:[["i","09:02:11","Listening on [::]:11434"],["i","13:10:40","loaded model qwen3-coder:14b in 4.2s"]]},
   {n:"mailpit",g:null,x:180,y:125,img:"axllent/mailpit",st:"exited0",cpu:0,mem:0,lim:256,ports:"–",up:"stopped 3 days ago",rs:0,health:"none",
    log:[["i","Nov 30","received SIGTERM, shutting down"]]}]},
 vps:{meta:"vps · ssh vps · docker context default",docker:"Docker 27.1",res:{os:"Debian 12",kind:"VPS",cores:2,cpu:12,mem:[2.1,4],disk:[71,80],up:"21 days",ip:"via ssh vps"},groups:[{id:"crypta",x:-178,y:60}],
  c:[
   {n:"api-1",g:"crypta",dx:0,dy:-55,img:"crypta-api:1.4",st:"running",cpu:3.2,mem:182,lim:512,ports:"8080 (internal)",up:"6 days",rs:0,health:"GET /healthz 200",
    log:[["i","10:58:01","POST /v1/vault 201 23ms"],["i","10:58:40","GET /v1/vault/42 200 7ms"]]},
   {n:"web-1",g:"crypta",dx:-72,dy:52,img:"node:22-alpine",st:"unhealthy",cpu:0.4,mem:96,lim:256,ports:"5173 (internal)",up:"6 days",rs:0,health:"failing 3 times: GET / timed out after 5s",
    log:[["i","10:41:12","vite ready in 820 ms"],["w","10:59:03","health check timed out"],["w","10:59:13","health check timed out"]]},
   {n:"postgres-1",g:"crypta",dx:72,dy:52,img:"postgres:17",st:"running",cpu:1.1,mem:64,lim:512,ports:"5432 (internal)",up:"6 days",rs:0,health:"pg_isready",
    log:[["i","06:00:00","automatic vacuum of table vault.items"]]},
   {n:"caddy",g:null,x:175,y:-110,img:"caddy:2.8",st:"running",cpu:0.2,mem:28,lim:128,ports:"80, 443",up:"21 days",rs:0,health:"none",
    log:[["i","10:58:01","handled request host=crypta.example status=201"]]},
   {n:"backup",g:null,x:180,y:125,img:"restic/restic",st:"exited1",cpu:0,mem:0,lim:256,ports:"–",up:"failed 2 h ago",rs:0,health:"none",
    log:[["i","04:00:00","backup started"],["e","04:00:07","Fatal: unable to open repository: permission denied"]]}]}};
let host="local",sview="map",repoOnly=false,ssel="__host",stab="status",follow=true;
const sfig=$("sfig"),ssv=$("ssv"),sbots=$("sbots");
const list=()=>HOSTS[host].c.filter(c=>!repoOnly||c.g=="sales");
const cpos=c=>{if(!c.g)return[c.x,c.y];const g=HOSTS[host].groups.find(x=>x.id==c.g);return[g.x+c.dx,g.y+c.dy]};
function crate(st){return `<svg width="44" height="34" viewBox="0 0 44 34" class="s-${st}" aria-hidden="true"><rect x="2" y="6" width="40" height="24" rx="3" class="shell"/><path d="M10 10v16M16 10v16M22 10v16M28 10v16M34 10v16" stroke="var(--line2)" stroke-width="1.2"/><circle cx="38" cy="4" r="3.4" fill="var(--st)" ${st=="cancelled"||st=="interrupted"?'opacity=".5"':""}/></svg>`}
let SVv={yaw:-.2,el:.62,zoom:.95,px:0,py:0};const SV0={...SVv};
function sdraw(){
 if(USE3D)return sdraw3d();
 if(!sfig.isConnected||sview!="map"||!sfig.clientWidth)return;
 const keep=V;V=SVv;try{sdraw2()}finally{V=keep}}
function sdraw2(){
 const g=geom(sfig);let o=floor(g,[120,220]),fr=wall(g,WALL,null,true);o+=wall(g,WALL,null,false);
 fr+=`<polyline points="${ring(g,R+22,WALL)}" fill="none" stroke="var(--line2)" stroke-opacity=".7"/>`;
 const cs=list();let labels="";const GZ=14;
 for(const gr of HOSTS[host].groups){if(!cs.some(c=>c.g==gr.id))continue;
  const box=(z)=>[[-125,-105],[125,-105],[125,105],[-125,105]].map(([dx,dy])=>P(g,gr.x+dx,gr.y+dy,z));
  o+=prism(g,box(GZ),box(0),gr.x,gr.y,"var(--surf)","var(--line2)",1,true,.85);
  const l=P(g,gr.x-118,gr.y+105,0);labels+=`<span class="grp" style="left:${l.x}px;top:${l.y+6}px">PROJECT ${gr.id} · ${cs.filter(c=>c.g==gr.id).length}${gr.repo?" · repo sales":""}</span>`}
 o+=prism(g,poly(g,0,0,32,24,6,30),poly(g,0,0,32,0,6,30),0,0,"var(--ped)","var(--line2)",1);
 const ord=cs.map(c=>({c,d:P(g,...cpos(c)).d})).sort((a,b)=>a.d-b.d);
 const Z=c=>(c.g?GZ:0);
 for(const {c} of ord){const [x,y]=cpos(c);o+=prism(g,poly(g,x,y,22,Z(c)+16,4,45),poly(g,x,y,22,Z(c),4,45),x,y,"var(--ped)",c.n==ssel?"var(--accent)":"var(--line)",c.n==ssel?2:1,!c.g);
  if(c.n==ssel)o+=beam(g,x,y,Z(c)+16)}
 ssv.innerHTML=o;$("ssv2").innerHTML=fr;
 const hc=P(g,0,0,0);
 sbots.innerHTML=labels+`<span class="grp" style="left:${hc.x-30}px;top:${hc.y+14}px">HOST ${host}</span>`+ord.map(({c},i)=>{const [x,y]=cpos(c),p=P(g,x,y,Z(c)+16),[st,w]=SW[c.st],sc=Math.max(.7,Math.min(1.5,p.k/g.s));
  return `<button class="bot" data-c="${c.n}" aria-pressed="${c.n==ssel}" aria-label="${c.n}, ${w}" style="left:${p.x-80}px;top:${p.y-34*sc}px;width:160px;z-index:${i+1}"><span style="display:block;transform:scale(${sc.toFixed(2)});transform-origin:50% 100%">${crate(st)}</span><span class="m-tag"><b>${c.n}</b><i><span class="m-dot s-${st}"></span><span class="m-sw s-${st}">${w}</span></i></span></button>`}).join("");
}
function slistDraw(){$("srows").innerHTML=list().map(c=>{const [st,w]=SW[c.st];return `<tr class="hit" data-c="${c.n}"><td style="color:var(--ink)">${c.n}</td><td>${c.g||"–"}</td><td><span class="m-sw s-${st}"><span class="m-dot s-${st}"></span> ${w}</span></td><td class="num">${c.cpu}%</td><td class="num">${c.mem} MB</td><td class="mono">${c.ports}</td><td>${c.up}</td></tr>`}).join("")}
function spark(seed,on){let v=[],x=seed;for(let i=0;i<40;i++){x=(x*9301+49297)%233280;v.push(on?Math.max(.5,seed%7+(x/233280-.5)*4):0)}const m=Math.max(...v,1);
 return `<svg width="100%" height="34" viewBox="0 0 200 34" preserveAspectRatio="none" aria-label="CPU, last 2 minutes"><polyline fill="none" stroke="var(--running)" stroke-width="1.5" points="${v.map((y,i)=>(i*200/39).toFixed(1)+","+(32-y/m*28).toFixed(1)).join(" ")}"/></svg>`}
function hostPanel(el){const H=HOSTS[host],r=H.res,pc=(a,b)=>Math.round(a/b*100),bar=(lbl,a,b,u)=>`<div class="lbl" style="padding-left:0">${lbl} <span class="num">${a} of ${b} ${u}</span></div><div class="meter"><i style="width:${pc(a,b)}%;${pc(a,b)>80?"background:var(--warning)":""}"></i></div>`;
 el.hidden=false;el.innerHTML=`<h4><span class="m-dot s-running"></span>${host}<button class="btn sm ghost" id="sx" style="margin-left:auto" aria-label="Close panel" title="Close">✕</button></h4>
 <div class="small mono" style="margin-top:4px">${H.meta}</div>
 <dl class="m-kv" style="grid-template-columns:90px minmax(0,1fr)"><dt>Kind</dt><dd>${r.kind}</dd><dt>System</dt><dd>${r.os}</dd><dt>Engine</dt><dd>${H.docker}</dd><dt>Uptime</dt><dd>${r.up}</dd><dt>Address</dt><dd class="mono">${r.ip}</dd><dt>Containers</dt><dd class="num">${H.c.length}</dd></dl>
 <div class="lbl" style="padding-left:0">CPU <span class="num">${r.cpu}% of ${r.cores} cores</span></div>${spark(r.cores*5+1,true)}
 ${bar("Memory",r.mem[0],r.mem[1],"GB")}${bar("Disk",r.disk[0],r.disk[1],"GB")}
 <p class="small" style="margin-top:14px">${PUP?"The host holds every container by a cable: taut and lit while it is up, slack while it waits, cut when it stopped. Its head turns to the container that needs attention.":"Each cable is a container; light runs along the cables of the containers that are up."} The three rings on the floor are CPU, memory and disk, from the inside out.</p>`;
 $("sx").onclick=()=>{ssel=null;srender()}}
function sinsp(){const el=$("sinsp");if(ssel=="__host")return hostPanel(el);const c=HOSTS[host].c.find(x=>x.n==ssel);if(!c||!list().includes(c)){el.hidden=true;return}el.hidden=false;const [st,w]=SW[c.st],on=c.st=="running"||c.st=="unhealthy";
 let body="";
 if(stab=="status")body=`<dl class="m-kv" style="grid-template-columns:90px minmax(0,1fr)"><dt>State</dt><dd><span class="m-sw s-${st}"><span class="m-dot s-${st}"></span> ${w}</span></dd><dt>Health</dt><dd>${c.health}</dd><dt>Uptime</dt><dd>${c.up}</dd><dt>Restarts</dt><dd class="num">${c.rs}</dd><dt>Ports</dt><dd class="mono">${c.ports}</dd></dl>
  <div class="lbl" style="padding-left:0">CPU ${c.cpu}%</div>${spark(c.n.length*7+3,on)}
  <div class="lbl" style="padding-left:0">Memory <span class="num">${c.mem} of ${c.lim} MB</span></div><div class="meter"><i style="width:${Math.round(c.mem/c.lim*100)}%"></i></div>`;
 else if(stab=="logs")body=`<div style="display:flex;gap:6px;margin-bottom:8px"><button class="m-chip" id="fol" aria-pressed="${follow}" style="text-decoration:none">Follow</button><button class="m-chip">stderr only</button><button class="m-chip">Copy</button></div><div class="log" id="slog">${c.log.map(([k,t,l])=>`<div class="${k}"><time>${t}</time>${esc(l)}</div>`).join("")}</div>`;
 else body=`<dl class="m-kv" style="grid-template-columns:90px minmax(0,1fr)"><dt>Image</dt><dd class="mono">${c.img}</dd><dt>Project</dt><dd class="mono">${c.g?c.g+" / "+c.n.replace(/-\d$/,""):"none"}</dd><dt>Created</dt><dd>by docker compose up</dd><dt>Networks</dt><dd class="mono">${c.g||"bridge"}_default</dd><dt>Mounts</dt><dd class="mono">${c.g?"./data → /var/lib/data":"–"}</dd><dt>Env</dt><dd>12 variables, values hidden</dd></dl>`;
 el.innerHTML=`<h4>${crate(st).replace('width="44" height="34"','width="30" height="24"')}${c.n}<button class="btn sm ghost" id="sx" style="margin-left:auto" aria-label="Close panel" title="Close">✕</button></h4>
 <div class="small mono" style="margin-top:4px">${c.img} · ${host}</div>
 <div class="ctabs" role="tablist">${["status","logs","details"].map(t=>`<button role="tab" aria-selected="${stab==t}" data-t="${t}">${t[0].toUpperCase()+t.slice(1)}</button>`).join("")}</div>${body}
 <p class="small" style="margin-top:14px">Restart and Stop come later; this first version only reads.</p>`;
 $("sx").onclick=()=>{ssel=null;srender()};
 const lg=$("slog");if(lg)lg.scrollTop=lg.scrollHeight;
}
function srender(){const h=HOSTS[host],cs=list();$("stitle").textContent=repoOnly?"Services of the sales repo":"Services";$("dk").innerHTML=`<span class="m-dot s-running"></span> ${h.docker} detected`;$("hmeta").textContent=h.meta;
 const n=k=>cs.filter(c=>c.st==k).length;$("hcount").textContent=`${cs.length} containers · ${n("running")+n("unhealthy")} running · ${n("unhealthy")} unhealthy · ${n("restarting")} restarting`;
 $("sfig").hidden=sview!="map";$("slist").hidden=sview!="list";sdraw();slistDraw();sinsp()}
const sro=new ResizeObserver(sdraw);sro.observe(sfig);
document.querySelectorAll("[data-h]").forEach(b=>b.onclick=()=>{host=b.dataset.h;if(host!="local")repoOnly=false;$("repoOnly").setAttribute("aria-pressed",repoOnly);ssel=HOSTS[host].c[1].n;document.querySelectorAll("[data-h]").forEach(x=>x.setAttribute("aria-checked",x==b));srender()});
document.querySelectorAll("[data-v]").forEach(b=>b.onclick=()=>{sview=b.dataset.v;document.querySelectorAll("[data-v]").forEach(x=>x.setAttribute("aria-checked",x==b));srender()});
$("repoOnly").onclick=()=>{repoOnly=!repoOnly;if(repoOnly&&host!="local"){host="local";document.querySelectorAll("[data-h]").forEach(b=>b.setAttribute("aria-checked",b.dataset.h=="local"))}$("repoOnly").setAttribute("aria-pressed",repoOnly);srender()};
sbots.addEventListener("click",e=>{const b=e.target.closest(".bot");if(b){ssel=b.dataset.c;srender()}});
$("srows").addEventListener("click",e=>{const r=e.target.closest("tr");if(r){ssel=r.dataset.c;srender()}});
$("sinsp").addEventListener("click",e=>{const t=e.target.closest("[data-t]");if(t){stab=t.dataset.t;srender()}if(e.target.id=="fol"){follow=!follow;sinsp()}});
let sdrag=null;
sfig.addEventListener("contextmenu",e=>e.preventDefault());
sfig.addEventListener("pointerdown",e=>{if(USE3D||e.target.closest(".bot"))return;sdrag={x:e.clientX,y:e.clientY,yaw:SVv.yaw,el:SVv.el,pan:e.button===2||e.shiftKey,px:SVv.px||0,py:SVv.py||0};sfig.setPointerCapture(e.pointerId)});
sfig.addEventListener("pointermove",e=>{if(!sdrag)return;if(sdrag.pan){panTo(SVv,sfig,sdrag.px+e.clientX-sdrag.x,sdrag.py+e.clientY-sdrag.y);sdraw();return}SVv.yaw=sdrag.yaw+(e.clientX-sdrag.x)/220;SVv.el=Math.max(.3,Math.min(1.35,sdrag.el-(e.clientY-sdrag.y)/260));sdraw()});
sfig.addEventListener("pointerup",()=>sdrag=null);
sfig.addEventListener("wheel",e=>{if(USE3D)return;e.preventDefault();SVv.zoom=Math.max(.6,Math.min(2.2,SVv.zoom*(e.deltaY<0?1.08:.93)));sdraw()},{passive:false});
sfig.addEventListener("dblclick",e=>{if(USE3D||e.target.closest(".bot"))return;SVv={...SV0};sdraw()});
sfig.addEventListener("keydown",e=>{if(e.target!=sfig)return;if(USE3D){if(SVC3.key(e))e.preventDefault();return}if(e.shiftKey&&panKey(SVv,sfig,e.key)){e.preventDefault();sdraw();return}
 const m={ArrowLeft:()=>SVv.yaw-=.12,ArrowRight:()=>SVv.yaw+=.12,ArrowUp:()=>SVv.el=Math.min(1.35,SVv.el+.08),ArrowDown:()=>SVv.el=Math.max(.3,SVv.el-.08),"+":()=>SVv.zoom=Math.min(2.2,SVv.zoom*1.1),"-":()=>SVv.zoom=Math.max(.6,SVv.zoom/1.1),"0":()=>SVv={...SV0}}[e.key];if(m){e.preventDefault();m();sdraw()}});
const POOL=["GET /reports/sales 200 38ms","GET /health 200 2ms","GET /reports/sales/export.csv 200 121ms"];let pi=0;
setInterval(()=>{if(!sfig.isConnected||stab!="logs"||!follow)return;const c=HOSTS[host].c.find(x=>x.n==ssel);if(!c||c.st!="running"||c.log.length>40)return;
 const d=new Date();c.log.push(["i",[d.getHours(),d.getMinutes(),d.getSeconds()].map(n=>String(n).padStart(2,"0")).join(":"),POOL[pi++%POOL.length]]);sinsp()},2000);

$("t").oninput=e=>{T=+e.target.value;$("tl").textContent=fmt(T);render()};
$("play").onclick=()=>{if(timer){clearInterval(timer);timer=null;$("play").textContent="Play";return}
 if(T>=NOW)T=0;$("play").textContent="Pause";timer=setInterval(()=>{T=Math.min(NOW,T+6);$("t").value=T;$("tl").textContent=fmt(T);render();if(T>=NOW){clearInterval(timer);timer=null;$("play").textContent="Play"}},60)};
// ---------- 3D with three.js (falls back to the SVG drawing above) ----------
const RM=matchMedia("(prefers-reduced-motion: reduce)");
const tokEl=document.createElement("i");tokEl.style.display="none";document.querySelector(".q").appendChild(tokEl);
const tok=n=>{tokEl.style.color=`var(${n})`;return new THREE.Color(getComputedStyle(tokEl).color).convertSRGBToLinear()};
function glOK(){try{const c=document.createElement("canvas");return !!(window.THREE&&THREE.OrbitControls&&(c.getContext("webgl2")||c.getContext("webgl")))}catch(e){return false}}
const D2R=Math.PI/180,WR=R+22;
const STC={queued:"--idle",idle:"--idle",dormant:"--idle",cancelled:"--idle",starting:"--running",running:"--running",waiting:"--info",succeeded:"--success",failed:"--danger",interrupted:"--warning",unhealthy:"--warning"};
function std(c,o={}){return new THREE.MeshStandardMaterial(Object.assign({color:c,roughness:.75,metalness:.05},o))}
function glow(c,i=1){return new THREE.MeshStandardMaterial({color:c,emissive:c,emissiveIntensity:i,roughness:.4})}
function mesh(geo,mat,x=0,y=0,z=0){const m=new THREE.Mesh(geo,mat);m.position.set(x,y,z);m.castShadow=true;m.receiveShadow=true;return m}
function loop(points,color,opacity=1,dashed=false){const g=new THREE.BufferGeometry().setFromPoints(points);
 const m=dashed?new THREE.LineDashedMaterial({color,dashSize:6,gapSize:5,transparent:opacity<1,opacity}):new THREE.LineBasicMaterial({color,transparent:opacity<1,opacity});
 const l=new THREE.Line(g,m);if(dashed)l.computeLineDistances();return l}
const circ=(r,y,n=128)=>[...Array(n+1)].map((_,i)=>{const a=i/n*Math.PI*2;return new THREE.Vector3(r*Math.cos(a),y,r*Math.sin(a))});
function hexTex(){const c=document.createElement("canvas");c.width=256;c.height=64;const x=c.getContext("2d");x.strokeStyle="rgba(255,255,255,.9)";x.lineWidth=2;
 const s=10,h=s*Math.sqrt(3);for(let row=-1;row<5;row++)for(let col=-1;col<12;col++){const cx=col*s*3+(row%2?s*1.5:0),cy=row*h/2;x.beginPath();for(let i=0;i<7;i++){const a=i*Math.PI/3;x.lineTo(cx+s*Math.cos(a),cy+s*Math.sin(a))}x.stroke()}
 const t=new THREE.CanvasTexture(c);t.wrapS=t.wrapT=THREE.RepeatWrapping;t.repeat.set(14,1);return t}
function ribTex(){const c=document.createElement("canvas");c.width=128;c.height=32;const x=c.getContext("2d");
 for(let i=0;i<128;i+=8){const g=x.createLinearGradient(i,0,i+8,0);g.addColorStop(0,"#fff");g.addColorStop(.5,"#bdbdbd");g.addColorStop(1,"#fff");x.fillStyle=g;x.fillRect(i,0,8,32)}
 const t=new THREE.CanvasTexture(c);t.wrapS=THREE.RepeatWrapping;return t}
function qTex(col){const c=document.createElement("canvas");c.width=c.height=64;const x=c.getContext("2d");x.fillStyle="#fff";x.beginPath();x.arc(32,32,28,0,7);x.fill();
 x.fillStyle="#"+col.getHexString();x.font="bold 40px sans-serif";x.textAlign="center";x.textBaseline="middle";x.fillText("?",32,35);return new THREE.CanvasTexture(c)}
let HEX=null,RIB=null;
// state indicator: same shapes as the Dot
function indicator(st,anims){const c=tok(STC[st]||"--idle"),g=new THREE.Group();let m;
 switch(st){
  case "running":m=mesh(new THREE.SphereGeometry(3,16,12),glow(c,.9));const h=mesh(new THREE.SphereGeometry(6,16,12),new THREE.MeshBasicMaterial({color:c,transparent:true,opacity:.22,depthWrite:false}));h.castShadow=false;g.add(h);
   anims.push(t=>{if(RM.matches)return;const s=1+.35*Math.sin(t*3.9);h.scale.setScalar(s);h.material.opacity=.3-.12*s+.12});break;
  case "succeeded":m=mesh(new THREE.SphereGeometry(3.4,16,12),glow(c,.6));break;
  case "failed":m=mesh(new THREE.OctahedronGeometry(4),glow(c,.6));break;
  case "cancelled":m=mesh(new THREE.BoxGeometry(5.5,5.5,5.5),std(c));break;
  case "interrupted":m=new THREE.Group();m.add(mesh(new THREE.BoxGeometry(2,7,2),glow(c,.5),-2.2),mesh(new THREE.BoxGeometry(2,7,2),glow(c,.5),2.2));break;
  case "unhealthy":m=mesh(new THREE.SphereGeometry(3.4,16,12),glow(c,.8));break;
  case "starting":m=mesh(new THREE.TorusGeometry(3.2,.8,8,24,Math.PI*1.5),glow(c,.8));anims.push(t=>{if(!RM.matches)m.rotation.z=-t*6.3});break;
  case "waiting":m=mesh(new THREE.TorusGeometry(3.2,1.5,10,24),glow(c,.6));break;
  case "dormant":m=mesh(new THREE.TorusGeometry(3.2,.7,8,24),std(c,{transparent:true,opacity:.5}));break;
  default:m=mesh(new THREE.TorusGeometry(3.2,.7,8,24),std(c));
 }
 g.add(m);return g}
function robot3d(st,leader,anims){
 const g=new THREE.Group(),c=tok(STC[st]||"--idle"),dim=["queued","cancelled","idle","dormant"].includes(st);
 const shell=std(tok("--robot"),{roughness:.55,transparent:dim,opacity:dim?.75:1}),dark=std(tok("--visor"),{roughness:.25,metalness:.3}),joint=std(tok("--line2"));
 const body=mesh(new THREE.BoxGeometry(22,18,16),shell,0,14,0);g.add(body);
 g.add(mesh(new THREE.CylinderGeometry(4,5,4,12),joint,0,25,0));
 const head=new THREE.Group();head.position.y=37;g.add(head);
 head.add(mesh(new THREE.BoxGeometry(32,21,22),shell));
 head.add(mesh(new THREE.BoxGeometry(26,12,1.5),dark,0,1,11.2));
 const em=dim?.25:.9,E=(w,h,x,y,rz=0)=>{const e=mesh(new THREE.BoxGeometry(w,h,1),glow(c,em),x,y,12.2);e.rotation.z=rz;e.castShadow=false;head.add(e)};
 for(const s of [-1,1]){const x=s*6;
  if(dim)E(5,1.4,x,0);
  else if(st=="succeeded"){E(3.6,1.4,x-1.2,1,.7);E(3.6,1.4,x+1.2,1,-.7)}
  else if(st=="failed"){E(6,1.3,x,1,.8);E(6,1.3,x,1,-.8)}
  else if(st=="interrupted"){E(1.6,7,x,1)}
  else E(4,6,x,st=="waiting"?2.5:.5);
 }
 head.add(mesh(new THREE.CylinderGeometry(.8,.8,9,8),joint,0,15,0));
 const ind=indicator(st,anims);ind.position.y=23;head.add(ind);
 if(leader){const hs=mesh(new THREE.TorusGeometry(18,1.6,8,32,Math.PI),joint,0,2,0);hs.rotation.y=Math.PI/2;head.add(hs);
  for(const s of [-1,1]){const cup=mesh(new THREE.CylinderGeometry(4.5,4.5,4,16),shell,s*17.5,0,0);cup.rotation.z=Math.PI/2;head.add(cup)}
  const mic=mesh(new THREE.CylinderGeometry(.7,.7,12,6),joint,-14,-6,7);mic.rotation.x=Math.PI/2.4;head.add(mic)}
 // arms
 const arms=[];for(const s of [-1,1]){const p=new THREE.Group();p.position.set(s*13.5,21,0);g.add(p);
  const a=mesh(new THREE.CylinderGeometry(2.3,2,15,10),joint,0,-7,0);p.add(a);p.add(mesh(new THREE.SphereGeometry(3,12,10),shell,0,-15,0));arms.push(p)}
 const raise=st=="waiting";
 arms.forEach((p,i)=>{p.rotation.x=raise&&i==1?0:-1.0});
 if(raise){arms[1].rotation.z=2.5;const sp=new THREE.Sprite(new THREE.SpriteMaterial({map:qTex(c),depthTest:false}));sp.scale.set(14,14,1);sp.position.set(24,72,0);g.add(sp);
  anims.push(t=>{if(!RM.matches)sp.position.y=72+Math.sin(t*3)*2})}
 if(st=="running")anims.push(t=>{if(RM.matches)return;arms[0].rotation.x=-1.0+.28*Math.sin(t*12);arms[1].rotation.x=-1.0+.28*Math.sin(t*12+Math.PI)});
 if(st=="succeeded")arms.forEach(p=>p.rotation.x=-.15);
 // desk
 if(leader){const cb=mesh(new THREE.BoxGeometry(18,22,1.6),std(tok("--surf")),0,14,14);cb.rotation.x=-.35;g.add(cb);
  for(let i=0;i<3;i++){const l=mesh(new THREE.BoxGeometry(i==1?12:9,1.4,.4),glow(c,.5),-1,20-i*5,15.2-i*1.8);l.rotation.x=-.35;l.castShadow=false;g.add(l)}}
 else{g.add(mesh(new THREE.BoxGeometry(32,4,14),std(tok("--strong")),0,5,19));
  const scr=mesh(new THREE.BoxGeometry(28,14,1.4),dark,0,13,26);scr.rotation.x=.25;g.add(scr);
  const ls=[];for(let i=0;i<3;i++){const l=mesh(new THREE.BoxGeometry([12,18,8][i],1.4,.4),glow(c,dim?.15:.8),-12+[12,18,8][i]/2+1.5,17-i*3.6,26.4-i*.9);l.rotation.x=.25;l.castShadow=false;scr.parent.add(l);ls.push(l)}
  if(st=="running")anims.push(t=>{if(!RM.matches)ls.forEach((l,i)=>l.visible=Math.sin(t*5+i*1.7)>-.3)})}
 g.scale.setScalar(leader?1.8:1.45);
 g.userData.face=true;return g}
function crate3d(st,anims){const g=new THREE.Group(),c=tok(STC[st]||"--idle"),dim=["cancelled","failed"].includes(st);
 if(!RIB)RIB=ribTex();const tex=RIB.clone();tex.needsUpdate=true;tex.repeat.set(5,1);
 const side=std(tok("--robot"),{map:tex,roughness:.6,transparent:dim,opacity:dim?.7:1}),plain=std(tok("--robot"),{roughness:.6,transparent:dim,opacity:dim?.7:1});
 const box=mesh(new THREE.BoxGeometry(50,26,24),[plain,plain,plain,plain,side,side],0,13,0);g.add(box);
 const fr=std(tok("--line2"));
 for(const x of [-25,25])for(const y of [0.8,25.2])g.add(mesh(new THREE.BoxGeometry(1.6,1.6,24.6),fr,x,y,0));
 for(const x of [-25,25])for(const z of [-12,12])g.add(mesh(new THREE.BoxGeometry(1.6,26,1.6),fr,x,13,z));
 const band=mesh(new THREE.BoxGeometry(40,1.6,.5),glow(c,dim?.1:.7),0,21,12.3);band.castShadow=false;g.add(band);
 const ind=indicator(st=="restarting"?"starting":st,anims);ind.position.set(20,31,8);g.add(ind);
 return g}
function rack3d(anims){const g=new THREE.Group(),frame=std(tok("--visor"),{roughness:.4,metalness:.4}),run=tok("--running");
 const W2=46,H2=96,D2=42;
 for(const x of [-W2/2,W2/2])for(const z of [-D2/2,D2/2])g.add(mesh(new THREE.BoxGeometry(3,H2,3),frame,x,H2/2,z));
 for(const y of [1.5,H2-1.5])g.add(mesh(new THREE.BoxGeometry(W2+3,3,D2+3),frame,0,y,0));
 g.add(mesh(new THREE.BoxGeometry(W2,H2-6,1),frame,0,H2/2,-D2/2+1));
 const leds=[];for(let i=0;i<7;i++){const y=10+i*11.5,u=mesh(new THREE.BoxGeometry(W2-6,9,D2-6),std(tok("--robot"),{roughness:.5}),0,y,0);g.add(u);
  for(let k=0;k<4;k++){const v=mesh(new THREE.BoxGeometry(1.2,5,.4),frame,-14+k*3,y,D2/2-2.6);v.castShadow=false;g.add(v)}
  const l=mesh(new THREE.BoxGeometry(2.4,2.4,.6),glow(i==5?tok("--warning"):run,.9),14,y+1.5,D2/2-2.6);l.castShadow=false;g.add(l);leds.push(l);
  const l2=mesh(new THREE.BoxGeometry(8,1,.5),glow(run,.5),5,y-2,D2/2-2.6);l2.castShadow=false;g.add(l2);leds.push(l2)}
 const glass=new THREE.Mesh(new THREE.BoxGeometry(W2-2,H2-6,1),new THREE.MeshPhysicalMaterial({color:tok("--grid"),transparent:true,opacity:.18,roughness:.1,metalness:0,depthWrite:false}));glass.position.set(0,H2/2,D2/2+.5);g.add(glass);
 const beacon=mesh(new THREE.CylinderGeometry(3,3,4,16),glow(run,.9),W2/2-6,H2+2,D2/2-6);g.add(beacon);
 anims.push(t=>{if(RM.matches)return;leds.forEach((l,i)=>l.material.emissiveIntensity=Math.sin(t*(3+i%5)+i*2.1)>-.2?.9:.15)});
 g.userData.h=H2;return g}
function gauge(root,r,frac,label,anims){const bg=new THREE.Mesh(new THREE.RingGeometry(r-2.5,r+2.5,96),new THREE.MeshBasicMaterial({color:tok("--grid"),side:THREE.DoubleSide}));bg.rotation.x=-Math.PI/2;bg.position.y=.7;root.add(bg);
 const col=frac>.8?tok("--warning"):tok("--ink2");const f=new THREE.Mesh(new THREE.RingGeometry(r-2.5,r+2.5,96,1,Math.PI/2-frac*Math.PI*2,frac*Math.PI*2),new THREE.MeshStandardMaterial({color:col,emissive:col,emissiveIntensity:.35,side:THREE.DoubleSide}));
 f.rotation.x=-Math.PI/2;f.position.y=.9;root.add(f)}
function cable(root,from,to,st,anims){const [x,y,z]=to,mid=new THREE.Vector3(x*.5,2,z*.5);
 const cur=new THREE.CatmullRomCurve3([new THREE.Vector3(from[0],2,from[2]),new THREE.Vector3(x*.25,1.5,z*.25),mid,new THREE.Vector3(x*.85,1.5,z*.85),new THREE.Vector3(x,y+1,z)]);
 const live=["running","unhealthy","starting"].includes(st),col=live?tok(STC[st]):tok("--line2");
 root.add(mesh(new THREE.TubeGeometry(cur,60,1.4,8,false),std(col,{roughness:.4,transparent:!live,opacity:live?1:.45,emissive:live?col:0x000000,emissiveIntensity:.15})));
 if(live&&st!=="starting"){for(let k=0;k<2;k++){const pk=mesh(new THREE.SphereGeometry(2.4,10,8),glow(col,1.2));pk.castShadow=false;root.add(pk);
  anims.push(t=>{const u=RM.matches?.5:((t*.35+k*.5)%1);pk.position.copy(cur.getPointAt(u));pk.position.y+=1.2})}}}
function server3d(c,anims){const g=new THREE.Group();g.add(mesh(new THREE.BoxGeometry(26,44,22),std(tok("--robot"),{roughness:.5}),0,22,0));
 const leds=[];for(let i=0;i<5;i++){const l=mesh(new THREE.BoxGeometry(18,1.6,.6),glow(c,.8),0,8+i*7.5,11.3);l.castShadow=false;g.add(l);leds.push(l)}
 anims.push(t=>{if(!RM.matches)leds.forEach((l,i)=>l.material.emissiveIntensity=.4+.5*(Math.sin(t*4+i*1.3)>0))});return g}
function hexPed(rad,h,selected){const g=new THREE.Group();const m=mesh(new THREE.CylinderGeometry(rad,rad*1.04,h,6),std(tok("--ped"),{roughness:.85}),0,h/2,0);g.add(m);
 const e=new THREE.LineSegments(new THREE.EdgesGeometry(m.geometry),new THREE.LineBasicMaterial({color:selected?tok("--accent"):tok("--line")}));e.position.y=h/2;g.add(e);return g}
function beam3d(h0){const m=new THREE.Mesh(new THREE.CylinderGeometry(4,10,150,20,1,true),new THREE.MeshBasicMaterial({color:tok("--accent"),transparent:true,opacity:.16,depthWrite:false,side:THREE.DoubleSide}));m.position.y=h0+75;return m}
function arena(root){
 const base=mesh(new THREE.CylinderGeometry(WR,WR+4,22,128),std(tok("--pedside"),{roughness:.9}),0,-11,0);root.add(base);
 const top=mesh(new THREE.CircleGeometry(WR,128),PUP?std(new THREE.Color(0x06090d),{roughness:.35,metalness:.4}):std(tok("--plane"),{roughness:.95}));top.rotation.x=-Math.PI/2;top.position.y=.05;top.castShadow=false;root.add(top);
 if(!HEX)HEX=hexTex();
 const wall=new THREE.Mesh(new THREE.CylinderGeometry(WR,WR,WALL,128,1,true),new THREE.MeshBasicMaterial({color:PUP?tok("--running"):tok("--line2"),blending:PUP?THREE.AdditiveBlending:THREE.NormalBlending,map:HEX,alphaMap:HEX,transparent:true,opacity:PUP?.8:.55,side:THREE.DoubleSide,depthWrite:false}));wall.position.y=WALL/2;root.add(wall);
 const glass=new THREE.Mesh(new THREE.CylinderGeometry(WR,WR,WALL,128,1,true),new THREE.MeshBasicMaterial({color:tok("--grid"),transparent:true,opacity:.18,side:THREE.DoubleSide,depthWrite:false}));glass.position.y=WALL/2;root.add(glass);
 root.add(loop(circ(WR,WALL),tok("--line2"),.8));root.add(loop(circ(WR,.3),tok("--line2"),.8));
 return wall}
function ringsAndRays(root,rings){if(PUP){neonFloor(root);root.add(loop(circ(WR,.6),tok("--running"),.9))}for(const r of rings)root.add(loop(circ(r,.4),PUP?tok("--running"):tok("--grid"),PUP?.6:1,true));
 for(let a=0;a<360;a+=30){const [x,y]=pol(WR,a),[x0,y0]=pol(40,a);root.add(loop([new THREE.Vector3(x0,.4,y0),new THREE.Vector3(x,.4,y)],tok("--grid")))}}
function dispose(o){o.traverse(n=>{if(n.geometry)n.geometry.dispose();if(n.material)(Array.isArray(n.material)?n.material:[n.material]).forEach(m=>{if(m.map&&m.map!==HEX&&m.map!==RIB)m.map.dispose();m.dispose()})})}
// ---------- Puppeteer style ----------
let PUP=true;
function limb(a,b,r,mat){const d=b.clone().sub(a),m=mesh(new THREE.CylinderGeometry(r,r*.85,d.length(),12),mat);m.position.copy(a).add(b).multiplyScalar(.5);m.quaternion.setFromUnitVectors(new THREE.Vector3(0,1,0),d.clone().normalize());return m}
function puppeteer3d(anims,arms=4){
 const g=new THREE.Group(),shell=std(tok("--robot"),{roughness:.45,metalness:.35}),metal=std(tok("--visor"),{roughness:.35,metalness:.6}),joint=std(tok("--line2"),{roughness:.4,metalness:.5}),ends=[],bars=[];
 // hover skirt and thrusters
 g.add(mesh(new THREE.CylinderGeometry(30,16,46,8),metal,0,-58,0));
 const thr=new THREE.Mesh(new THREE.ConeGeometry(14,60,20,1,true),new THREE.MeshBasicMaterial({color:tok("--running"),transparent:true,opacity:.35,blending:THREE.AdditiveBlending,depthWrite:false,side:THREE.DoubleSide}));thr.rotation.x=Math.PI;thr.position.y=-110;g.add(thr);
 // chassis
 const torso=new THREE.Group();g.add(torso);
 torso.add(mesh(new THREE.BoxGeometry(96,64,54),shell,0,0,0));
 torso.add(mesh(new THREE.BoxGeometry(70,18,46),metal,0,-40,0));
 for(const y of [-14,-6,2])torso.add(mesh(new THREE.BoxGeometry(30,2.4,1),metal,-26,y,27.3));
 const core=mesh(new THREE.CylinderGeometry(11,11,4,24),glow(tok("--accent"),1),14,4,27);core.rotation.x=Math.PI/2;core.castShadow=false;torso.add(core);
 const coreRing=mesh(new THREE.TorusGeometry(14,2,8,32),joint,14,4,27.5);torso.add(coreRing);
 for(const s of [-1,1])torso.add(mesh(new THREE.BoxGeometry(14,10,40),metal,s*40,38,0));
 // head
 const neck=mesh(new THREE.CylinderGeometry(9,12,14,12),joint,0,38,0);g.add(neck);
 const head=new THREE.Group();head.position.y=66;g.add(head);
 head.add(mesh(new THREE.BoxGeometry(60,40,44),shell));
 head.add(mesh(new THREE.BoxGeometry(50,18,2),metal,0,2,22.2));
 const eyeMat=glow(tok("--accent"),1.6),eyes=[];
 for(const s of [-1,1]){const e=mesh(new THREE.BoxGeometry(12,6,1),eyeMat,s*12,3,23.6);e.castShadow=false;head.add(e);eyes.push(e)}
 for(const s of [-1,1]){const ear=mesh(new THREE.CylinderGeometry(7,7,6,16),joint,s*32,2,0);ear.rotation.z=Math.PI/2;head.add(ear)}
 head.add(mesh(new THREE.BoxGeometry(40,3,2),metal,0,-14,22.2));
 head.add(mesh(new THREE.CylinderGeometry(1,1,16,8),joint,0,28,0));
 const tipHolder=new THREE.Group();tipHolder.position.y=38;head.add(tipHolder);
 // arms: shoulder, upper, elbow, forearm, wrist, claw, winch bar with 4 cable ends.
 // `arms` is a count (evenly spread) or a list of angles, one per arm.
 const angles=Array.isArray(arms)?arms:[...Array(arms)].map((_,k)=>(-135+k*(270/(arms-1)))*D2R),armEnds=[];
 for(const a of angles){const side=Math.sin(a)>0?1:-1,front=Math.cos(a)>0,hi=front;
  const S=new THREE.Vector3(side*54,front?24:8,front?12:-12),H=new THREE.Vector3(Math.sin(a)*125,hi?-30:-50,Math.cos(a)*125+20),E=S.clone().lerp(H,.5).add(new THREE.Vector3(side*30,30,0));
  g.add(mesh(new THREE.SphereGeometry(10,16,12),joint,S.x,S.y,S.z));
  g.add(limb(S,E,6.5,shell),mesh(new THREE.SphereGeometry(7.5,16,12),joint,E.x,E.y,E.z),limb(E,H,5.5,shell));
  for(const f of [-1,0,1]){const tip=H.clone().add(new THREE.Vector3(f*5,-9,f==0?6:-2));g.add(limb(H,tip,1.8,metal))}
  const bar=new THREE.Group();bar.position.set(H.x,H.y-16,H.z);bar.rotation.y=Math.atan2(H.x,H.z);g.add(bar);
  bar.add(mesh(new THREE.BoxGeometry(70,5,6),metal),mesh(new THREE.BoxGeometry(6,5,46),metal));
  const mine=[];
  for(const [x,z] of [[-32,0],[32,0],[0,-21],[0,21]]){const sp=mesh(new THREE.CylinderGeometry(4,4,7,14),joint,x,-4,z);bar.add(sp);const o=new THREE.Object3D();o.position.set(x,-8,z);bar.add(o);mine.push(ends.length);ends.push(o)}
  armEnds.push(mine);bars.push(bar)}
 // reactions
 const look=new THREE.Vector3(),tmp=new THREE.Vector3(),q=new THREE.Quaternion(),hq=new THREE.Quaternion();let focus=null,tug=null;
 const R={g,ends,bars,head,armEnds,
  mood(st){const ck={failed:"--danger",exited1:"--danger",waiting:"--info",unhealthy:"--warning",restarting:"--warning",running:"--running"}[st]||"--accent";
   const c=tok(ck);eyeMat.color.copy(c);eyeMat.emissive.copy(c);
   tipHolder.clear();const ind=indicator(st=="running"?"running":"idle",anims);tipHolder.add(ind);
   g.userData.busy=st=="running"},
  focus(obj){focus=obj},
  tug(i){tug={i,t0:null}}};
 anims.push(t=>{
  if(!RM.matches){g.position.y=g.userData.y+6*Math.sin(t*1.1);thr.scale.y=.85+.25*Math.sin(t*17);thr.material.opacity=.25+.12*Math.sin(t*23);
   core.material.emissiveIntensity=g.userData.busy?.9+.6*Math.sin(t*5):.6+.25*Math.sin(t*1.5);
   bars.forEach((b,k)=>{b.rotation.z=.05*Math.sin(t*1.3+k*1.7)})}
  // head: look at the focus, else scan slowly
  head.getWorldPosition(tmp);
  if(focus){focus.getWorldPosition(look)}else{look.set(Math.sin(t*.4)*200,0,260)}
  const m=new THREE.Matrix4().lookAt(look,tmp,new THREE.Vector3(0,1,0));q.setFromRotationMatrix(m);
  g.getWorldQuaternion(hq);hq.invert();q.premultiply(hq);
  const e=new THREE.Euler().setFromQuaternion(q,"YXZ");e.y=Math.max(-1.1,Math.min(1.1,e.y));e.x=Math.max(-.7,Math.min(.25,e.x));e.z=0;
  if(RM.matches){head.rotation.copy(e)}else{head.rotation.y+=(e.y-head.rotation.y)*.06;head.rotation.x+=(e.x-head.rotation.x)*.06}
  // tug: lift the bar holding that cable, then drop it
  if(tug){if(tug.t0===null)tug.t0=t;const u=(t-tug.t0)/1.1,b=bars[Math.floor(tug.i/4)];
   if(u>=1||RM.matches){b.position.y=b.userData.y0??b.position.y;tug=null}else{if(b.userData.y0===undefined)b.userData.y0=b.position.y;b.position.y=b.userData.y0+Math.sin(u*Math.PI)*22}}
 });
 const hd=new THREE.Object3D();hd.position.y=112;g.add(hd);R.head=hd;
 return R}
const TAUT=["running","starting","waiting","succeeded","unhealthy","restarting"];
const PREV={};
function strings(root,pup,targets,anims){const a=new THREE.Vector3(),b=new THREE.Vector3(),m=new THREE.Vector3();root.updateMatrixWorld(true);
 const ends=pup.ends,key=targets.map(t=>t.id).join(",");
 // reactions: who needs attention, eye color, tug on a fresh success
 const pri=["failed","exited1","waiting","unhealthy","restarting"];let focus=null,mood="idle";
 for(const p of pri){const f=targets.find(t=>t.st==p);if(f){focus=f;mood=p;break}}
 if(!focus&&targets.some(t=>["running","starting"].includes(t.st)))mood="running";
 pup.mood(mood);pup.focus(focus?focus.obj:null);
 targets.forEach(t=>{t.end=null});
 // a target with an arm takes the nearest free end of that arm's bar; otherwise (or when that bar is full) the nearest free end of any bar
 const nearest=pool=>{let best=-1,bd=1e9;for(const i of pool){if(targets.some(o=>o.end===i))continue;ends[i].getWorldPosition(a);const d=Math.hypot(a.x-b.x,a.z-b.z);if(d<bd){bd=d;best=i}}return best};
 for(const t of targets){t.obj.getWorldPosition(b);let best=t.arm!==undefined&&pup.armEnds?nearest(pup.armEnds[t.arm]||[]):-1;if(best<0)best=nearest(ends.keys());if(best<0)best=0;t.end=best;
  const prev=PREV[t.id];if(prev&&prev!==t.st&&(t.st=="succeeded"||t.st=="running"&&prev=="restarting"))pup.tug(best);PREV[t.id]=t.st}
 for(const t of targets){const end=ends[t.end],col=tok(STC[t.st]||"--idle"),cut=["failed","cancelled","exited0","exited1"].includes(t.st),slack=!TAUT.includes(t.st)&&!cut,live=["running","unhealthy"].includes(t.st),N=24;
  const mat=std(cut||slack?tok("--line2"):col,{roughness:.35,metalness:.3,emissive:cut||slack?0x000000:col,emissiveIntensity:.9,transparent:cut,opacity:cut?.8:1});
  const pts=[...Array(N)].map(()=>new THREE.Vector3());const curve=new THREE.CatmullRomCurve3(pts);
  const build=()=>new THREE.TubeGeometry(curve,N*2,2.4,6,false);
  const lg=new THREE.BufferGeometry().setFromPoints(pts),gl=new THREE.Line(lg,new THREE.LineBasicMaterial({color:cut||slack?tok("--line2"):col,transparent:true,opacity:cut||slack?.7:1,blending:cut||slack?THREE.NormalBlending:THREE.AdditiveBlending}));gl.frustumCulled=false;root.add(gl);
  const tube=mesh(build(),mat);tube.castShadow=false;tube.frustumCulled=false;root.add(tube);
  const plugA=mesh(new THREE.CylinderGeometry(2.6,2.6,6,10),std(tok("--line2"),{metalness:.6,roughness:.3})),plugB=plugA.clone();root.add(plugA);if(!cut)root.add(plugB);
  const spark=cut&&t.st!="exited0"?mesh(new THREE.SphereGeometry(2.2,8,6),glow(tok("--danger"),2)):null;if(spark)root.add(spark);
  const pk=live?[0,1].map(()=>{const s=mesh(new THREE.SphereGeometry(2.6,10,8),glow(col,1.6));s.castShadow=false;root.add(s);return s}):[];
  let frame=0;
  anims.push(time=>{end.getWorldPosition(a);t.obj.getWorldPosition(b);
   for(let i=0;i<N;i++){const u=i/(N-1);
    if(cut){m.copy(a).lerp(b,u*.42);m.y-=u*u*70;m.x+=Math.sin(u*4+time*1.5)*3*u}
    else{m.copy(a).lerp(b,u);if(slack)m.y-=Math.sin(u*Math.PI)*50}
    pts[i].copy(m)}
   lg.setFromPoints(pts);curve.updateArcLengths();if((frame++&1)===0){const ng=build();tube.geometry.dispose();tube.geometry=ng}
   plugA.position.copy(a);plugB.position.copy(b);plugB.position.y+=2;
   if(spark){spark.position.copy(pts[N-1]);spark.visible=RM.matches||Math.sin(time*31)>-.2;spark.scale.setScalar(.6+Math.random()*.8)}
   pk.forEach((s,k)=>{const u=RM.matches?.5:((time*.45+k*.5)%1);s.position.copy(curve.getPointAt(u))})})}}

function neonFloor(root){const n=tok("--running");
 for(let x=-WR+12;x<WR;x+=24){const h=Math.sqrt(WR*WR-x*x);root.add(loop([new THREE.Vector3(x,.5,-h),new THREE.Vector3(x,.5,h)],n,.18));root.add(loop([new THREE.Vector3(-h,.5,x),new THREE.Vector3(h,.5,x)],n,.18))}}

function Stage(host,labelsEl,cam){
 const r=new THREE.WebGLRenderer({antialias:true,alpha:true});r.setPixelRatio(Math.min(devicePixelRatio,2));r.shadowMap.enabled=true;r.shadowMap.type=THREE.PCFSoftShadowMap;
 r.outputEncoding=THREE.sRGBEncoding;r.domElement.style.cssText="position:absolute;inset:0;width:100%;height:100%";host.prepend(r.domElement);
 const scene=new THREE.Scene(),camera=new THREE.PerspectiveCamera(36,1,10,6000);
 const ctl=new THREE.OrbitControls(camera,r.domElement);ctl.enableDamping=true;ctl.dampingFactor=.08;ctl.minDistance=380;ctl.maxDistance=1900;ctl.minPolarAngle=.2;ctl.maxPolarAngle=1.38;ctl.target.set(0,18,0);
 // move sideways without turning: right-drag, Shift-drag or two fingers slide the view over the floor, kept near the disc
 ctl.enablePan=true;ctl.screenSpacePanning=false;ctl.panSpeed=.9;
 const T0=new THREE.Vector3(0,18,0),PANMAX=360;
 ctl.addEventListener("change",()=>{const t=ctl.target,dx=t.x-T0.x,dz=t.z-T0.z,d=Math.hypot(dx,dz);if(d>PANMAX){const k=(d-PANMAX)/d;t.x-=dx*k;t.z-=dz*k;camera.position.x-=dx*k;camera.position.z-=dz*k}});
 let C={...cam};const reset=()=>{ctl.target.copy(T0);const s=new THREE.Spherical(C.dist,C.polar,C.az);camera.position.setFromSpherical(s).add(ctl.target);ctl.update()};reset();
 const hemi=new THREE.HemisphereLight(0xffffff,0x6b5d4f,.75);scene.add(hemi);
 const pr=new THREE.PointLight(tok("--accent"),0,1100,1.6);pr.position.set(0,420,-20);scene.add(pr);const pn=new THREE.PointLight(tok("--running"),0,700,1.6);pn.position.set(0,60,0);scene.add(pn);
 
 const sun=new THREE.DirectionalLight(0xfff4e6,.9);sun.position.set(-260,520,300);sun.castShadow=true;sun.shadow.mapSize.set(2048,2048);
 Object.assign(sun.shadow.camera,{left:-420,right:420,top:420,bottom:-420,near:50,far:1400});sun.shadow.bias=-.0008;scene.add(sun);
 let world=new THREE.Group(),anims=[],labels=[],pick=[];scene.add(world);
 const st={r,scene,camera,ctl,reset,
  set(build){scene.remove(world);dispose(world);world=new THREE.Group();anims=[];labels=[];pick=[];
   build({root:world,anims,label:(el,obj,dy=0)=>labels.push({el,obj,dy}),pick:(obj,id)=>{obj.traverse(n=>{if(n.isMesh){n.userData.id=id;pick.push(n)}})}});scene.add(world)},
  key(e){
   if(e.shiftKey&&/^Arrow/.test(e.key)){const f=new THREE.Vector3();camera.getWorldDirection(f);f.y=0;f.normalize();const side=new THREE.Vector3().crossVectors(f,camera.up).normalize(),k={ArrowLeft:[side,-40],ArrowRight:[side,40],ArrowUp:[f,40],ArrowDown:[f,-40]}[e.key],d=k[0].clone().multiplyScalar(k[1]);
    ctl.target.add(d);camera.position.add(d);ctl.update();return true}
   const s=new THREE.Spherical().setFromVector3(camera.position.clone().sub(ctl.target));
   const m={ArrowLeft:()=>s.theta-=.12,ArrowRight:()=>s.theta+=.12,ArrowUp:()=>s.phi=Math.max(ctl.minPolarAngle,s.phi-.08),ArrowDown:()=>s.phi=Math.min(ctl.maxPolarAngle,s.phi+.08),"+":()=>s.radius=Math.max(ctl.minDistance,s.radius/1.1),"-":()=>s.radius=Math.min(ctl.maxDistance,s.radius*1.1),"0":()=>{ctl.target.copy(T0);s.set(C.dist,C.polar,C.az)}}[e.key];
   if(!m)return false;m();camera.position.setFromSpherical(s).add(ctl.target);ctl.update();return true},
  onPick:null,pup:false,
  mood(p){st.pup=p;hemi.intensity=p?.38:.75;sun.intensity=p?.5:.9;pr.intensity=p?2.2:0;pn.intensity=p?.9:0},
  frame(p){T0.set(0,p?150:18,0);C=p?{dist:cam.dist*1.42,polar:cam.polar+.1,az:cam.az}:{...cam};reset()}};
 const ro2=new ResizeObserver(()=>{const w=host.clientWidth,h=host.clientHeight;if(!w||!h)return;r.setSize(w,h,false);camera.aspect=w/h;camera.updateProjectionMatrix()});ro2.observe(host);
 const v=new THREE.Vector3();
 r.setAnimationLoop(t=>{if(!host.clientWidth)return;t/=1000;ctl.update();
  world.traverse(n=>{if(n.userData.face){n.rotation.y=Math.atan2(camera.position.x-n.parent.position.x-n.position.x,camera.position.z-n.parent.position.z-n.position.z)}});
  anims.forEach(f=>f(t));
  const w=host.clientWidth,h=host.clientHeight;
  labels.forEach(({el,obj,dy})=>{obj.getWorldPosition(v);v.y+=dy;v.project(camera);const vis=v.z<1;el.style.display=vis?"":"none";
   el.style.transform=`translate(${((v.x+1)/2*w).toFixed(1)}px,${((1-v.y)/2*h).toFixed(1)}px) translate(-50%,-100%)`;el.style.zIndex=String(1000-Math.round(v.z*900))});
  r.render(scene,camera)});
 let down=null;const ray=new THREE.Raycaster(),mp=new THREE.Vector2();
 r.domElement.addEventListener("pointerdown",e=>down=[e.clientX,e.clientY]);
 r.domElement.addEventListener("pointerup",e=>{if(!down||e.button!==0||e.shiftKey||Math.hypot(e.clientX-down[0],e.clientY-down[1])>4)return;const b=r.domElement.getBoundingClientRect();
  mp.set((e.clientX-b.left)/b.width*2-1,-(e.clientY-b.top)/b.height*2+1);ray.setFromCamera(mp,camera);const hit=ray.intersectObjects(pick,false)[0];if(hit&&st.onPick)st.onPick(hit.object.userData.id)});
 r.domElement.addEventListener("dblclick",reset);
 return st}
function tagBtn(cls,id,html,aria,pressed){const b=document.createElement("button");b.className="bot b3";b.dataset[cls]=id;b.setAttribute("aria-pressed",pressed);b.setAttribute("aria-label",aria);b.innerHTML=`<span class="m-tag">${html}</span>`;return b}
let ORCH3=null,SVC3=null;
function draw3d(){
 if(!fig.clientWidth)return;
 ORCH3.set(({root,anims,label,pick})=>{
  arena(root);ringsAndRays(root,SC.rings);bots.innerHTML="";
  const active=W.filter(w=>!w.leader&&["starting","running","waiting"].includes(stateAt(w,T))).length;
  for(let i=0;i<SC.slots;i++){const q=360/SC.slots,a0=i*q+4,a1=i*q+q-4,m=new THREE.Mesh(new THREE.RingGeometry(263,273,48,1,-a1*D2R,(a1-a0)*D2R),new THREE.MeshStandardMaterial({color:i<active?tok("--running"):tok("--line"),emissive:i<active?tok("--running"):0x000000,emissiveIntensity:.35}));
   m.rotation.x=-Math.PI/2;m.position.y=.6;m.receiveShadow=true;root.add(m)}
  const spent=spentAt(T),len=SC.budget?360*spent/SC.budget:0.001;
  const bud=new THREE.Mesh(new THREE.CylinderGeometry(WR-.6,WR-.6,WALL,64,1,true,(90-(-90+len))*D2R,len*D2R),new THREE.MeshBasicMaterial({color:tok("--ink2"),transparent:true,opacity:.35,side:THREE.DoubleSide,depthWrite:false}));bud.position.y=WALL/2;root.add(bud);
  for(let m=0;m<16;m++){const a=-90+m*22.5,[x,y]=pol(WR,a);root.add(mesh(new THREE.BoxGeometry(2,m%4?5:10,2),std(tok("--line2")),x,WALL+(m%4?2.5:5),y));
   if(m%4==0){const [lx,ly]=pol(WR+40,a),o=new THREE.Object3D();o.position.set(lx,0,ly);root.add(o);const s=document.createElement("span");s.className="grp b3";s.textContent=fmt(Math.round(m*SC.span/16)).slice(0,5);bots.appendChild(s);label(s,o,0)}}
  for(const [t,,k] of EV){if(t>T||!show[k])continue;const a=-90+t/SC.span*360,[x,y]=pol(WR,a),col=KINDS[k]=="idle"?tok("--ink3"):tok(`--${KINDS[k]}`);
   const g=k=="denial"?new THREE.OctahedronGeometry(4):k=="question"?new THREE.TorusGeometry(3.5,1.3,8,20):new THREE.SphereGeometry(3,12,10);const m=mesh(g,glow(col,.6),x,WALL+5,y);root.add(m)}
  if(mode=="replay"){const a=-90+T/SC.span*360,sw=new THREE.Mesh(new THREE.CircleGeometry(WR,48,-a*D2R,16*D2R),new THREE.MeshBasicMaterial({color:tok("--running"),transparent:true,opacity:.18,depthWrite:false,side:THREE.DoubleSide}));
   sw.rotation.x=-Math.PI/2;sw.position.y=1;root.add(sw);
   const [ex,ey]=pol(WR,a);const pl=new THREE.Mesh(new THREE.PlaneGeometry(WR,60),new THREE.MeshBasicMaterial({color:tok("--running"),transparent:true,opacity:.14,side:THREE.DoubleSide,depthWrite:false}));
   pl.position.set(ex/2,30,ey/2);pl.rotation.y=-a*D2R;root.add(pl)}
  const H=w=>w.leader?22:14;
  for(const w of W){if(!w.dep||(PUP&&w.dep=="L"))continue;const d=W.find(v=>v.id==w.dep),st=stateAt(w,T),[x0,y0]=pos(d),[x1,y1]=pos(w);
   const cur=new THREE.QuadraticBezierCurve3(new THREE.Vector3(x0,H(d)+2,y0),new THREE.Vector3((x0+x1)/2,(H(d)+H(w))/2+(w.dep=="L"?50:90),(y0+y1)/2),new THREE.Vector3(x1,H(w)+2,y1));
   const colk=w.dep=="L"?"--line2":({running:"--running",starting:"--running",waiting:"--info",succeeded:"--success"})[st]||"--idle";
   if(w.dep=="L"||st=="queued")root.add(loop(cur.getPoints(40),tok(colk),.9,true));
   else root.add(mesh(new THREE.TubeGeometry(cur,48,1.3,8,false),glow(tok(colk),.45)))}
  const tg=[],AA=agentArms(W.filter(v=>!v.leader));let pup=null;
  for(const w of W){const [x,y]=pos(w),st=stateAt(w,T),g=new THREE.Group();g.position.set(x,0,y);root.add(g);
   if(PUP&&w.leader){pup=puppeteer3d(anims,AA.spec);pup.g.position.set(0,300,-70);pup.g.userData.y=300;pup.g.scale.setScalar(1.25);root.add(pup.g);pick(pup.g,w.id);
    const b=tagBtn("id",w.id,`<b>Leader</b><i class="s-${st}"><span class="m-dot s-${st}"></span><span class="m-sw s-${st}">${WORDS[st]}</span><span style="color:var(--ink3)">${esc(w.sub)} · ${w.cost}</span></i>`,`Leader, ${WORDS[st]}`,w.id==sel);bots.appendChild(b);label(b,pup.head,0);continue}
   g.add(hexPed(w.leader?46:34,H(w),w.id==sel));const rb=robot3d(st,w.leader,anims);rb.position.y=H(w);g.add(rb);pick(g,w.id);
   if(PUP){const at=new THREE.Object3D();at.position.y=60;rb.add(at);tg.push({obj:at,st,id:w.id,arm:AA.armOf[w.id]});if(["running","starting"].includes(st)){const ph=x*.01;anims.push(t=>{if(!RM.matches)rb.position.y=H(w)+4+4*Math.sin(t*2.6+ph)})}}
   if(w.id==sel)g.add(beam3d(H(w)));
   const anchor=new THREE.Object3D();anchor.position.y=H(w)+(w.leader?140:112);g.add(anchor);
   const b=tagBtn("id",w.id,`<b>${w.leader?"":w.id+" "}${esc(w.title)}</b><i class="s-${st}"><span class="m-dot s-${st}"></span><span class="m-sw s-${st}">${WORDS[st]}</span><span style="color:var(--ink3)">${tagNote(w)}</span></i>`,`${w.title}, ${WORDS[st]}`,w.id==sel);
   bots.appendChild(b);label(b,anchor,0)}
  if(pup)strings(root,pup,tg,anims);
  $("bud").textContent=budgetText(spent);$("slots").textContent=`${active} of ${SC.slots}`;
 })}
/* The puppeteer's arms. A bar holds 4 cables. `items` ({id,x,y} on the floor) are split in order around the robot into `count` arms,
   so neighbours share an arm, and each arm is aimed at the middle of its items. Returns the arm angles and the arm of each item. */
function armSplit(items,count){const PZ=-70,SEP=50*D2R,ang=(x,y)=>Math.atan2(x,y-PZ);
 const its=items.map(p=>({id:p.id,x:p.x,y:p.y,a:ang(p.x,p.y)})).sort((p,q)=>p.a-q.a),holds=[];
 for(let i=0;i<count;i++){const part=its.slice(Math.round(i*its.length/count),Math.round((i+1)*its.length/count)),x=part.reduce((s,p)=>s+p.x,0)/part.length,y=part.reduce((s,p)=>s+p.y,0)/part.length;
  holds.push({ids:part.map(p=>p.id),a:ang(x,y)})}
 // arms too close are pushed apart around their middle, so neighbours do not cross
 for(let pass=0;pass<6;pass++)for(let i=1;i<holds.length;i++){const d=holds[i].a-holds[i-1].a;if(d<SEP){const s=(SEP-d)/2;holds[i-1].a-=s;holds[i].a+=s}}
 const armOf={};holds.forEach((h,i)=>h.ids.forEach(id=>{armOf[id]=i}));
 return {spec:holds.map(h=>h.a),armOf}}
/* Services: as many arms as the containers need, one per 4 (3 containers: 1 arm; 5: 2; none: no arm). */
function hostArms(cs){return armSplit(cs.map(c=>{const [x,y]=cpos(c);return{id:c.n,x,y}}),Math.ceil(cs.length/4))}
/* The leader: one agent per arm up to 4 agents; then the agents share the 4 arms, and a new arm comes only once
   every arm holds 4 (5 to 16 agents: 4 arms; 17: 5). */
function agentArms(ws){const n=ws.length;return armSplit(ws.map(w=>{const [x,y]=pos(w);return{id:w.id,x,y}}),n<=4?n:Math.max(4,Math.ceil(n/4)))}
function sdraw3d(){
 if(!sfig.isConnected||sview!="map"||!sfig.clientWidth)return;
 SVC3.set(({root,anims,label,pick})=>{
  arena(root);ringsAndRays(root,[120,220]);sbots.innerHTML="";const cs=list(),TY=10;
  const HR=HOSTS[host].res,hg=new THREE.Group();root.add(hg);
  const tg=[];let pup=null;
  if(PUP){const HA=hostArms(cs);pup=puppeteer3d(anims,HA.spec);pup.armOf=HA.armOf;pup.g.position.set(0,300,-70);pup.g.userData.y=300;hg.add(pup.g);pick(pup.g,"__host");}
  else{const plinth=mesh(new THREE.BoxGeometry(60,6,56),std(tok("--ped"),{roughness:.85}),0,3,0);hg.add(plinth);
  const pe=new THREE.LineSegments(new THREE.EdgesGeometry(plinth.geometry),new THREE.LineBasicMaterial({color:ssel=="__host"?tok("--accent"):tok("--line")}));pe.position.y=3;hg.add(pe);
  const rk=rack3d(anims);rk.position.y=6;rk.rotation.y=.35;hg.add(rk);pick(hg,"__host");if(ssel=="__host")hg.add(beam3d(6+96));}
  gauge(root,46,HR.cpu/100);gauge(root,54,HR.mem[0]/HR.mem[1]);gauge(root,62,HR.disk[0]/HR.disk[1]);
  if(!PUP)for(const c of cs){const [x,y]=cpos(c);cable(root,[0,0,0],[x,c.g?TY:8,y],SW[c.st][0]=="starting"?"starting":c.st=="unhealthy"?"unhealthy":SW[c.st][0],anims)}
  const ha=PUP?pup.head:new THREE.Object3D();if(!PUP){ha.position.y=6+96+30;hg.add(ha)}
  const hb=tagBtn("c","__host",`<b>${host} · ${HR.kind}</b><i><span class="m-dot s-running"></span><span class="m-sw s-running">Online</span><span style="color:var(--ink3)">CPU ${HR.cpu}% · ${HR.mem[0]}/${HR.mem[1]} GB · disk ${Math.round(HR.disk[0]/HR.disk[1]*100)}%</span></i>`,`Host ${host}, online`,ssel=="__host");sbots.appendChild(hb);label(hb,ha,0);
  for(const gr of HOSTS[host].groups){if(!cs.some(c=>c.g==gr.id))continue;
   const tray=mesh(new THREE.BoxGeometry(250,TY,210),std(tok("--surf"),{roughness:.8}),gr.x,TY/2,gr.y);root.add(tray);
   const e=new THREE.LineSegments(new THREE.EdgesGeometry(tray.geometry),new THREE.LineBasicMaterial({color:tok("--line2")}));e.position.copy(tray.position);root.add(e);
   const caseG=new THREE.BoxGeometry(250,70,210),cm=new THREE.Mesh(caseG,new THREE.MeshBasicMaterial({color:tok("--grid"),transparent:true,opacity:.1,depthWrite:false,side:THREE.DoubleSide}));cm.position.set(gr.x,TY+35,gr.y);root.add(cm);
   const ce=new THREE.LineSegments(new THREE.EdgesGeometry(caseG),new THREE.LineBasicMaterial({color:tok("--line2"),transparent:true,opacity:.45}));ce.position.copy(cm.position);root.add(ce);
   const a=new THREE.Object3D();a.position.set(gr.x-100,0,gr.y+118);root.add(a);const s=document.createElement("span");s.className="grp b3";s.textContent=`PROJECT ${gr.id} · ${cs.filter(c=>c.g==gr.id).length}${gr.repo?" · repo sales":""}`;sbots.appendChild(s);label(s,a,0)}
  for(const c of cs){const [x,y]=cpos(c),[st,w]=SW[c.st],g=new THREE.Group();g.position.set(x,c.g?TY:0,y);root.add(g);
   if(!c.g){g.add(hexPed(30,8,c.n==ssel));}
   const cr=crate3d(c.st=="restarting"?"starting":st,anims);cr.position.y=c.g?0:8;cr.rotation.y=c.g?0:-.4;g.add(cr);pick(g,c.n);
   if(PUP){const at=new THREE.Object3D();at.position.y=27;cr.add(at);tg.push({obj:at,id:c.n,arm:pup.armOf[c.n],st:c.st=="exited0"||c.st=="exited1"?c.st:c.st=="restarting"?"restarting":c.st=="unhealthy"?"unhealthy":st})}
   if(c.g&&c.n==ssel){const e=new THREE.LineSegments(new THREE.EdgesGeometry(new THREE.BoxGeometry(56,2,30)),new THREE.LineBasicMaterial({color:tok("--accent")}));e.position.y=1;g.add(e)}
   if(c.n==ssel)g.add(beam3d(c.g?0:8));
   const an=new THREE.Object3D();an.position.y=(c.g?0:8)+50;g.add(an);
   const b=tagBtn("c",c.n,`<b>${c.n}</b><i><span class="m-dot s-${st}"></span><span class="m-sw s-${st}">${w}</span></i>`,`${c.n}, ${w}`,c.n==ssel);sbots.appendChild(b);label(b,an,0)}
  if(pup)strings(root,pup,tg,anims);
 })}
if(glOK()){try{
 const STUB={set(){},mood(){},frame(){},reset(){},key(){return false},onPick:null};ORCH3=fig.isConnected?Stage(fig,bots,{dist:1080,polar:.98,az:.5}):STUB;SVC3=sfig.isConnected?Stage(sfig,sbots,{dist:1300,polar:.95,az:.25}):STUB;
 ORCH3.onPick=id=>{sel=id;render()};SVC3.onPick=id=>{ssel=id;srender()};
 draw=draw3d;sdraw=sdraw3d;USE3D=true;fig.classList.add("is3d");sfig.classList.add("is3d");
 const setStyle=p=>{PUP=p;[fig,sfig].forEach(f=>f.classList.toggle("puppet",p));[ORCH3,SVC3].forEach(S=>{S.mood(p);S.frame(p)});document.querySelectorAll("[data-style]").forEach(b=>b.setAttribute("aria-checked",(b.dataset.style=="puppet")==p))};
 document.querySelectorAll("[data-style]").forEach(b=>b.onclick=()=>{setStyle(b.dataset.style=="puppet");render();if(!!sfig.isConnected)srender()});
 setStyleFn=setStyle;setStyle(PUP);
 new MutationObserver(()=>{render();srender()}).observe(document.documentElement,{attributes:true,attributeFilter:["data-theme"]});
 matchMedia("(prefers-color-scheme: dark)").addEventListener("change",()=>{render();if(!!sfig.isConnected)srender()});
}catch(err){console.warn("3D off",err);USE3D=false}}
if(!USE3D){document.querySelectorAll(".sty").forEach(e=>e.hidden=true);const n=document.createElement("div");n.className="small";n.style.cssText="position:absolute;left:16px;top:10px";n.textContent="WebGL is not available here: showing the SVG fallback.";fig.appendChild(n)}


/* ---- View state in the URL ---- */
const HAS_ORCH = SC.W.length > 0, HAS_SVC = sfig.isConnected, HAS_STYLE = !!document.querySelector("[data-style]");
let applying = false, lastKey = null;
function readHash() {
 const p = {};
 location.hash.replace(/^#/, "").split("&").filter(Boolean).forEach(kv => { const i = kv.indexOf("="); p[decodeURIComponent(i < 0 ? kv : kv.slice(0, i))] = i < 0 ? "" : decodeURIComponent(kv.slice(i + 1)); });
 return p;
}
function stateHash() {
 const q = [], add = (k, v) => q.push(k + "=" + encodeURIComponent(v));
 if (HAS_ORCH) {
  if (sel !== DEF.sel) add("w", sel || "none");
  if (sel && itab !== "events") add("tab", itab);
  if (mode === "replay") { add("mode", "replay"); add("t", T); }
  const off = Object.keys(show).filter(k => !show[k]);
  if (off.length) add("off", off.join(","));
 }
 if (HAS_STYLE && !PUP) add("style", "quiet");
 if (HAS_SVC) {
  if (host !== "local") add("host", host);
  if (sview !== "map") add("view", sview);
  if (repoOnly !== DEF.repo) add("repo", repoOnly ? 1 : 0);
  if (ssel !== DEF.ssel) add("c", ssel || "none");
  if (ssel && stab !== "status") add("ctab", stab);
 }
 return q.length ? "#" + q.join("&") : "";
}
const keyOf = h => h.replace(/(^#|&)t=\d+/, "$1");
const curHash = () => (location.hash === "#" ? "" : location.hash);
let written = null;
/* Fragment navigation instead of pushState: it also works from file://, where pushState is refused. */
function commit() {
 syncViewLinks();
 if (applying) return;
 const h = stateHash(), key = keyOf(h);
 if (h === curHash()) { lastKey = key; return; }
 written = h;
 if (key === lastKey) location.replace(h || "#"); else location.hash = h || "#";
 lastKey = key;
}
/* Switching view keeps the selected worker: Board, Activity and Map share it. */
function syncViewLinks() {
 document.querySelectorAll(".views a.view[href]").forEach(a => {
  const base = a.getAttribute("href").split("#")[0];
  if (!/(^|\/)(board|activity|map|manual|manual-map)\.html/.test(base)) return;
  a.setAttribute("href", base + (HAS_ORCH && sel !== null ? "#w=" + sel : HAS_ORCH ? "#w=none" : ""));
 });
}
function setChecked(sel_, attr, val) { document.querySelectorAll(sel_).forEach(b => b.setAttribute("aria-checked", b.dataset[attr] === val)); }
function applyState() {
 const p = readHash();
 if (HAS_ORCH) {
  sel = p.w === undefined ? DEF.sel : (p.w === "none" ? null : p.w);
  if (sel && !SC.W.some(w => w.id === sel)) sel = DEF.sel;
  itab = ["events","raw","files"].includes(p.tab) ? p.tab : "events";
  const replay = p.mode === "replay" && !!document.getElementById("mRep");
  if (!replay && timer) { clearInterval(timer); timer = null; $("play").textContent = "Play"; }
  mode = replay ? "replay" : "live";
  T = replay ? Math.max(0, Math.min(NOW, Math.round(+p.t || 0))) : NOW;
  $("mLive").setAttribute("aria-checked", !replay); $("mRep").setAttribute("aria-checked", replay);
  $("rep").hidden = !replay; $("rep").style.display = replay ? "inline-flex" : "none";
  $("t").value = T; $("tl").textContent = fmt(T);
  const off = (p.off || "").split(",");
  Object.keys(show).forEach(k => { show[k] = !off.includes(k); });
 }
 const pup = p.style !== "quiet";
 if (setStyleFn) setStyleFn(pup); else { PUP = pup; setChecked("[data-style]", "style", pup ? "puppet" : "quiet"); }
 if (HAS_SVC) {
  host = HOSTS[p.host] ? p.host : "local";
  sview = p.view === "list" ? "list" : "map";
  repoOnly = p.repo === undefined ? DEF.repo : p.repo === "1";
  if (repoOnly) host = "local";
  ssel = p.c === undefined ? DEF.ssel : (p.c === "none" ? null : p.c);
  stab = ["status","logs","details"].includes(p.ctab) ? p.ctab : "status";
  setChecked("[data-h]", "h", host); setChecked("[data-v]", "v", sview);
  $("repoOnly").setAttribute("aria-pressed", repoOnly);
 }
}
function renderAll() { if (HAS_ORCH) render(); if (HAS_SVC) srender(); }
function restore() { applying = true; try { applyState(); renderAll(); } finally { applying = false; } written = curHash(); lastKey = keyOf(stateHash()); syncViewLinks(); }
/* Back, Forward and links to another state of this screen; the hash this page just wrote is skipped. */
function onNavigate() { if (curHash() === written) return; restore(); }
const baseRender = render, baseSrender = srender;
render = function () { W = visible(T); baseRender(); syncSel(); commit(); };
srender = function () { baseSrender(); commit(); };
addEventListener("popstate", onNavigate);
addEventListener("hashchange", onNavigate);
/* A robot anywhere else in the app: <span data-robot="waiting" data-size="44" data-leader></span> */
document.querySelectorAll("[data-robot]").forEach(el => { el.setAttribute("aria-hidden", "true"); el.innerHTML = robot(el.dataset.robot, el.hasAttribute("data-leader"), +el.dataset.size || 32); });
$("t").max = NOW;
if (SC.noLeader) document.querySelectorAll(".sty").forEach(e => { e.hidden = true; });
restore();
})();
