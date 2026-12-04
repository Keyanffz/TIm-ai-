// Halaman Run: daftar run, kepala run, kotak "butuh kamu" dan aksinya, dialog Tugas baru, langkah kerja, tahap.
// ---------- Run ----------
async function refreshRuns() {
  const runs = await api("/api/runs");
  const want = (location.hash.startsWith("#run=") && location.hash.slice(5)) || current;
  if (!runs.length) {
    $("runlist").replaceChildren(h("li", { class: "empty" }, "Belum ada run. Tekan Tugas baru, pilih repo, lalu tulis apa yang mau dikerjakan."));
    return null;
  }
  current = runs.some((r) => r.id === want) ? want : runs[0].id;
  const sig = current + runs.map((r) => r.id + r.status).join("|");
  if (sig === $("runlist").dataset.sig) return current;
  $("runlist").dataset.sig = sig;
  $("runlist").replaceChildren(...runs.map((r) => h("li", {},
    h("button", { type: "button", "aria-current": r.id === current ? "true" : null, title: r.feature, onclick: () => selectRun(r.id) },
      h("span", { class: "t" }, shortTitle(r.feature, 70) || r.id),
      h("span", { class: "m" }, statusWord(r.status, r.stage), h("span", {}, whenOf(r.id)), r.mode !== "run" ? h("span", {}, r.mode) : null)))));
  return current;
}

function selectRun(id) {
  current = id; fileView = null; tab = null; data = null;
  history.replaceState(null, "", "#run=" + id);
  tick();
}

function shortTitle(text, max) {
  const first = (text || "").trim().split(/\n/)[0].split(/[.!?]\s/)[0].trim();
  if (first.length <= max) return first;
  const cut = first.slice(0, max);
  return cut.slice(0, Math.max(cut.lastIndexOf(" "), max / 2)) + "…";
}

function renderHead(s) {
  const full = (s.feature || "").trim(), title = shortTitle(full, 80);
  $("feature").textContent = title || "-";
  $("req").hidden = full === title;
  $("reqtext").textContent = full;
  $("status").replaceWith(Object.assign(statusWord(s.status, s.stage), { id: "status" }));
  const fact = (k, v) => h("span", {}, k + " ", h("b", {}, v));
  const spent = Object.values(s.usage || {}).reduce((a, u) => [a[0] + (u.in || 0), a[1] + (u.out || 0)], [0, 0]);
  $("facts").replaceChildren(...[
    fact("mode", s.mode), fact("repo", (s.repo || "").split("/").pop()), fact("ronde revisi", s.round),
    spent[0] || spent[1] ? fact("token", `${fmtTokens(spent[0])} masuk / ${fmtTokens(spent[1])} keluar`) : null,
    s.auto ? fact("persetujuan", "otomatis") : null,
    s.reviewer_same_as_implementer ? h("span", {}, "reviewer sama dengan implementer") : null,
  ].filter(Boolean));
  $("facts").title = s.repo || "";
}

// Dashboard menggambar ulang kotak ini tiap 1,5 detik; draf jawaban dan fokus harus ikut dipindahkan.
let noteDraft = { run: null, value: "" };

