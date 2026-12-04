# Map view - plan

- **Status:** proposal, 2026-12-03. Not started; review before any code.
- **Requirements:** O7 (live graph), with O4, O5, O16, O17 for the data, O3 and O10 for the limits, O11 and O14 for replay.
- **Prototype:** `map.html` (and `plan-map.html`, `replan-map.html`, `summary-map.html`, `completed-map.html`, `manual-map.html`) in `docs/concepts/ui-mockups/screens/`, rebuilt from the claude.ai artifact "Briareu: Mapa com robôs" (version of 2026-12-03) on the prototype's shared styles; the event dock is also on `board.html` and `activity.html`.
- **Shared with:** `docs/features/services-view/plan.md` reuses the 3D scene, the camera, the labels and the Puppeteer style defined here.

## Goal

A fourth view of an orchestration, next to Graph, Board and Activity, that shows the run as a 3D map: the leader above the middle, each worker as a robot on a pedestal, rings by dependency depth, the limits as a wall around the disc, and every event on the edge. It comes from a reference video of a 3D server radar and from a puppet master image; it answers "who is doing what, who is stuck, how close are we to the limits" at a glance.

## Scope

In:

- The Map view tab in a leader orchestration and in a manual one.
- The map in the plan review and the replan review, as a List or Map choice (robots asleep on their rings; the replan marks "brief changed" and "added").
- The map in the final summary (Summary or Map) and in Completed (Overview or Map, a still map with Replay).
- The map in the manual orchestration (Board or Map): no leader, so no puppeteer and no style switch; workers on one ring; the slots are the parallel limit.
- Robots with one pose per worker state.
- Two styles: Puppeteer (default) and Quiet, with a switch.
- The event dock with the kind filter, under Graph, Board, Activity and Map.
- Budget and concurrency on the map, header metric tiles.
- Replay with the sweep as the time cursor (phase 3).
- An SVG fallback when WebGL is not available.

Out:

- Replacing the Graph view (decide after use).
- Editing the plan from the map (the plan review stays the place for that).
- Groups by provider or by host on the map (later, with phase 2b and 2.5).

## Decisions

| Date | Decision |
| --- | --- |
| 2026-12-03 | The map takes the structure of the video (tilted disc, rings, two-line mono labels, wall, legend, event table, orbit camera). |
| 2026-12-03 | Real 3D with three.js through react-three-fiber, bundled locally (the CSP blocks CDNs). The SVG drawing stays as the fallback. |
| 2026-12-03 | Each agent is an original robot; its pose and antenna say its state. |
| 2026-12-03 | The robots' typing and question bubble loop, an exception to Motion, approved. |
| 2026-12-03 | Puppeteer is the default style: the leader holds each robot by a line. Quiet stays as the alternative. |
| 2026-12-03 | The puppeteer is a robot of the same family as the workers, with cables instead of strings, and it reacts to the state of the run. |
| 2026-12-03 | The puppeteer's arms follow the agents it holds: one agent per arm up to 4 agents (with fewer than 4 agents, one arm each, so no arm is idle); from 5 to 16 agents they share the 4 arms; a new arm comes only once every arm holds 4 (17 agents: 5 arms). Agents are split in order around the robot, so neighbours share an arm, and each arm aims at the middle of its agents. |
| 2026-12-03 | Moving the view sideways without turning it: right-drag, Shift-drag, two fingers, or Shift and the arrow keys; the view stays near the disc; double-click, Reset view and 0 bring it back to the centre. |
| 2026-12-03 | The map also appears as a List or Map choice in the plan review and the replan review (robots asleep on their rings; the replan marks "brief changed" and "added"), as Summary or Map in the final summary and Overview or Map in Completed (still map with Replay), and as Board or Map in the manual orchestration (no leader, so no puppeteer and no style switch; workers on one ring; the slots are the parallel limit). |
| 2026-12-03 | The selected worker, the panel tab, Live or Replay with its time, the dock filter and the style are part of the view state: switching between Board, Activity and Map keeps the selected worker, and Back returns to the previous state. |

## Layout

- Header, inbox and view tabs as in `running.html`; the tabs become Graph, Board, Activity, Map, Services (Services is the filtered services view, see the services plan).
- Toolbar over the map: Live or Replay, the replay slider and Play, the style switch (Puppeteer or Quiet), Reset view.
- The map fills the rest; the worker inspector docks on the right as today (440px from `bp.docked`, overlaying below it).
- A small legend on the map: budget spent of the limit, concurrency slots used.
- The event dock under the map, about 190px high.

## Scene

