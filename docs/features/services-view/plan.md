# Services view - plan

- **Status:** proposal, 2026-12-03. Not started; review before any code.
- **Requirements:** new O32 (proposed below), with O17 for the API, O18 and O20 for remote hosts.
- **Prototype:** `services.html` (the host page, from the Services row in the sidebar) and `services-repo.html` (the Services view inside an orchestration, filtered by its repository) in `docs/concepts/ui-mockups/screens/`, no longer `map.html#services`.
- **Depends on:** `docs/features/map-view/plan.md` for the 3D scene, the camera, the labels, the Puppeteer style and the SVG fallback.

## Goal

Show the containers of each host, local or remote, in the same 3D map as the orchestration, and let the user click one to see its status, logs and details. It answers "is the app my agents are working on actually up, and why not" without leaving Briareu.

## PRD change

Add a requirement:

| ID | Requirement | Priority | Phase |
| --- | --- | --- | --- |
| O32 | Services: see the containers of each host (local or remote) grouped by compose project, with status, health, resources, logs and details, read only; inside an orchestration, the same view filtered by its repository | P2 | 2.5 |

Add to Non-goals: "Managing containers. Briareu shows them; starting, stopping and changing them stays in Docker's own tools (a later Restart and Stop, with confirmation, is an open question)."

Principles stay true: Briareu does not need Docker. Without the Docker or Podman CLI the view says so and nothing else changes.

## Decisions

| Date | Decision |
| --- | --- |
| 2026-12-03 | Two entry points: a Services page per host in the sidebar, and a Services tab inside an orchestration filtered by its repository. |
| 2026-12-03 | Read only in the first version. |
| 2026-12-03 | The host is a server rack in Quiet style and the puppeteer in Puppeteer style. |
| 2026-12-03 | The host's puppeteer has as many arms as its containers need: a bar holds 4 cables, so one arm per 4 containers (3 containers: 1 arm; 5: 2 arms; none: no arm), with no idle arm. Containers are split in order around the robot and each arm aims at the middle of its containers. |
| 2026-12-03 | The same sideways move as the Map (right-drag, Shift-drag, two fingers, Shift and the arrow keys). |

## Layout

