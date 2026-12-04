// Detail run: tabel pemakaian, riwayat kerja, tab isi berkas, dan tick() yang memperbarui halaman tiap 2 detik.
function renderUsage(s) {
  const rows = Object.entries(s.usage || {});
  const fmt = fmtTokens;
  if (!rows.length) return $("usage").replaceChildren(h("p", { class: "empty" }, "Belum ada pemakaian. Angka muncul setelah agen pertama selesai."));
  $("usage").replaceChildren(
    h("table", { class: "usage" },
      h("thead", {}, h("tr", {}, h("th", {}, "Agen"), h("th", { class: "n" }, "Panggilan"), h("th", { class: "n" }, "Masuk"), h("th", { class: "n" }, "Keluar"), h("th", { class: "n" }, "Setara API"))),
      h("tbody", {}, rows.map(([a, v]) => h("tr", {}, h("td", { class: "agent" }, a), h("td", { class: "n" }, v.calls),
        h("td", { class: "n" }, v.in || v.out ? fmt(v.in) : "n/a"), h("td", { class: "n" }, v.in || v.out ? fmt(v.out) : "n/a"), h("td", { class: "n" }, v.cost_usd ? "$" + v.cost_usd : "n/a"))))),
    h("p", { class: "muted small", style: "margin-top:8px" }, "Angka dari laporan tiap CLI untuk run ini. Bukan sisa kuota langganan. n/a = CLI tidak melaporkan."));
}

function describe(e) {
  const who = (t) => h("span", { class: "who" }, Object.hasOwn(OFFICE_SERVICES, t) ? OFFICE_SERVICES[t] : (t || "").replace("orchestrator", "orkestrator"));
  const arrow = () => h("span", { class: "arrow", "aria-hidden": "true" }, "→");
  if (e.kind === "handoff") return { top: [who(e.frm), arrow(), who(e.to + (e.agent ? ` (${e.agent})` : ""))], file: e.file, note: e.note };
  if (e.kind === "team_message") return { top: [who(e.frm), arrow(), who(e.to), h("span", { class: "muted" }, TEAM_ACTION[e.action])],
    file: e.action === "validate" ? e.file : null, note: e.note };
  if (e.kind === "skills_loaded") return { top: [who(e.role), h("span", { class: "muted" }, "Skill dimuat ke prompt")], file: e.file,
    note: e.skills.map((item) => `${item.id} (${item.reason})${item.truncated ? " · dipotong" : ""}`).join(" · ") };
  if (e.kind === "skill_unavailable") return { top: [who(e.role), h("span", { class: "st attn" }, "Skill tidak tersedia")], note: e.skill };
  if (e.kind === "agent_start") return { top: [who(`${e.role} (${e.agent}${e.model ? " " + e.model : ""})`), h("span", { class: "muted" }, "mulai bekerja")],
    note: e.dirs?.length ? "boleh baca: " + e.dirs.join(", ") : null };
  if (e.kind === "result") {
    const meta = [e.seconds ? Math.round(e.seconds) + " dtk" : "", e.usage && (e.usage.in || e.usage.out) ? `${fmtTokens(e.usage.in)} token masuk, ${fmtTokens(e.usage.out)} keluar` : ""].filter(Boolean).join(" · ");
    const said = (e.verdict ? e.verdict + ": " : "") + (e.summary || "hasil diterima");
    return { top: [who(`${e.role} (${e.agent}${e.model ? " " + e.model : ""})`), arrow(), who("orkestrator")], file: e.file, note: meta ? `${said} (${meta})` : said };
  }
  if (e.kind === "agent_fail") return { top: [who(`${e.role} (${e.agent}${e.model ? " " + e.model : ""})`), h("span", { class: "st attn" }, "gagal: " + e.why)], note: e.detail };
  if (e.kind === "retry") return { top: [who(`${e.role} (${e.agent})`), h("span", { class: "st attn" }, "diulang: JSON tidak valid")], note: e.reason };
  if (e.kind === "pause") return { top: [h("span", { class: "st attn" }, "menunggu pekerjaan manual")], note: e.output };
  if (e.kind === "stop") return { top: [statusWord(e.status)], note: e.message };
  if (e.kind === "verify_end") return { top: [who("verifikasi"), h("span", { class: "st " + (e.code === 0 ? "ok" : "attn") }, "exit " + e.code)], note: e.cmd };
  if (e.kind === "stage" && e.stage === "done") return null;
  if (e.kind === "stage") return { top: [h("b", {}, "Tahap " + (LABEL[e.stage] || e.stage) + (e.round ? ` (ronde ${e.round})` : ""))] };
  if (e.kind === "start") return { top: [h("b", {}, "Run dimulai")], note: Object.entries(e.roles || {}).map(([k, v]) => `${k}: ${v.join(" › ")}`).join(" · ") };
  if (e.kind === "done") return { top: [h("b", {}, "Selesai"), statusWord(e.status, "done")] };
  if (e.kind === "info") return { top: [h("span", {}, e.message)] };
  return null;
}