function renderNeed(s, busy) {
  const box = $("need");
  const prev = $("note");
  const hadFocus = !!prev && document.activeElement === prev;
  const caret = hadFocus ? [prev.selectionStart, prev.selectionEnd] : null;
  if (prev) noteDraft = { run: current, value: prev.value };
  box.replaceChildren();
  // Hapus run bukan hal mendesak: tautan kecil di baris info, bukan kotak "butuh kamu".
  $("headacts").replaceChildren(...(s.stage === "done" && !busy
    ? [h("button", { type: "button", class: "link-btn", title: "Hapus folder run ini. Kode di repo tidak tersentuh.", onclick: (e) => runAction("delete", e.currentTarget) }, "Hapus run")]
    : []));
  const waiting = WAITING.includes(s.status);
  const failed = !waiting && !["running", "done", "cancelled"].includes(s.status) && s.error;
  const stale = s.status === "running" && !busy && s.stage !== "done";
  if (!waiting && !failed && !stale) return;
  const canAct = !busy && s.stage !== "done";
  const msg = s.status === "waiting_approval" ? "Rencananya ada di bagian Isi, tepat di bawah tahap. Baca dulu, lalu setujui atau batalkan." : stale ? "Prosesnya berhenti tanpa catatan (terminal ditutup atau komputer tidur). Lanjutkan untuk meneruskan dari tahap ini." : s.error || "";
  const title = stale ? "Proses berhenti di tengah jalan" : { waiting_approval: "Rencana menunggu persetujuanmu",
    waiting_decision: s.team_pm ? "PM perlu masukanmu" : "Implementer butuh jawabanmu", waiting_manual: "Ada pekerjaan manual untukmu" }[s.status] || "Run berhenti";
  const noteInput = s.status === "waiting_decision" ? h("textarea", { id: "note", placeholder: "Opsional. Mis. pakai nama fungsi B. Dikirim sebagai catatan wajib diikuti." }) : null;
  if (noteInput && noteDraft.run === current) noteInput.value = noteDraft.value;
  const note = noteInput ? h("label", {}, s.team_pm ? "Jawaban atau arahan untuk PM" : "Jawaban atau arahan untuk implementer", noteInput) : null;
  const act = (label, action, cls) => h("button", { type: "button", class: "btn " + cls, onclick: (e) => runAction(action, e.currentTarget) }, label);
  box.append(h("section", { class: "need", "aria-labelledby": "needtitle" },
    h("h2", { id: "needtitle" }, title),
    h("p", {}, msg), canAct ? note : null,
    canAct ? h("div", { class: "acts" },
      s.status === "waiting_approval" ? act("Setujui rencana", "approve", "attn") : act(note ? "Lanjutkan dengan jawaban ini" : "Lanjutkan run", "resume", "attn"),
      s.status === "waiting_approval" && data?.artifacts?.["plan.json"] != null ? h("button", { type: "button", class: "btn quiet", onclick: () => {
        selectArtifact("plan.json"); $("readtitle").scrollIntoView({ block: "start", behavior: "smooth" });
      } }, "Baca rencana") : null,
      act("Batalkan run", "cancel", "danger")) : null));
  if (hadFocus && noteInput && canAct) {
    noteInput.focus();
    if (caret) noteInput.setSelectionRange(caret[0], caret[1]);
  }
}

async function runAction(action, el) {
  if (action === "cancel" && !confirm("Batalkan run ini? Perubahan kode yang sudah ditulis tetap ada di repo.")) return;
  if (action === "delete" && !confirm("Hapus folder run ini? Prompt, keluaran agen, dan laporannya hilang permanen. Kode di repo tidak tersentuh.")) return;
  el.disabled = true;
  const noteEl = $("note");
  try {
    await postJson(`/api/run/${current}/${action}`, action === "resume" && noteEl && noteEl.value.trim() ? { note: noteEl.value.trim() } : {});
    noteDraft = { run: null, value: "" };
    $("stamp").textContent = { approve: "rencana disetujui", resume: "run dilanjutkan", cancel: "run dibatalkan", delete: "run dihapus" }[action];
    if (action === "delete") {
      history.replaceState(null, "", location.pathname);
      current = null;
      data = null;
    }
    setTimeout(tick, 600);
  } catch (err) {
    el.disabled = false;
    $("stamp").textContent = "gagal: " + err.message;
    alert("Gagal: " + err.message);
  }
}

let repoList = [];
async function openTask() {
  const f = $("taskform").elements;
  $("taskform").reset();
  $("taskerror").textContent = "";
  delete f.verify.dataset.touched;
  const [repos, settings] = await Promise.allSettled([api("/api/repos"), api("/api/roles")]);
  repoList = repos.status === "fulfilled" ? repos.value : [];
  f.auto.checked = settings.status === "fulfilled" && settings.value.pm_coordination;
  const last = data && data.state && data.state.repo;
  f.repo.replaceChildren(...repoList.map((r) => h("option", { value: r.path, selected: r.path === last }, `${r.name} · ${r.path}`)), h("option", { value: "" }, "Folder lain…"));
  syncTask();
  $("taskdlg").showModal();
}