- **Sidebar:** a Services row (with the number of hosts) under Home.
- **Page header:** "Services" (or "Services of the sales repo" when filtered), the engine detected ("Docker 27.3 detected"), a mono line with the host and the docker context, and counts (containers, running, unhealthy, restarting).
- **Toolbar:** host (local, and each remote host from O18), Map or List, the style switch (Puppeteer or Quiet, shared with Map), "Only this repository", and the note "Read only, from the docker CLI on this host".
- **Body:** the map or the list, and the panel on the right (the inspector's width and docking rules).

## Map

| Element | What it shows |
| --- | --- |
| Host | In the middle. Quiet: a rack of 7 servers with blinking LEDs behind a glass door, on a plinth. Puppeteer: the robot puppeteer of the map plan, holding every container by a cable, with one arm per 4 containers (3 containers: 1 arm; 5: 2 arms; none: no arm), containers split in order around it and each arm aimed at the middle of its containers; its head turns to the container that needs attention (exited with an error, unhealthy, restarting) and its eyes take that state's color. Its label: host and kind, Online, CPU, memory and disk use. Clicking it opens the host panel. The page opens with the host selected. |
| Resource rings | Three rings on the floor around the host: CPU, memory, disk, from the inside out; the filled arc is the use, in the warning color above 80%. |
| Compose project | A tray with a glass case around its containers, labelled "PROJECT sales · 3 · repo sales" when it is the repository of an orchestration. |
| Container | A shipping container with corrugated sides, a status band and a status lamp whose shape is the state's `Dot` shape. Containers outside a project stand on their own pedestal. |
| Link to the host | Quiet: a cable on the floor from the rack to each container; light pulses run along the cables of containers that are up, stopped ones are dimmed. Puppeteer: a cable from the puppeteer, taut and lit with data pulses when up, slack when created, cut when exited (sparking when the exit code is not 0). |
| Labels | Name, then state dot and words; buttons that open the panel. |

## Container states

| Docker state | Dot and words | Color |
| --- | --- | --- |
| running, healthy or no health check | solid dot with a halo, "Running · healthy" | running |
| running, unhealthy | solid dot, "Running · unhealthy" | warning |
| restarting | ring with a gap, "Restarting" | running |
| exited (0) | square, "Exited (0)" | idle |
| exited (non zero) | diamond, "Exited (1)" | danger |
| paused | two bars, "Paused" | warning |
| created | thin ring, "Created" | idle |

## List

Name, project, state, CPU, memory, ports, uptime; rows select the container. It is the complete view for keyboard and screen readers.

## Panels

- **Container:** header with name, image and host; tabs Status, Logs, Details.
  - Status: state, health check and its last result, uptime, restarts, ports, CPU over the last 2 minutes, memory against the limit.
  - Logs: the stream with Follow, "stderr only" and Copy; stderr lines in danger words, warnings in warning words; collapsed long lines open in the wide dialog (Lists and logs rules).
  - Details: image, compose project and service, networks, mounts, environment variables counted with values hidden.
- **Host:** kind, system, engine, uptime, address, container count, CPU over the last 2 minutes against the cores, memory and disk bars.

## Data

- The core service reads the host's own CLI, never the Docker socket directly, so permissions are the user's:
  - `docker version --format json` (detect the engine; Podman through `podman`).
  - `docker ps --all --format json` (list, every 5 s while the view is open).
  - `docker inspect <ids>` (details, health, compose labels `com.docker.compose.project` and `.working_dir`).
  - `docker stats --no-stream --format json` (CPU and memory, every 5 s while visible).
  - `docker logs --follow --tail 200 --timestamps <id>` (only while the Logs tab is open).
  - Host resources from the OS (CPU, memory, disk of the data volume).
- Remote hosts run the same commands through the core service on that host (O18), so nothing new travels over SSH.
- The link to an orchestration: a compose project whose working directory is the orchestration's repository.
- Environment values never leave the core service; only the count is sent.

## API (O17 style)

- Commands: `services.hosts()`, `services.list(host)`, `services.inspect(host, id)`, `services.hostInfo(host)`.
- Streams: `services.changes(host)` (list and stats deltas), `services.logs(host, id, {tail, follow})`.
- Nothing is stored in the event log of an orchestration; services are host state, not orchestration events.

## States of the view

| Case | What the user sees |
| --- | --- |
| No Docker or Podman | Empty state: "No container engine found on this host", one sentence, no action. |
| Permission denied on the socket | Error callout with the CLI's message in mono and the usual fix as text. |
| Remote host unreachable | The connection banner of O18; the last list greyed with its time. |
| No containers | Empty state with the host still drawn. |

## Accessibility and motion

Same rules as the map plan: labels are buttons, keyboard orbit and reset, the sideways move (right-drag, Shift-drag, two fingers, Shift and the arrow keys; it stays near the disc, and double-click, Reset view and 0 recentre), the list as the full view, reduced motion stops the LEDs, pulses and strings.

## Technical design

- Components in `src/components/services/`: `ServicesPage.tsx`, `ServicesToolbar.tsx`, `ServicesList.tsx`, `ContainerPanel.tsx`, `HostPanel.tsx`, `Container3D.tsx`, `ComposeCase.tsx`, `HostRack.tsx`, `Cables.tsx`, `ResourceRings.tsx`; the scene, labels, camera, puppeteer, strings and fallback come from `src/components/map/`.
- Core: a `services` module in the Rust core with one runner per host, started when a client subscribes and stopped when the last one leaves.

## Steps

1. Core: detect the engine, list and inspect, with tests on recorded CLI output.
2. List view and container panel (Status and Details), sidebar entry and per-host page.
3. Logs tab with Follow.
4. 3D map in Quiet style (host rack, rings, cables, trays, containers) and the host panel.
5. Puppeteer style for the host.
6. The filtered tab inside an orchestration.
7. Remote hosts, with phase 2.5.

## Acceptance

- With Docker installed, the page lists every container of the host with the same state as `docker ps`, within 5 s of a change.
- Without Docker, Briareu works and the page says so.
- Logs follow a running container with no more than 1 s of delay.
- Environment values never appear in the UI or in the API.
- Keyboard alone can reach every container and open every tab.

## Open questions

- Restart and Stop later, behind a confirmation dialog?
- Should a worker be able to read container logs through a Briareu tool (for example to check that the app it changed starts)?
- Kubernetes or only Docker and Podman?