let seenRows = { run: null, n: 0 };
// Satu riwayat: tiap langkah bernomor jadi kepala (status, durasi), kejadiannya mengikuti di bawah.
function renderTimeline(s, evs) {
  const box = $("timeline");
  const atBottom = box.scrollTop + box.clientHeight >= box.scrollHeight - 30;
  const work = buildWork(evs), running = s.status === "running";
  const byN = new Map(work.map((st) => [st.n, st]));
  // Serah terima ke orkestrator untuk berkas yang sudah tampil di baris hasil hanya mengulang ringkasannya.
  const shownFiles = new Set(evs.filter((e) => e.kind === "result" && e.file).map((e) => e.file));
  const rows = [];
  for (const e of evs) {
    if (e.kind === "handoff" && e.to === "orchestrator" && shownFiles.has(e.file)) continue;
    if (e.kind === "step" && byN.has(e.n)) {
      const st = byN.get(e.n), last = inCurrentWork(st, work.at(-1)), cur = last && running && !st.done;
      rows.push(h("li", { class: "step" + (cur ? " cur" : ""), "aria-current": cur ? "step" : null },
        h("span", { class: "no" }, String(st.n).padStart(2, "0")),
        h("div", { class: "ttl" }, h("b", {}, st.title),
          st.back ? h("span", { class: "back", title: "Langkah ini kembali ke tahap sebelumnya karena ada temuan" }, "↩ kembali") : null,
          h("span", { class: "muted small" }, workState(st, last, running) + (st.seconds ? ` · ${st.seconds} dtk` : "") + " · " + hhmm(st.ts)))));
      continue;
    }
    const d = describe(e);
    if (!d) continue;
    rows.push(h("li", {}, h("span", { class: "time" }, hhmm(e.ts)),
      h("div", {}, h("div", { class: "flow" }, d.top), d.file ? h("button", { type: "button", class: "link", onclick: () => openFile(d.file) }, d.file) : null, d.note ? h("div", { class: "note" }, d.note) : null)));
  }
  if (seenRows.run === current) rows.slice(seenRows.n).forEach((r) => r.classList.add("fresh"));
  seenRows = { run: current, n: rows.length };
  box.replaceChildren(...(rows.length ? rows : [h("li", { class: "empty" }, "Belum ada kejadian. Baris muncul begitu orkestrator menyerahkan pekerjaan ke agen pertama.")]));
  if (atBottom) box.scrollTop = box.scrollHeight;
}

function diffView(text) {
  const pre = h("pre");
  for (const line of text.split("\n")) {
    const c = line.startsWith("+") && !line.startsWith("+++") ? "add" : line.startsWith("-") && !line.startsWith("---") ? "del" : line.startsWith("@@") ? "hunk" : null;
    pre.append(c ? h("span", { class: c }, line + "\n") : document.createTextNode(line + "\n"));
  }
  return pre;
}

