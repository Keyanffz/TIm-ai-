// Halaman Peran & model: meja tim, dialog edit peran, rantai agen dan model.
// ---------- Peran ----------
async function loadRoles() {
  try {
    roleData = await api("/api/roles");
    renderRoles();
    loadCatalog().catch(() => {});
    $("stamp").textContent = "";
  } catch (err) {
    $("role-detail").hidden = true;
    $("roles").replaceChildren(h("p", { class: "empty" }, "config.toml tidak bisa dibaca: " + err.message + ". Perbaiki filenya lalu muat ulang halaman."));
  }
}

let selectedRole = null;
function selectDesk(r) {
  selectedRole = r.name;
  for (const button of $("roles").querySelectorAll("button[data-role]")) {
    button.setAttribute("aria-pressed", String(button.dataset.role === r.name));
  }
  const detail = $("role-detail"), k = KIND[r.kind] || KIND.reviewer;
  detail.hidden = false;
  detail.replaceChildren(
    h("h2", {}, roleName(r.name, r)), h("div", { class: "muted small" }, h("code", {}, r.name), r.core ? " · peran inti" : ""),
    h("p", { class: "what" }, k.what), ...(r.focus ? [h("p", { class: "focus muted small" }, r.focus)] : []),
    h("div", { class: "chain" }, r.chain.map((c, i) => h("div", { class: "row" },
      h("span", { class: "lbl" }, i === 0 ? "utama" : `cadangan ${i}`),
      h("span", {}, h("b", {}, c.agent), c.agent === "manual" ? h("span", { class: "muted" }, " · lewat file") :
        [" ", h("code", {}, c.model || "model bawaan"), c.effort ? h("span", { class: "muted" }, " · effort " + c.effort) : null]))),
      h("div", { class: "row" }, h("span", { class: "lbl" }, "batas"), h("span", {}, `${r.timeout} detik per panggilan`))),
    h("div", { class: "acts" },
      h("button", { type: "button", class: "btn solid", onclick: () => openForm(r) }, "Ubah peran"),
      r.core ? null : h("button", { type: "button", class: "btn danger", onclick: () => removeRole(r) }, "Hapus peran")));
}

function deskScene(leader, kind) {
  const device = ["web", "backend", "mobile"].includes(kind) ? ` desk-${kind}` : "";
  return h("span", { class: "desk-scene" + (leader ? " with-notes" : "") + device, "aria-hidden": "true" },
    h("span", { class: "seat" }), h("span", { class: "person-head" }), h("span", { class: "person-body" }),
    h("span", { class: "screen" }), h("span", { class: "desk-top" }), leader ? h("span", { class: "desk-notes" }) : null);
}

function desk(r) {
  const primary = r.chain[0], label = roleName(r.name, r);
  return h("li", {}, h("button", { type: "button", class: "desk-button", "data-role": r.name, "aria-pressed": "false",
    "aria-controls": "role-detail", onclick: () => {
      selectDesk(r);
      if (matchMedia("(max-width: 860px)").matches) {
        $("role-detail").focus({ preventScroll: true });
        $("role-detail").scrollIntoView({ block: "nearest" });
      }
    } },
    deskScene(r.kind === "product"),
    h("span", { class: "desk-name" }, label),
    h("span", { class: "desk-model" }, primary.agent === "manual" ? "manual" : `${primary.agent} · ${primary.model || "model bawaan"}`)));
}

function renderRoles() {
  const rf = $("roundsform").elements;
  rf.plan_rounds.value = roleData.plan_rounds;
  rf.max_rounds.value = roleData.max_rounds;
  rf.max_questions.value = roleData.max_questions;
  $("question-limit-help").textContent = roleData.pm_coordination ? "Per pertanyaan. 0 untuk langsung ke PM." : "Per ronde tanya-jawab implementer.";
  const zones = [
    ["Koordinasi & desain", ["product", "architect", "designer", "critic"]],
    ["Implementasi", ["implementer", "backend", "mobile", "web", "fixer"]],
    ["QA, review & keamanan", ["qa", "reviewer", "tech_lead", "auditor", "security"]],
  ];
  $("roles").replaceChildren(...zones.map(([label, kinds]) => {
    const desks = roleData.roles.filter((r) => kinds.includes(r.kind))
      .sort((a, b) => kinds.indexOf(a.kind) - kinds.indexOf(b.kind));
    return desks.length ? h("section", { class: "office-zone" }, h("h2", {}, label), h("ul", { class: "desks" }, desks.map(desk))) : null;
  }).filter(Boolean));
  selectDesk(roleData.roles.find((r) => r.name === selectedRole) || roleData.roles.find((r) => r.kind === "product") || roleData.roles[0]);
}