function syncTask() {
  const f = $("taskform").elements;
  const other = f.repo.value === "";
  f.repopath.hidden = !other;
  f.repopath.required = other;
  const mode = f.mode.value;
  $("taskfield").hidden = mode === "review";
  f.feature.required = mode !== "review";
  $("verifyfield").hidden = mode === "plan";
  $("autofield").hidden = mode !== "run";
  const repo = repoList.find((r) => r.path === f.repo.value);
  if (repo && !f.verify.dataset.touched) f.verify.value = repo.verify.join("\n");
  $("verifynote").textContent = f.verify.value.trim() ? "" : "Belum ada perintah verifikasi. Tanpa ini, reviewer tidak tahu apakah kode lulus tes.";
}

async function submitTask(ev) {
  ev.preventDefault();
  if (!$("taskform").reportValidity()) return;
  const f = $("taskform").elements;
  const mode = f.mode.value;
  $("taskstart").disabled = true;
  $("taskerror").textContent = "Memulai…";
  try {
    const res = await postJson("/api/runs", { repo: f.repo.value || f.repopath.value.trim(), mode, feature: mode === "review" ? "" : f.feature.value,
      verify: mode === "plan" ? [] : f.verify.value.split("\n"), auto: mode === "run" && f.auto.checked });
    $("taskdlg").close();
    if (view !== "runs") show("runs");
    selectRun(res.id);
  } catch (err) {
    $("taskerror").textContent = "Belum mulai: " + err.message;
  } finally {
    $("taskstart").disabled = false;
  }
}

function roleState(role, evs, s) {
  let last = null, model = null, seconds = 0;
  for (const e of evs) {
    if (e.role !== role) continue;
    if (["agent_start", "result", "agent_fail", "pause"].includes(e.kind)) last = e;
    if (e.kind === "agent_start") model = e.model || null;
    if (e.kind === "result" && e.seconds) seconds += e.seconds;
  }
  if (!last) return { state: "idle" };
  if (last.kind === "agent_start") return s.status === "running" ? { state: "running", agent: last.agent, model, since: last.ts } : { state: "stopped", agent: last.agent, model };
  if (last.kind === "result") return { state: "done", agent: last.agent, model: last.agent === "manual" ? null : model, seconds: Math.round(seconds) };
  if (last.kind === "agent_fail") return { state: "fail", agent: last.agent, why: last.why };
  return { state: "wait", agent: "manual" };
}

const who = (t) => `${t.agent}${t.model ? " · " + t.model : ""}`;
const WHY = { limit: "kuota habis", auth: "belum login", timeout: "waktu habis", missing: "CLI tidak ada", denied: "perintah ditolak", error: "galat" };

// Susun langkah kerja berurutan dari event bernomor (step, agent_start, retry, agent_fail, result, verify_*).
function buildWork(evs) {
  const list = [], by = {};
  for (const e of evs) {
    if (e.kind === "step") { by[e.n] = { n: e.n, title: e.title, role: e.role, back: e.back, parallel: e.parallel, ts: e.ts, tries: [], cmds: [], done: false, summary: "", verdict: null, file: null, seconds: 0 }; list.push(by[e.n]); continue; }
    const st = by[e.n];
    if (!st) continue;
    if (e.kind === "agent_start") st.tries.push({ agent: e.agent, model: e.model, ts: e.ts, state: "run", dirs: e.dirs });
    const t = st.tries[st.tries.length - 1];
    if (e.kind === "retry" && t) t.note = "diulang: " + (e.reason || "").slice(0, 160);
    if (e.kind === "agent_fail" && t) { t.state = "fail"; t.why = e.why; t.note = (e.detail || "").slice(0, 160); }
    if (e.kind === "result") {
      if (!t || t.agent !== e.agent) st.tries.push({ agent: e.agent, model: e.model, ts: e.ts, state: "ok" });
      else t.state = "ok";
      st.done = true; st.summary = e.summary || ""; st.verdict = e.verdict || null; st.file = e.file; st.seconds = Math.round(e.seconds || 0);
    }
    if (e.kind === "verify_start") st.cmds.push({ cmd: e.cmd, code: null, ts: e.ts });
    if (e.kind === "verify_end") { const c = st.cmds.find((x) => x.cmd === e.cmd && x.code === null); if (c) c.code = e.code; }
  }
  return list;
}

const inCurrentWork = (st, last) => st === last || Boolean(last?.parallel && st.parallel === last.parallel);