const list = (items, ordered) => h(ordered ? "ol" : "ul", {}, items.map((i) => h("li", {}, i)));
const orNone = (items, ordered) => (items.length ? list(items, ordered) : h("p", { class: "muted" }, "tidak ada"));
const findings = (items) => (items.length ? items.map((f) => h("div", { class: "finding " + f.severity }, h("div", { class: "where" }, `${f.severity} · ${f.file}${f.line ? ":" + f.line : ""}`), h("div", {}, f.reason), f.suggestion ? h("div", { class: "muted" }, "Saran: " + f.suggestion) : null)) : h("p", { class: "muted" }, "Tidak ada temuan."));
const CHECK_WORD = { pass: "lulus", fail: "GAGAL", warn: "perlu dilihat", lama: "masalah lama", skip: "dilewati" };
const CHECK_TONE = { pass: "ok", fail: "attn", warn: "attn", lama: "off", skip: "off" };
const checkTable = (rows) => h("table", { class: "usage" }, h("thead", {}, h("tr", {}, h("th", {}, "Cek"), h("th", {}, "Status"), h("th", {}, "Bukti"))),
  h("tbody", {}, rows.map((c) => h("tr", {}, h("td", {}, c.title), h("td", {}, h("span", { class: "st " + CHECK_TONE[c.status] }, CHECK_WORD[c.status] || c.status)), h("td", { style: "white-space:pre-wrap;overflow-wrap:anywhere" }, c.evidence)))));
const criteriaTable = (rows) => h("table", { class: "usage" }, h("thead", {}, h("tr", {}, h("th", {}, "Kriteria"), h("th", {}, "Status"), h("th", {}, "Bukti"))),
  h("tbody", {}, rows.map((k) => h("tr", {}, h("td", {}, k.criterion), h("td", {}, h("span", { class: "st " + (k.status === "met" ? "ok" : "attn") }, k.status === "met" ? "terpenuhi" : k.status === "unmet" ? "belum" : "belum terbukti")), h("td", {}, k.evidence)))));
const verdictTone = (v) => (v === "approve" || v === "ok" ? "ok" : v === "blocked" ? "attn" : "attn");

const skillPicks = (items) => list(items.map(({ id, reason }) => [h("code", {}, id), " · ", reason]));