let editing = null, catalog = null, catalogLoading = null;
function syncKind() {
  const k = $("roleform").elements.rolekind.value;
  $("kindnote").textContent = KIND[k].what + ({
    reviewer: " Jalan bersamaan dengan reviewer utama.", critic: " Jalan sesudah PM menyusun draf.",
    security: " Jalan sesudah cek otomatis, hanya kalau perubahan menyentuh area sensitif.", auditor: " Jalan sekali sesudah review lolos.", fixer: " Dipanggil hanya kalau auditor meminta perbaikan.",
  }[k] || "");
}
const DEFAULT_EFFORTS = ["low", "medium", "high", "xhigh", "max"];

function loadCatalog() {
  catalogLoading = catalogLoading || api("/api/models").then((c) => (catalog = c)).catch((err) => { catalogLoading = null; throw err; });
  return catalogLoading;
}
const modelsOf = (agent) => (catalog[agent] || { models: [] }).models;

function fillModels(sel, agent, cur) {
  const items = modelsOf(agent);
  const opts = [h("option", { value: "" }, agent === "manual" ? "tidak perlu" : "bawaan CLI")];
  for (const m of items) opts.push(h("option", { value: m.id, selected: m.id === cur }, m.name === m.id ? m.id : `${m.name} · ${m.id}`));
  if (cur && !items.some((m) => m.id === cur)) opts.push(h("option", { value: cur, selected: true }, `${cur} (tersimpan, tidak ada di daftar)`));
  sel.replaceChildren(...opts);
}

function fillEfforts(sel, agent, model, cur) {
  const found = modelsOf(agent).find((m) => m.id === model);
  const items = agent === "manual" ? [] : found ? found.efforts : DEFAULT_EFFORTS;
  const keep = cur && (items.includes(cur) || (model && !found)) ? cur : "";
  sel.replaceChildren(h("option", { value: "" }, agent === "manual" ? "tidak perlu" : "bawaan"), ...items.map((e) => h("option", { value: e, selected: e === keep }, e)));
  if (keep && !items.includes(keep)) sel.append(h("option", { value: keep, selected: true }, keep));
}

const agentChoices = (onlyImpl) => (onlyImpl ? roleData.implementer_agents : roleData.agents.filter((a) => !roleData.writer_only.includes(a)));
const writerRole = () => roleData.writer_kinds.includes(editing?.core ? editing.kind : $("roleform").elements.rolekind.value);
const chainValues = () => [...$("chainrows").children].map((row) => Object.fromEntries(
  ["agent", "model", "effort"].map((name) => [name, row.querySelector(`[name="${name}"]`).value])
));

function chainRow(agent, model, effort, onlyImpl) {
  const options = agentChoices(onlyImpl);
  const sel = h("select", { name: "agent", "aria-label": "Agen" }, options.map((a) => h("option", { value: a, selected: a === agent }, a)));
  const m = h("select", { name: "model", "aria-label": "Model" });
  const e = h("select", { name: "effort", "aria-label": "Effort" });
  fillModels(m, agent, model);
  fillEfforts(e, agent, model, effort);
  const lock = () => { m.disabled = e.disabled = sel.value === "manual"; };
  sel.addEventListener("change", () => { fillModels(m, sel.value, ""); fillEfforts(e, sel.value, "", ""); lock(); });
  m.addEventListener("change", () => fillEfforts(e, sel.value, m.value, e.value));
  lock();
  const row = h("div", { class: "chainrow" }, h("span", { class: "pos" }), sel, m, e,
    h("button", { type: "button", class: "btn quiet", "aria-label": "Hapus baris", onclick: () => { row.remove(); numberRows(); } }, "Hapus"));
  return row;
}
function numberRows() {
  const rows = [...$("chainrows").children];
  rows.forEach((r, i) => {
    r.querySelector(".pos").textContent = i === 0 ? "utama" : `cadangan ${i}`;
    r.querySelector("button").disabled = rows.length === 1;
  });
}