| Element | What it shows |
| --- | --- |
| Disc | A thick disc with a grid; rings at dependency depth 1, 2, 3 (workers with no dependency on ring 1). Angle follows the plan order. |
| Leader | Quiet: a larger robot with a headset and a clipboard on the middle pedestal. Puppeteer: the puppeteer (below). |
| Workers | A robot on a hexagonal pedestal per subtask attempt; the selected one has an accent outline and a vertical light beam. |
| Dependencies | Arcs in the air from a dependency to its dependent, in the dependent's state color; dashed while queued. Leader edges are dashed lines in Quiet and strings in Puppeteer. |
| Wall | A translucent hexagonal wall around the disc. The arc of the budget spent is brighter. |
| Concurrency | A ring on the floor split into one segment per slot; used slots in the running color. |
| Clock | Ticks on top of the wall; the wall is the orchestration's clock and each event is a mark on it, shaped and colored by kind. |
| Labels | HTML labels above each robot: id and title, then the state dot and words and the cost. They are buttons; they open the inspector. |

## Robots

The robot is an original design: a rounded head with a dark visor, eyes in the state color, an antenna whose tip repeats the shape of the state `Dot`, a small body, two arms that always come out of the sides of the body (never from the front), a terminal in front. The provider does not change the robot; it shows in the label and the inspector.

| State | Pose | Antenna tip | Moves |
| --- | --- | --- | --- |
| queued | eyes closed, dimmed | thin ring | no |
| starting | eyes opening | ring with a gap | the gap turns |
| running | typing, terminal lines blink | solid dot with a halo | arms and halo |
| waiting | right hand raised, a "?" bubble | thick ring | the bubble floats |
| succeeded | smiling eyes, arms down | solid dot | no |
| failed | X eyes | diamond | no |
| cancelled | powered off, dimmed | square | no |
| interrupted | pause-bar eyes | two bars | no |
| leader | headset and clipboard; idle, running or dormant | ring, dot or dashed ring | only when running |

Robots turn to face the camera. Color appears only in the eyes, the terminal lines and the antenna, always with the state words in the label.

## Puppeteer style

| Part | How it is |
| --- | --- |
| Puppeteer | A large robot of the same family as the workers: a head with a wide visor and two eye bars, an antenna whose tip is the leader's state, a chassis with a glowing core, a hover skirt with a thruster, jointed arms with three-finger claws, all attached at the sides of the chassis (shoulders on both sides, the front arm higher than the back one, so no arm crosses the chest), each holding a metal control cross whose bar has four cable spools (a nod to Briareu's hundred hands). The number of arms follows the agents it holds: one agent per arm up to 4 agents (with fewer than 4 agents, one arm each, so no arm is idle); from 5 to 16 agents they share the 4 arms; a new arm comes only once every arm holds 4 (17 agents: 5 arms). It hovers above the middle of the disc. Clicking it opens the leader. |
| Cables | One per worker, from a free spool on its arm's bar to a plug on the robot's head; agents are split in order around the robot, so neighbours share an arm, and each arm aims at the middle of its agents; data pulses run along the cables of running workers. |
| Taut, colored | Active: running, starting, waiting, succeeded. Color of the state. |
| Slack | Queued. |
| Cut, hanging | Failed or cancelled; the cut end sparks in the danger color. |
| Head | Turns toward the worker that needs attention, in this order: failed, waiting; otherwise it scans slowly. |
| Eyes | Danger when a worker failed, info when one waits, running when work is going on, accent when idle. The chest core pulses faster while workers run. |
| Tug | When a worker turns succeeded, the puppeteer lifts the cross that holds its cable and drops it (seen live and in Replay). |
| Robots | Running robots bob up and down like puppets; they stay on their pedestals. |
| Scene | Plain dark background with a soft radial gradient (no animated background), a neon grid floor in the running color, a glowing hexagonal wall, red light from above, blue light on the floor. |
| Switch | Puppeteer or Quiet, next to Reset view; it applies to Map and Services and is kept in `localStorage` like the appearance. |

The Puppeteer scene is always dark, in light and dark mode, because the mood depends on it; labels, the inspector and the rest of the app follow the normal theme.

Reduced motion keeps the head pointed at the worker that needs attention and the eye color, and stops the hover, the pulses, the sparks and the tug.

## Event dock

- One table for all workers, newest first: time, worker, kind, detail. Commands, tools and files in mono.
- Kind filter chips with counts: plan, state, file, command, tool, message, denial, question; each toggles.
- Virtualized, follows the tail, "Jump to latest" when scrolled up (Lists and logs rules).
- Clicking a row selects the worker on the map and opens the inspector. The same filter applies to the marks on the wall.

