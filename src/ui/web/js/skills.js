// Halaman Skill: katalog dan pencarian.
let skillItems = [];
function renderSkills() {
  const query = $("skill-search").value.trim().toLowerCase();
  const rows = skillItems.filter((item) => [item.id, item.name, item.description, item.source].some((value) => value.toLowerCase().includes(query)));
  $("skill-list").replaceChildren(...rows.map((item) => {
    const content = h("div");
    const preview = h("div", { class: "skill-preview" }, h("p", { class: "small muted mono" }, item.path), content);
    const details = h("details", {},
      h("summary", {}, h("b", {}, item.name), item.name !== item.id ? h("code", {}, " · " + item.id) : null,
        h("span", { class: "small muted" }, " · " + (item.available ? item.source : "Berkas belum tersedia")),
        item.description ? h("span", { class: "skill-desc muted small" }, item.description) : null),
      preview);
    let pending = false;
    if (item.available) details.addEventListener("toggle", async () => {
      if (!details.open || pending || content.firstElementChild?.tagName === "PRE") return;
      pending = true;
      content.replaceChildren(h("p", { class: "small muted", role: "status" }, "Memuat panduan…"));
      try {
        const body = await api("/api/skills/" + encodeURIComponent(item.id));
        content.replaceChildren(h("pre", { tabindex: "0", "aria-label": item.name }, body));
      } catch (err) {
        content.replaceChildren(h("p", { class: "small", role: "status" }, err.message));
      } finally {
        pending = false;
      }
    });
    return details;
  }));
  if (!rows.length) $("skill-list").append(h("p", { class: "empty" }, query ? "Tidak ada skill yang cocok." : "Belum ada skill dalam katalog."));
}

async function loadSkills() {
  $("skill-search").disabled = true;
  try {
    skillItems = await api("/api/skills");
    renderSkills();
  } catch (err) {
    const message = err.message === "404" ? "Mulai ulang tim-ai ui untuk membuka katalog skill." : err.message;
    $("skill-list").replaceChildren(h("p", { class: "error", role: "alert" }, message));
  } finally {
    $("skill-search").disabled = false;
  }
}

