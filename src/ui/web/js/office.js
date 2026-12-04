// Denah kantor di halaman run: model meja, rute kabel, animasi serah terima.
const OFFICE_SPECIALISTS = ["backend", "mobile", "web"];
const WRITING_DESKS = ["implementer", ...OFFICE_SPECIALISTS];
const OFFICE_ROOMS = [
  { id: "brief", label: "Ruang rapat", kinds: ["product"] },
  { id: "studio", label: "Studio rencana", kinds: ["architect", "designer", "critic"] },
  { id: "build", label: "Bengkel kode", kinds: [...WRITING_DESKS, "fixer"] },
  { id: "check", label: "Lab validasi", kinds: ["qa", "@verify", "tech_lead", "reviewer", "auditor", "@audit", "security"] },
];
const ROOM_OF = new Map(OFFICE_ROOMS.flatMap(room => room.kinds.map(kind => [kind, room.id])));
const OFFICE_ROUTES = [
  ["architect", "designer", ...WRITING_DESKS],
  ["designer", "web", "mobile", "implementer", "tech_lead", "reviewer"],
  ["backend", "web", "mobile", "qa", "auditor", "security", "@audit"],
  ["web", "qa"], ["mobile", "qa"], ["implementer", "qa"],
  ["product", "critic"], ["qa", "@verify"], ["@verify", "tech_lead", "reviewer"],
  ["tech_lead", "@audit"], ["reviewer", "@audit"], ["@audit", "auditor", "security", "fixer"],
];
const DESK_STATES = { idle: "Belum dipanggil", working: "Sedang bekerja", done: "Hasil tersedia", waiting: "Menunggu", stopped: "Berhenti", fail: "Gagal", outside: "Di luar run ini" };
const runOffice = { id: null, selected: null, model: null, nodes: new Map(), rooms: new Map(), packets: [], timer: null, wireKey: "" };
const edgeKey = (a, b) => JSON.stringify([a, b].sort());
function officeName(role, roles) {
  if (Object.hasOwn(OFFICE_SERVICES, role)) return OFFICE_SERVICES[role];
  const label = roleName(role, roles?.[role]);
  return label === "Web" && kindOf({ roles }, role) === "web" ? "Frontend" : label;
}

function officeModel(s, events, artifacts, busy, available = []) {
  const roles = s.roles || {};
  const active = s.status === "running" && busy;
  const state = active ? s : { ...s, status: "stopped" };
  const leader = s.team_pm || Object.keys(roles).find(role => kindOf(s, role) === "product");
  const nodes = Object.keys(roles).sort((a, b) => Number(b === leader) - Number(a === leader)).map(id => {
    const live = roleState(id, events, state);
    const status = { running: "working", wait: "waiting" }[live.state] || live.state;
    return { id, label: officeName(id, roles), kind: kindOf(s, id), leader: id === leader, status,
      model: live.agent ? who(live) : "" };
  });
  const addService = (id, working, file) => nodes.push({ id, label: OFFICE_SERVICES[id], kind: id,
    status: working ? "working" : artifacts[file] ? "done" : "idle", model: "" });
  const lastVerify = events.findLast(e => e.kind === "verify_start" || e.kind === "verify_end");
  if (["run", "review", "audit"].includes(s.mode)) addService("@verify", active &&
    (s.stage === "verify" || lastVerify?.kind === "verify_start"), "verify.log");
  if (["run", "audit"].includes(s.mode)) addService("@audit", active && s.stage === "audit" &&
    (!s.now?.title || s.now.title.startsWith("Audit otomatis")), "audit.json");
  for (const node of nodes) node.room = ROOM_OF.get(node.kind) || "check";

  const byId = new Map(nodes.map(n => [n.id, n]));
  const routes = new Map();
  const addRoute = (from, to) => {
    if (from !== to) routes.set(edgeKey(from, to), [from, to]);
  };
  for (const [i, a] of nodes.entries()) {
    for (const b of nodes.slice(i + 1)) {
      if (a.leader || b.leader || OFFICE_ROUTES.some(([kind, ...peers]) =>
        (a.kind === kind && peers.includes(b.kind)) || (b.kind === kind && peers.includes(a.kind)))) addRoute(a.id, b.id);
    }
  }
  const resolve = name => {
    const role = (name || "").split(" (", 1)[0];
    return byId.has(role) ? role : role === "audit" && byId.has("@audit") ? "@audit" : "";
  };
  const transfers = [];
  for (const e of events) {
    if (e.kind !== "handoff" && e.kind !== "team_message") continue;
    const from = resolve(e.frm), to = resolve(e.to);
    if (!from || !to || from === to) continue;
    transfers.push({ from, to, ts: e.ts, file: e.file, text: TEAM_ACTION[e.action] || (e.note === "revisi" ? "minta revisi" : "menyerahkan hasil"),
      key: JSON.stringify([e.ts, from, to, e.action, e.file, e.note]) });
    addRoute(from, to);
  }
  const originalKinds = new Set(Object.keys(roles).map(role => kindOf(s, role)));
  for (const role of available) {
    if (byId.has(role.name) || originalKinds.has(role.kind) || !OFFICE_SPECIALISTS.includes(role.kind)) continue;
    const node = { id: role.name, label: officeName(role.name, {[role.name]: role}), kind: role.kind,
      room: "build", status: "outside", model: "" };
    nodes.push(node);
    byId.set(node.id, node);
  }
  return { nodes, byId, routes, transfers };
}

