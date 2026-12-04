// Navigasi antarhalaman, pemasangan event, dan polling. Harus paling akhir.
// ---------- Navigasi ----------
function show(v) {
  view = v;
  for (const b of document.querySelectorAll(".nav button")) b.setAttribute("aria-current", b.dataset.view === v ? "page" : "false");
  $("view-runs").hidden = v !== "runs";
  $("view-roles").hidden = v !== "roles";
  $("view-skills").hidden = v !== "skills";
  if (v === "roles") { history.replaceState(null, "", "#peran"); loadRoles(); }
  else if (v === "skills") { history.replaceState(null, "", "#skill"); loadSkills(); }
  else { history.replaceState(null, "", current ? "#run=" + current : location.pathname); tick(); }
}

for (const b of document.querySelectorAll(".nav button")) b.addEventListener("click", () => show(b.dataset.view));
$("addrole").addEventListener("click", () => openForm(null));
$("skill-search").addEventListener("input", renderSkills);
$("newrun").addEventListener("click", openTask);
$("roleform").elements.rolekind.addEventListener("change", () => {
  syncKind();
  const writer = writerRole(), choices = agentChoices(writer);
  const rows = chainValues().filter((row) => choices.includes(row.agent));
  $("chainrows").replaceChildren(...(rows.length ? rows.map((row) => chainRow(row.agent, row.model, row.effort, writer)) : [chainRow(choices[0], "", "", writer)]));
  numberRows();
});
$("roundsform").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const rf = ev.target.elements;
  try {
    roleData = await postJson("/api/settings", { plan_rounds: Number(rf.plan_rounds.value), max_rounds: Number(rf.max_rounds.value), max_questions: Number(rf.max_questions.value) });
    renderRoles();
    $("stamp").textContent = "batas disimpan";
  } catch (err) {
    alert("Gagal menyimpan: " + err.message);
  }
});
$("taskcancel").addEventListener("click", () => $("taskdlg").close());
$("taskform").addEventListener("submit", submitTask);
$("taskform").addEventListener("change", (e) => { if (e.target.name === "verify") e.target.dataset.touched = "1"; if (e.target.name === "repo") delete $("taskform").elements.verify.dataset.touched; syncTask(); });
$("taskform").elements.verify.addEventListener("input", (e) => { e.target.dataset.touched = "1"; syncTask(); });
$("cancel").addEventListener("click", () => $("dlg").close());
$("roleform").addEventListener("submit", submitForm);
show(location.hash === "#peran" ? "roles" : location.hash === "#skill" ? "skills" : "runs");
// Polling tiap 2 detik selama tab terlihat. Server membalas {same:true} kalau tak ada yang berubah, jadi murah.
setInterval(() => { if (!document.hidden) tick(); }, 2000);
document.addEventListener("visibilitychange", () => { if (!document.hidden) tick(); });
try { $("office-box").open = localStorage.getItem("tim-ai-office") === "open"; } catch (e) { /* tanpa penyimpanan: tertutup */ }
$("office-box").addEventListener("toggle", () => {
  try { localStorage.setItem("tim-ai-office", $("office-box").open ? "open" : ""); } catch (e) { /* abaikan */ }
  if ($("office-box").open) drawRunWires();
});
$("refresh").addEventListener("click", () => view === "skills" ? loadSkills() : tick());