function workState(st, isLast, running) {
  if (st.cmds.length) return st.cmds.every((c) => c.code !== null) ? (st.cmds.some((c) => c.code) ? "selesai, ada yang gagal" : "selesai, lulus") : (running && isLast ? "berjalan" : "berhenti");
  if (st.done) return "selesai";
  const t = st.tries[st.tries.length - 1];
  if (!t) return running && isLast ? "menyiapkan" : "berhenti";
  return t.state === "run" ? (running && isLast ? "berjalan" : "berhenti") : "gagal, mencoba agen berikutnya";
}

function renderLive(s, evs) {
  const box = $("live");
  box.replaceChildren();
  if (s.status !== "running") return;
  if (s.stage === "approve") return box.append(h("span", {}, s.auto || s.approved ? "Meneruskan rencana ke pengerjaan."
    : "Menunggu persetujuanmu di terminal tempat tim-ai run dijalankan (y atau n). Rencananya ada di bagian Isi."));
  const jobs = buildWork(evs);
  const st = jobs.at(-1);
  if (!st) return box.append(h("b", {}, "Orkestrator"), h("span", {}, "menyiapkan langkah pertama"));
  const simultaneous = jobs.filter(j => inCurrentWork(j, st) && !j.done && j.tries.at(-1)?.state === "run");
  if (simultaneous.length > 1) return box.append(
    h("b", {}, "Sedang bekerja paralel"),
    h("span", {}, simultaneous.map(j => roleName(j.role, s.roles?.[j.role])).join(" · ")));
  const t = st.tries[st.tries.length - 1], c = st.cmds.find((x) => x.code === null);
  box.append(h("b", {}, `Langkah ${st.n}`), h("span", {}, st.title),
    c ? h("span", {}, "· menjalankan ", h("code", {}, c.cmd)) : t && t.state === "run" ? h("span", {}, "· " + who(t) + " sedang bekerja") : h("span", {}, "· " + workState(st, true, true)),
    clock((c || t || st).ts));
}

function legacyRelay(s, evs) {
  const roles = s.roles || {};
  const has = (k) => Object.keys(roles).some((r) => kindOf(s, r) === k);
  const conditional = { product: "product", architecture: "architect", design: "designer", critique: "critic", qa: "qa" };
  const order = (STAGES[s.mode] || STAGES.run).filter((st) => !conditional[st] || has(conditional[st]));
  const at = s.stage === "done" ? order.length : order.indexOf(s.stage);
  return order.map((st, i) => {
    const cls = i < at ? "done" : i === at ? "cur" : "todo";
    const state = i < at ? "selesai" : i === at ? (s.status === "running" ? "berjalan" : "berhenti di sini") : "menunggu";
    const who = Object.keys(roles).filter((r) => (STAGE_KINDS[st] || []).includes(kindOf(s, r))).map((r) => [r, roleState(r, evs, s)]).filter(([, x]) => x.state !== "idle");
    return { name: LABEL[st], cls, state, who,
      note: !who.length && ["verify", "approve", "summary"].includes(st) && i <= at ? "orkestrator" : "",
      live: cls === "cur" && s.status === "running" };
  });
}