function officeRoute(a, b, sourceRoom, targetRoom, floor) {
  const x = a.left + a.width / 2 - floor.left, X = b.left + b.width / 2 - floor.left;
  const y = a.top - floor.top - 2, Y = b.top - floor.top - 2;
  const exit = y - 6, entry = Y - 6;
  const right = sourceRoom.right - floor.left, endRight = targetRoom.right - floor.left;
  const inside = right - 8, endInside = endRight - 8;
  if (sourceRoom === targetRoom) {
    return Math.abs(y - Y) < 4 ? [[x, y], [x, exit], [X, exit], [X, Y]]
      : [[x, y], [x, exit], [inside, exit], [inside, entry], [X, entry], [X, Y]];
  }
  const door = sourceRoom.top - floor.top + 24, endDoor = targetRoom.top - floor.top + 24;
  const hall = right + 9, endHall = endRight + 9;
  const crossing = Math.abs(hall - endHall) < 1 ? [] : [[hall, 9], [endHall, 9]];
  return [[x, y], [x, exit], [inside, exit], [inside, door], [hall, door],
    ...crossing, [endHall, endDoor], [endInside, endDoor], [endInside, entry], [X, entry], [X, Y]];
}

function deskSignal(points) {
  const [x, y] = points[0], [X, Y] = points.at(-1);
  const parts = [`M ${x} ${y}`];
  for (const [index, [endX, endY]] of points.slice(1).entries()) {
    const [startX, startY] = points[index];
    const length = Math.hypot(endX - startX, endY - startY);
    if (!length) continue;
    const u = (endX - startX) / length, v = (endY - startY) / length;
    const samples = Math.ceil(length / 4);
    for (let i = 1; i <= samples; i++) {
      const distance = i * length / samples;
      const wave = Math.sin(distance * Math.PI / 10) * Math.min(3, distance, length - distance);
      parts.push(`L ${(startX + u * distance - v * wave).toFixed(1)} ${(startY + v * distance + u * wave).toFixed(1)}`);
    }
  }
  const tail = Y - 7;
  return { path: parts.join(" "), head: `${X},${Y} ${X - 3},${tail} ${X + 3},${tail}` };
}

function drawRunWires() {
  const {model, nodes, rooms, selected, packets} = runOffice;
  if (!model || !nodes.size || $("run-office").hidden) return;
  const floor = $("run-floor").getBoundingClientRect();
  if (!floor.width || !floor.height) return;
  const rects = new Map([...nodes].map(([id, button]) => [id, button.getBoundingClientRect()]));
  const roomRects = new Map([...rooms].map(([id, section]) => [id, section.getBoundingClientRect()]));
  const route = (from, to) => officeRoute(rects.get(from), rects.get(to),
    roomRects.get(model.byId.get(from).room), roomRects.get(model.byId.get(to).room), floor);
  const svg = $("run-wires");
  const shape = (tag, attrs) => {
    const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, value);
    return el;
  };
  const last = model.transfers.at(-1);
  const key = JSON.stringify([floor.width, floor.height, selected, last?.key, packets.map(p => p.key),
    [...rects, ...roomRects].map(([id, r]) => [id, r.left - floor.left, r.top - floor.top, r.width, r.height]), [...model.routes.keys()]]);
  if (key === runOffice.wireKey) return;
  runOffice.wireKey = key;
  svg.setAttribute("viewBox", `0 0 ${floor.width} ${floor.height}`);
  const base = shape("g", {class: "desk-network"});
  const wires = [base];
  const ports = new Map();
  for (const [from, to] of model.routes.values()) {
    const points = route(from, to);
    const path = points.map(([x, y], i) => `${i ? "L" : "M"} ${x} ${y}`).join(" ");
    if (selected === from || selected === to) wires.push(shape("path", {d: path, class: "desk-near"}));
    else base.append(shape("path", {d: path}));
    ports.set(from, points[0]);
    ports.set(to, points.at(-1));
  }
  for (const [id, [cx, cy]] of ports) {
    const port = shape("circle", {cx, cy, r: id === selected ? 3.4 : 2.2, class: "desk-port"});
    if (id === selected) wires.push(port);
    else base.append(port);
  }
  for (const edge of new Map([...(last ? [last] : []), ...packets].map(e => [edgeKey(e.from, e.to), e])).values()) {
    const {path, head} = deskSignal(route(edge.from, edge.to));
    wires.push(shape("path", {d: path, class: "desk-wave"}));
    if (packets.includes(edge)) wires.push(shape("path", {d: path, class: "desk-packet", pathLength: 1}));
    wires.push(shape("polygon", {points: head}));
  }
  svg.replaceChildren(...wires);
}