async function openForm(r) {
  if (!catalog) {
    $("stamp").textContent = "mengambil daftar model dari CLI…";
    try { await loadCatalog(); } catch (err) { $("stamp").textContent = "daftar model gagal diambil: " + err.message; return; }
    $("stamp").textContent = "";
  }
  editing = r;
  const f = $("roleform").elements;
  $("roleform").reset();
  $("formerror").textContent = "";
  $("dlgtitle").textContent = r ? `Ubah ${roleName(r.name, r)}` : "Tambah peran";
  $("namefield").hidden = !!r;
  f.rolename.required = !r;
  f.rolelabel.value = r ? r.label : "";
  $("focusfield").hidden = !!(r && r.core);
  $("kindfield").hidden = !!(r && r.core);
  f.rolekind.value = r && !r.core ? r.kind : "reviewer";
  syncKind();
  f.rolefocus.value = r ? r.focus : "";
  f.roletimeout.value = r ? r.timeout : 900;
  const onlyImpl = writerRole();
  const chain = r ? r.chain : [{ agent: "codex", model: "", effort: "" }];
  $("chainrows").replaceChildren(...chain.map((c) => chainRow(c.agent, c.model, c.effort, onlyImpl)));
  numberRows();
  $("catalognote").replaceChildren(...["claude", "codex", "agy"].filter((a) => agentChoices(onlyImpl).includes(a)).map((a) => {
    const c = catalog[a] || {};
    return h("div", {}, c.error ? `Daftar ${a} gagal diambil (${c.error}); hanya model yang sudah tersimpan yang bisa dipilih.` : `${a}: ${c.models.length} model, sumber ${c.source}.`);
  }), h("div", {}, "Agen yang sama boleh dipakai lagi dengan model lain (misalnya agy Gemini, lalu agy Claude sebagai cadangan). Effort berlaku sama untuk semua baris agen itu."));
  $("addrow").onclick = () => {
    const writer = writerRole(), choices = agentChoices(writer);
    const used = chainValues().map((row) => row.agent);
    const free = choices.find((a) => !used.includes(a)) || (choices.includes("agy") ? "agy" : choices[0]);
    $("chainrows").append(chainRow(free, "", "", writer));
    numberRows();
  };
  $("dlg").showModal();
}

async function submitForm(ev) {
  ev.preventDefault();
  if (!$("roleform").reportValidity()) return;
  const f = $("roleform").elements;
  const rows = chainValues();
  const name = editing ? editing.name : f.rolename.value.trim();
  $("save").disabled = true;
  try {
    roleData = await postJson(`/api/roles/${encodeURIComponent(name)}`, { create: !editing, label: f.rolelabel.value, focus: f.rolefocus.value, kind: f.rolekind.value, timeout: Number(f.roletimeout.value), chain: rows });
    selectedRole = name;
    $("dlg").close();
    renderRoles();
    $("stamp").textContent = `peran ${name} disimpan`;
  } catch (err) {
    $("formerror").textContent = "Belum tersimpan: " + err.message;
  } finally {
    $("save").disabled = false;
  }
}

async function removeRole(r) {
  if (!confirm(`Hapus peran ${roleName(r.name, r)}? Run berikutnya tidak lagi memakai peran ini.`)) return;
  try {
    roleData = await api(`/api/roles/${encodeURIComponent(r.name)}`, { method: "DELETE" });
    renderRoles();
    $("stamp").textContent = `peran ${r.name} dihapus`;
  } catch (err) {
    alert("Gagal menghapus: " + err.message);
  }
}