function teamRelay(s, evs, artifacts) {
  const approval = !s.auto || s.status === "waiting_approval";
  const phases = [
    { name: "Rencana & kritik", stages: ["product", "architecture", "design", "plan", "critique", ...(approval ? [] : ["approve"])], file: "plan.json" },
    ...(approval ? [{ name: "Persetujuanmu", stages: ["approve"] }] : []),
    { name: "Koordinasi & kode", stages: ["implement"], file: "team.json", link: "Papan tim" },
    { name: "QA & verifikasi", stages: ["qa", "verify"], file: "verify.log" },
    { name: "Review & audit", stages: ["review", "audit"], file: "review.json" },
    { name: "Laporan PM", stages: ["summary"], file: "pm-report.md", link: "Buka laporan" },
  ];
  const byStage = new Map(phases.flatMap(ph => ph.stages.map(st => [st, ph])));
  const scoped = new Map(phases.map(ph => [ph, []]));
  const steps = new Map();
  let stage = "product", round = 0;
  for (const e of evs) {
    if (e.kind === "stage") { stage = e.stage; round = e.round ?? round; }
    if (e.kind === "step") {
      stage = e.stage || stage;
      round = e.round ?? round;
      steps.set(e.n, { stage, round });
    }
    const stamp = steps.get(e.n) || { stage, round };
    const phase = byStage.get(stamp.stage);
    if (phase && (phase === phases[0] || stamp.round === (s.round || 0))) scoped.get(phase).push(e);
  }
  let board;
  try { board = JSON.parse(artifacts["team.json"] || "null"); } catch (e) { board = null; }
  const tasks = Object.values(board?.rounds?.[s.round || 0]?.tasks || {});
  const done = s.stage === "done";
  const cancelled = s.status === "cancelled";
  const at = done && !cancelled ? phases.length : phases.indexOf(byStage.get(done ? stage : s.stage));
  return phases.map((phase, i) => {
    const events = scoped.get(phase);
    const entered = events.length > 0 || Boolean(artifacts[phase.file]);
    const cls = i === at ? "cur" : i < at && (!done || entered) ? "done" : "todo";
    const live = cls === "cur" && s.status === "running";
    const state = cls === "cur" ? (live ? "berjalan" : STATUS[s.status] || "berhenti")
      : cls === "done" ? "selesai" : done ? "dilewati" : "menunggu";
    const who = [...new Set(events.map(e => e.role).filter(role => role && role in (s.roles || {})))]
      .map(role => [role, roleState(role, events, s)]).filter(([, status]) => status.state !== "idle");
    let note = "";
    if (phase.file === "team.json" && tasks.length) {
      const waiting = tasks.filter(t => t.status === "waiting").length;
      const threaded = tasks.find(t => t.thread?.to);
      note = `${tasks.filter(t => t.status === "done").length}/${tasks.length} tugas selesai`;
      if (waiting) note += ` · ${waiting} menunggu keputusan`;
      if (threaded) {
        const last = threaded.messages?.at(-1);
        const name = role => roleName(role, s.roles?.[role]);
        note += last ? ` · ${name(last.from)} → ${name(last.to)}` : ` · konsultasi ${name(threaded.thread.to)}`;
      }
    } else if (phase.file === "verify.log" && cls === "done" && artifacts["verify.log"]) {
      note = s.verify_failed ? `${s.verify_failed} cek gagal` : "Lihat hasil cek di Verifikasi";
    } else if (phase.file === "review.json" && done && artifacts["review.json"] && !artifacts["audit.json"]) {
      note = "Audit dilewati";
    }
    return { name: phase.name, cls, state, live, who, note,
      link: phase.link && artifacts[phase.file] ? [phase.file, phase.link] : null };
  });
}

function renderSteps(s, evs, artifacts) {
  const team = Boolean(s.team_pm && s.mode === "run");
  const roles = s.roles || {};
  const rows = team ? teamRelay(s, evs, artifacts) : legacyRelay(s, evs);
  const box = $("steps");
  $("relaytitle").textContent = team ? "Alur tim" : "Estafet";
  box.classList.toggle("team-track", team);
  // Run selesai: tahap cukup satu baris ringkas, detail agen ada di Riwayat kerja.
  box.classList.toggle("compact", s.stage === "done");
  // Gambar ulang hanya kalau isinya berubah, supaya animasi gelombang tidak mulai dari awal tiap ada event.
  const sig = JSON.stringify([s.id, rows]);
  if (sig === box.dataset.sig) return;
  box.dataset.sig = sig;
  box.replaceChildren(...rows.map(({ name, cls, state, who, live, note, link }) => {
    return h("li", { class: cls + (live ? " live-on" : ""), "aria-current": cls === "cur" ? "step" : null },
      h("span", { class: "name" }, name),
      h("span", { class: "state" }, state),
      note ? h("span", { class: "who" }, h("span", { class: "sub" }, note)) : null,
      ...who.map(([r, x]) => h("span", { class: "who" }, roleName(r, roles[r]),
        h("span", { class: "sub" }, x.state === "running" ? [`${x.agent}${x.model ? " " + x.model : ""} `, clock(x.since)]
          : x.state === "done" ? `${x.agent}${x.model ? " " + x.model : ""}${x.seconds ? ", " + x.seconds + " dtk" : ""}`
          : x.state === "fail" ? `${x.agent} gagal (${x.why})` : x.state === "wait" ? "menunggu manual" : `${x.agent} berhenti`))),
      link ? h("button", { type: "button", class: "link-btn phase-link", onclick: () => {
        selectArtifact(link[0]); $("view").scrollIntoView({ block: "nearest" });
      } }, link[1]) : null);
  }));
}