function jsonView(name, text) {
  let o; try { o = JSON.parse(text); } catch (e) { return h("pre", {}, text); }
  if (name === "product.json" && o.role_skills) {
    const chosen = o.role_skills.filter((entry) => entry.skills.length);
    return h("div", {}, h("h4", {}, "Catatan mulai PM"), h("p", {}, o.journal_open),
      chosen.length ? h("section", {}, h("h4", {}, "Skill untuk persiapan dan validasi"),
        chosen.map((entry) => h("div", {}, h("b", {}, entry.role), skillPicks(entry.skills)))) : null,
      h("details", {}, h("summary", {}, "Detail rencana PM"), h("pre", {}, text)));
  }
  if (name === "team.json") return h("div", {}, Object.entries(o.rounds).map(([round, work]) => h("section", {},
    h("h4", {}, round === "0" ? "Pembagian tugas awal" : `Putaran perbaikan ${round}`), h("p", {}, work.summary),
    Object.entries(work.tasks).map(([role, task]) => h("div", { class: "team-task" },
      h("b", {}, role), " · ", ({ ready: task.thread ? "sedang konsultasi" : "siap", done: "selesai", waiting: "menunggu keputusan" })[task.status],
      h("p", {}, task.assignment),
      task.depends_on.length ? h("p", { class: "muted small" }, "Setelah " + task.depends_on.join(", ")) : null,
      task.skills ? h("section", {}, h("h4", {}, "Skill pilihan PM"),
        task.skills.length ? skillPicks(task.skills) : h("p", { class: "muted small" }, "Tidak perlu skill tambahan.")) : null,
      task.messages.length ? list(task.messages.map((m) => h("div", {}, h("b", {}, `${m.from} → ${m.to}`), " ", m.summary,
        m.reason ? h("p", { class: "muted small" }, m.reason) : null))) : null)))));
  if (name === "critique.json") return h("div", {},
    h("p", {}, h("span", { class: "verdict st " + (o.verdict === "ok" ? "ok" : "attn") }, o.verdict === "ok" ? "Rencana layak" : "Rencana direvisi"), " ",
      o.verdict === "ok" ? "Semua kritikus menilai draf rencana layak dijalankan." : "Planner menulis rencana final berdasarkan kritik ini. Rencana final ada di tab Rencana."),
    o.critiques.map((c) => h("div", {}, h("h4", {}, `${c.role} (${c.agent}): ${c.verdict}`), h("p", {}, c.summary),
      c.points.length ? c.points.map((p) => h("div", { class: "finding " + p.severity }, h("div", { class: "where" }, p.severity), h("div", {}, p.point), p.suggestion ? h("div", { class: "muted" }, "Saran: " + p.suggestion) : null)) : h("p", { class: "muted" }, "Tidak ada poin."))));
  if (name === "plan.json") return h("div", {}, h("p", {}, o.summary), h("h4", {}, "Langkah"), orNone(o.steps.map((s) => `${s.title}: ${s.detail}`), true), h("h4", {}, "File terdampak"), orNone(o.affected_files), h("h4", {}, "Kriteria selesai"), orNone(o.done_criteria), h("h4", {}, "Risiko"), orNone(o.risks));
  if (name === "implement.json" || name === "audit-fix.json") return h("div", {}, h("p", {}, o.summary), h("h4", {}, "File diubah"), orNone(o.files_changed || Object.entries(o.components || {}).flatMap(([c, item]) => (item?.files_changed || []).map(f => `${c} · ${f}`))), h("h4", {}, "Belum selesai"), orNone(o.unfinished || []),
    o.questions && o.questions.length ? [h("h4", {}, "Pertanyaan"), list(o.questions.map((q) => q.question + (q.options.length ? ` (${q.options.join(" / ")})` : "")))] : null);
  if (name === "audit.json") return h("div", {},
    h("p", {}, h("span", { class: "verdict st " + verdictTone(o.verdict) }, o.verdict), " ", o.summary),
    h("h4", {}, "Cek otomatis"), checkTable(o.checks || []),
    o.criteria && o.criteria.length ? [h("h4", {}, "Kriteria selesai dari rencana"), criteriaTable(o.criteria)] : null,
    o.checks_after ? [h("h4", {}, "Setelah perbaikan audit"), checkTable(o.checks_after)] : null,
    h("h4", {}, "Pemeriksaan keamanan oleh AI"), o.security && o.security.ran ? h("p", {}, o.security.results.map((r) => `${r.role} (${r.agent}): ${r.verdict}. ${r.summary}`).join(" · ")) : h("p", { class: "muted" }, o.security && o.security.reasons && o.security.reasons.length ? "Tidak dijalankan walau area sensitif tersentuh: " + o.security.reasons.slice(0, 4).join("; ") : "Tidak dijalankan: perubahan tidak menyentuh area keamanan."),
    o.audits && o.audits.length ? h("p", { class: "muted small", style: "margin-top:10px" }, "Audit LLM: " + o.audits.map((a) => `${a.role} (${a.agent}): ${a.verdict}`).join(" · ")) : h("p", { class: "muted small", style: "margin-top:10px" }, "Tanpa audit LLM: semua cek otomatis tidak butuh penilaian."),
    h("h4", {}, "Temuan"), findings(o.findings));
  if (name === "review.json") return h("div", {},
    h("p", {}, h("span", { class: "verdict st " + verdictTone(o.verdict) }, o.verdict), " ", o.summary), findings(o.findings));
  return h("pre", {}, text);
}

function selectArtifact(key) {
  tab = key;
  fileView = null;
  renderView();
  renderTabs();
}

// Tab yang dibuka saat memilih run: rencana kalau menunggu persetujuan, hasil kalau sudah selesai.
function defaultTab(keys, s) {
  const prefs = s.status === "waiting_approval" ? ["plan.json"]
    : s.stage === "done" ? ["pm-report.md", "summary.md", "review.json"]
    : ["review.json", "plan.json"];
  return prefs.find((k) => keys.includes(k)) || keys[0];
}