function roomReadout() {
  const {model, selected, nodes} = runOffice;
  for (const [id, button] of nodes) button.setAttribute("aria-pressed", String(id === selected));
  const person = model.byId.get(selected);
  const peers = person ? [...model.routes.values()].filter(pair => pair.includes(selected))
    .map(pair => model.byId.get(pair.find(id => id !== selected)).label) : [];
  const last = model.transfers.at(-1);
  const title = last ? `${model.byId.get(last.from).label} → ${model.byId.get(last.to).label} · ${last.text}` : "";
  const detail = person ? [h("b", {}, person.label), ` · ${DESK_STATES[person.status]}`,
    peers.length ? ` · Terhubung ke ${peers.join(", ")}` : ""] : null;
  const box = $("run-room-status");
  const sig = JSON.stringify([title, last?.file, person?.label, person?.status, peers]);
  if (sig !== box.dataset.sig) {
    box.dataset.sig = sig;
    box.replaceChildren(h("p", {}, title ? ["Serah terima terakhir ", h("b", {}, title),
      last.file ? h("button", {type: "button", class: "link-btn room-source", onclick: () => openFile(last.file)}, "Buka catatan") : null]
      : "Serah terima antar meja akan muncul di sini."), ...(detail ? [h("p", {class: "muted"}, detail)] : []));
  }
  requestAnimationFrame(drawRunWires);
}

function renderRunOffice(s, events, artifacts, busy, available = []) {
  const office = $("run-office");
  office.hidden = !Object.keys(s.roles || {}).length;
  $("office-box").hidden = office.hidden;
  if (office.hidden) return;
  const model = officeModel(s, events, artifacts, busy, available);
  const newRun = runOffice.id !== s.id;
  const oldTransfers = new Set(newRun ? [] : runOffice.model.transfers.map(e => e.key));
  if (newRun) {
    Object.assign(runOffice, {id: s.id, selected: null, nodes: new Map(), rooms: new Map(), packets: [], wireKey: ""});
    clearTimeout(runOffice.timer);
  }
  const packets = model.transfers.filter(e => !oldTransfers.has(e.key) && Math.abs(Date.now() - parseTs(e.ts)) < 7000).slice(-5);
  if (packets.length) {
    runOffice.packets = packets;
    clearTimeout(runOffice.timer);
    runOffice.timer = setTimeout(() => { runOffice.packets = []; drawRunWires(); }, 4200);
  }
  runOffice.model = model;
  if (newRun || model.nodes.some(n => !runOffice.nodes.has(n.id)) || model.nodes.length !== runOffice.nodes.size) {
    runOffice.nodes.clear();
    runOffice.rooms.clear();
    const makeDesk = n => {
      const button = h("button", {type: "button", class: "desk-button", "aria-pressed": "false", "aria-controls": "run-room-status",
        onclick: () => { runOffice.selected = runOffice.selected === n.id ? null : n.id; roomReadout(); }},
        deskScene(n.leader, n.kind), h("span", {class: "desk-name"}, n.label),
        h("span", {class: "desk-status"}), h("span", {class: "desk-model"}));
      runOffice.nodes.set(n.id, button);
      return h("li", {}, button);
    };
    const layout = OFFICE_ROOMS.flatMap(room => {
      const members = model.nodes.filter(n => n.room === room.id)
        .sort((a, b) => room.kinds.indexOf(a.kind) - room.kinds.indexOf(b.kind));
      if (!members.length) return [];
      const heading = `room-heading-${room.id}`;
      const section = h("section", {class: `office-room room-${room.id}`, "aria-labelledby": heading},
        h("h3", {class: "room-heading", id: heading}, room.label),
        h("div", {class: "room-body"}, h("ul", {class: "desks"}, members.map(makeDesk)),
          room.id === "brief" ? h("span", {class: "meeting-table", "aria-hidden": "true"}) : null));
      runOffice.rooms.set(room.id, section);
      return [section];
    });
    const floorRooms = $("run-desks");
    floorRooms.classList.toggle("full", layout.length === OFFICE_ROOMS.length);
    floorRooms.replaceChildren(...layout);
  }
  for (const n of model.nodes) {
    const button = runOffice.nodes.get(n.id);
    if (button.dataset.activity !== n.status) button.dataset.activity = n.status;
    button.querySelector(".desk-name").textContent = n.label;
    button.querySelector(".desk-status").textContent = DESK_STATES[n.status];
    button.querySelector(".desk-model").textContent = n.model;
    button.querySelector(".desk-model").hidden = !n.model;
  }
  roomReadout();
}
new ResizeObserver(drawRunWires).observe($("run-floor"));