## Replay

- Live or Replay. Replay shows a slider over the orchestration's time and Play.
- The sweep (a translucent wedge from the middle to the wall) is the time cursor; robots, strings, the wall and the dock show the state at that time, from the same event stream read from a sequence number (O17).
- The same cursor drives the Gantt timeline of O11 when it exists.
- Acceptance from the PRD: a finished orchestration replays to the same board, graph and totals as live.

## Interaction and accessibility

- Mouse: drag to orbit and tilt, wheel to zoom, right-drag or Shift-drag to move the view sideways without turning it (two fingers on a trackpad), double-click to reset, click a robot or a label to select.
- Keyboard: the map is one tab stop; arrows orbit and tilt, Shift and the arrows move the view sideways, plus and minus zoom, 0 resets. Every label is a button in plan order (s1, s2, ...); Enter opens the inspector and Escape returns focus. Reset view is a button, so no action needs a shortcut.
- The sideways move keeps the view near the disc; double-click, Reset view and 0 bring it back to the centre.
- The Board stays the complete view for screen readers; the map region has a text summary ("4 subtasks: 1 succeeded, 1 running, 1 waiting, 1 queued").
- `prefers-reduced-motion`: no typing, no bobbing, no sway, no halo pulse; the shapes still differ.
- Live data does not animate positions: a state change swaps the pose at once.

## Technical design

- **Libraries:** `three`, `@react-three/fiber`, `@react-three/drei` (OrbitControls, Html labels), bundled by Vite; no CDN.
- **Components** (`src/components/map/`): `MapView.tsx` (view, toolbar, dock), `Scene.tsx` (canvas, camera, lights, shadows), `layout.ts` (pure: plan and states to positions, tested alone), `Arena.tsx` (disc, rings, wall, clock), `Robot3D.tsx`, `Pedestal.tsx`, `DependencyArc.tsx`, `LimitWall.tsx`, `ConcurrencyRing.tsx`, `EventMarks.tsx`, `Puppeteer.tsx` (with `usePuppeteerReactions.ts`: focus, eye color, tug on state change), `Cables.tsx`, `StyleSwitch.tsx`, `MapLabel.tsx`, `FallbackSvg.tsx`, `useMapCamera.ts`. Event dock in `src/components/events/` (`EventStreamDock.tsx`, `EventKindFilter.tsx`).
- **Data:** only the core API and event stream (O17), like the other views. The layout recomputes when the plan changes; an event changes one robot's state.
- **Performance:** at least 8 workers without lag and under 300 ms from event to screen (PRD). Rebuild only what changed; share geometries and materials; shadows from one directional light; the render loop pauses when the view is hidden.
- **Fallback:** if WebGL cannot start, `FallbackSvg` draws the same map in 2.5D SVG (the first prototype), with a one-line notice.
- **WebView risk:** WebGL in WebKitGTK depends on the GPU and driver. Check in the real app on Linux, macOS and Windows at 1440 by 900 and 960 by 600, in both themes, as the design system requires.

## Design system changes

- Tokens: `--color-map-plane`, `--color-map-grid`, `--color-map-pedestal`, `--color-map-robot`, `--color-map-wood`, each with four values and checked by `npm run check:tokens`.
- Motion: add the robot loops (typing, bubble, bobbing) and the Puppeteer scene motion to the list of allowed loops, all stopped by reduced motion.
- A "scene theme" section: the Puppeteer scene keeps fixed dark colors in every mode, and only inside the map canvas.

## Steps

1. Event dock and kind filter under Graph, Board and Activity (no dependency on the map).
2. `layout.ts` with tests, and the SVG fallback map with selection and inspector.
3. The 3D scene in Quiet style: arena, robots, arcs, labels, camera, keyboard.
4. Puppeteer style and the switch.
5. Limits on the map (budget wall, slots) and header metric tiles, with O10 (phase 3).
6. Replay with the sweep, with O14 and O11 (phase 3).

Each step ships on its own and is checked in the real WebView.

## Acceptance

- The Map tab shows every subtask of a running orchestration with the right state within 300 ms of its event.
- 8 workers run without dropped frames on the reference machine.
- Every state reads without color (pose, antenna shape, words).
- Keyboard alone can select any worker, open and close the inspector and reset the view.
- With WebGL off, the SVG fallback shows the same information.
- Reduced motion stops every loop.

## Open questions

- Does Map replace Graph once mature, or stay a fourth tab?
- Is the source video from your own app? If so, reuse its projection code.