function renderTabs() {
  const shown = TABS.filter(([k]) => k === "_state" || data.artifacts[k] != null);
  if (!shown.some(([k]) => k === tab)) tab = defaultTab(shown.map(([k]) => k), data.state);
  $("tabs").replaceChildren(...shown.map(([k, label]) => h("button", { type: "button", role: "tab", "aria-selected": String(!fileView && tab === k), onclick: () => selectArtifact(k) }, label)));
  const links = [];
  for (const sub of ["prompts", "agents", "manual"]) for (const n of data.files[sub] || []) links.push(h("button", { type: "button", class: "link", onclick: () => openFile(`${sub}/${n}`) }, `${sub}/${n}`));
  for (const n of data.files.root || []) links.push(h("button", { type: "button", class: "link", onclick: () => openFile(n) }, n));
  const box = $("files");
  box.hidden = !links.length;
  box.querySelector("div").replaceChildren(...links);
}

function renderView() {
  const v = $("view");
  if (fileView) return v.replaceChildren(h("p", { class: "muted small" }, fileView.name), h("pre", {}, fileView.text));
  if (tab === "_state") return v.replaceChildren(h("pre", {}, JSON.stringify(data.state, null, 2)));
  const text = data.artifacts[tab];
  if (text == null) return v.replaceChildren(h("p", { class: "empty" }, "Belum dibuat. Berkas ini muncul setelah tahapnya selesai."));
  if (tab === "diff.patch") return v.replaceChildren(text.trim() ? diffView(text) : h("p", { class: "empty" }, "Tidak ada perubahan di working tree."));
  if (tab.endsWith(".json")) return v.replaceChildren(jsonView(tab, text));
  v.replaceChildren(h("pre", {}, text));
}

async function openFile(name) {
  try {
    const r = await fetch(`/api/run/${current}/file?name=${encodeURIComponent(name)}`);
    fileView = { name, text: r.ok ? await r.text() : `Berkas ${name} tidak bisa dibuka (${r.status}).` };
  } catch (err) {
    fileView = { name, text: "Gagal membuka berkas: " + err.message };
  }
  renderView(); renderTabs();
  $("view").scrollIntoView({ block: "nearest" });
}

let seq = 0, legacyOfficeRoles;
async function tick() {
  if (view !== "runs") return;
  const my = ++seq;
  try {
    const id = await refreshRuns();
    if (my !== seq) return;
    $("detail").hidden = !id;
    if (!id) { $("stamp").textContent = ""; return; }
    const res = await api(`/api/run/${id}?rev=${encodeURIComponent(data && data.id === id ? data.rev : "")}`);
    if (my !== seq) return;
    if (res.same) {
      const flipped = res.busy !== data.busy;
      data.busy = res.busy;
      if (flipped) {
        renderNeed(data.state, data.busy);
        renderRunOffice(data.state, data.events, data.artifacts, data.busy, data.office_roles);
      }
      $("stamp").textContent = "diperbarui " + new Date().toLocaleTimeString("id-ID");
      return;
    }
    if (res.office_roles === undefined) {
      const kinds = new Set(Object.keys(res.state.roles || {}).map(role => kindOf(res.state, role)));
      if (OFFICE_SPECIALISTS.some(kind => !kinds.has(kind))) {
        legacyOfficeRoles ??= api("/api/roles").then(result => result.roles).catch(() => []);
        res.office_roles = await legacyOfficeRoles;
        if (my !== seq) return;
      }
    }
    data = { ...res, id };
    const s = data.state;
    renderHead(s); renderNeed(s, data.busy); renderLive(s, data.events); renderSteps(s, data.events, data.artifacts);
    renderRunOffice(s, data.events, data.artifacts, data.busy, data.office_roles); renderUsage(s); renderTimeline(s, data.events);
    renderTabs(); if (!fileView) renderView();
    $("stamp").textContent = "diperbarui " + new Date().toLocaleTimeString("id-ID");
  } catch (err) {
    $("stamp").textContent = "gagal memuat: " + err.message + ". Cek apakah tim-ai ui masih jalan.";
  }
}

