// Dasar bersama: pembuat elemen h(), konstanta tahap/peran/status, panggilan API, tema.
// Semua berkas js/ dirangkai jadi SATU skrip dengan urutan di src/ui/mod.rs (JS), jadi fungsi bisa saling panggil.
const $ = (id) => document.getElementById(id);
const h = (tag, attrs, ...kids) => {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === "class") el.className = v; else if (k.startsWith("on")) el.addEventListener(k.slice(2), v); else el.setAttribute(k, v === true ? "" : v);
  }
  for (const kid of kids.flat()) if (kid != null && kid !== false) el.append(kid.nodeType ? kid : document.createTextNode(String(kid)));
  return el;
};

const CORE = ["implementer"];
const STAGES = { run: ["product", "architecture", "design", "plan", "critique", "approve", "implement", "qa", "verify", "review", "audit", "summary"], plan: ["product", "architecture", "design", "plan", "critique", "summary"], review: ["verify", "review", "summary"], audit: ["verify", "audit", "summary"] };
const LABEL = { product: "Prioritas", architecture: "Arsitektur", design: "Desain", plan: "Rencana", critique: "Kritik", approve: "Persetujuan", implement: "Kode", qa: "QA", verify: "Verifikasi", review: "Review", audit: "Audit", summary: "Ringkasan" };
const STAGE_KINDS = { product: ["product"], architecture: ["architect"], design: ["designer"], plan: [], critique: ["critic"], implement: ["implementer", "backend", "mobile", "web"], qa: ["qa"], review: ["tech_lead", "reviewer", "designer"], audit: ["auditor", "security", "fixer"] };
const OFFICE_SERVICES = { "@verify": "DevOps", "@audit": "Audit otomatis" };
const TEAM_ACTION = { ask: "bertanya", answer: "menjawab", decide: "memutuskan", escalate: "butuh keputusan", owner: "memberi arahan",
  brief: "meneruskan brief", assign: "membagikan tugas", validate: "meneruskan hasil cek" };
const KIND = {
  product: { label: "Product Manager", what: "Menentukan prioritas, cakupan, dan kriteria selesai." },
  architect: { label: "Arsitek", what: "Menentukan batas komponen saat beberapa komponen, API, atau database berubah." },
  designer: { label: "Desainer", what: "Menyusun alur layar dan memeriksa hasil implementasi UI." },
  qa: { label: "QA", what: "Menulis dan menjalankan tes, lalu melaporkan hasil ke Tech Lead." },
  backend: { label: "Backend", what: "Mengerjakan kode API dan database di repo backend." },
  mobile: { label: "Mobile", what: "Mengerjakan fitur Flutter di repo mobile." },
  web: { label: "Web", what: "Mengerjakan fitur web di repo web." },
  tech_lead: { label: "Tech Lead", what: "Memeriksa hasil semua peran dan menentukan siapa yang memperbaiki temuan." },
  implementer: { label: "Implementer", verb: "menulis kode", what: "Menulis kode sesuai rencana. Kalau bertemu pilihan yang tidak diatur rencana, ia bertanya ke PM atau rekan." },
  reviewer: { label: "Reviewer", verb: "memeriksa perubahan", what: "Menilai diff dan hasil verifikasi. Reviewer tambahan jalan bersamaan dan temuannya digabung. Baca-saja." },
  critic: { label: "Kritikus rencana", verb: "mengkritik rencana", what: "Membaca draf rencana sebelum kode ditulis. Kalau ada masalah serius, PM menulis rencana final. Baca-saja." },
  auditor: { label: "Auditor", verb: "mengaudit hasil akhir", what: "Setelah cek otomatis (universal dan per stack) jalan, memetakan kriteria selesai ke bukti dan menafsirkan cek yang gagal atau perlu dilihat. Dipanggil hanya kalau perlu (atau selalu, sesuai audit_llm). Baca-saja." },
  security: { label: "Pemeriksa keamanan", verb: "memeriksa keamanan perubahan", what: "Mencari kelemahan keamanan di kode baru (hak akses, injeksi, data sensitif, upload, konfigurasi) dengan panduan skill security-audit. Berjalan hanya kalau perubahan menyentuh area sensitif (atau security_ai = always). Temuan blocker dikembalikan ke kamu. Baca-saja." },
  fixer: { label: "Perbaikan audit", verb: "memperbaiki temuan audit", what: "Satu-satunya yang boleh menulis sesudah audit. Hanya mengubah temuan auditor, lalu verifikasi diulang tanpa review ulang." },
};
const STATUS = {
  running: "berjalan", done: "selesai", waiting_manual: "menunggu pekerjaan manual", waiting_approval: "menunggu persetujuanmu",
  waiting_decision: "menunggu keputusanmu", needs_attention: "perlu dicek", blocked: "terblokir", error: "galat",
  aborted: "dihentikan", cancelled: "dibatalkan", refused: "ditolak",
};
const WAITING = ["waiting_manual", "waiting_approval", "waiting_decision"];
const TABS = [
  ["pm-report.md", "Laporan PM"], ["summary.md", "Ringkasan"], ["plan.json", "Rencana"], ["product.json", "Prioritas"], ["arsitektur.json", "Arsitektur"], ["desain.json", "Desain"],
  ["contract.json", "Kontrak API"], ["contract-check.json", "Cek API"], ["database.log", "Cek database"],
  ["critique.json", "Kritik"], ["implement.json", "Kode"], ["qa.json", "QA"], ["verify.log", "Verifikasi"],
  ["team.json", "Papan tim"], ["design-review.json", "Review desain"], ["review.json", "Review"], ["audit.json", "Audit"], ["audit-fix.json", "Perbaikan audit"],
  ["decisions.md", "Keputusan"], ["diff.patch", "Diff"], ["context.md", "Konteks"], ["_state", "State"],
];
// Baca id dari alamat sebelum show("runs") menulis ulang hash, supaya link run dan reload membuka run yang sama.
let current = location.hash.startsWith("#run=") ? decodeURIComponent(location.hash.slice(5)) : null, tab = null, data = null, fileView = null, view = "runs", roleData = null;

const kindOf = (s, role) => (CORE.includes(role) ? role : ((s.roles || {})[role] || {}).kind || "reviewer");
const roleName = (r, info) => (info && info.label) || (KIND[r] && KIND[r].label) || r;
// Merah hanya untuk run yang berhenti di tengah dan menunggu kamu. Run yang sudah selesai
// dengan catatan (perlu dicek, terblokir) memakai tinta biasa supaya merah tetap berarti "sekarang".
function tone(status, stage) {
  if (status === "done") return "ok";
  if (status === "running") return "run";
  if (status === "cancelled" || !status || status === "?") return "off";
  return stage === "done" ? "note" : "attn";
}
const statusWord = (s, stage) => h("span", { class: "st " + tone(s, stage) }, STATUS[s] || s || "?");
const fmtTokens = (n) => (n >= 1e6 ? (n / 1e6).toFixed(1) + " jt" : n >= 1000 ? (n / 1000).toFixed(1) + " rb" : String(n || 0));
const parseTs = (ts) => Date.parse((ts || "").replace(/([+-]\d\d)(\d\d)$/, "$1:$2"));
function elapsed(ts) {
  const sec = Math.max(0, Math.round((Date.now() - parseTs(ts)) / 1000));
  return Number.isNaN(sec) ? "" : `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;
}
const clock = (ts) => h("span", { class: "clock", "data-since": ts }, elapsed(ts));
setInterval(() => { for (const el of document.querySelectorAll("[data-since]")) el.textContent = elapsed(el.dataset.since); }, 1000);
const hhmm = (ts) => (ts || "").slice(11, 16);
function whenOf(id) {
  const m = /^(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})/.exec(id || "");
  if (!m) return "";
  return new Date(+m[1], m[2] - 1, +m[3]).toLocaleDateString("id-ID", { day: "numeric", month: "short" }) + " " + m[4] + ":" + m[5];
}
async function api(path, opts) {
  const r = await fetch(path, opts);
  const body = (r.headers.get("Content-Type") || "").includes("json") ? await r.json() : await r.text();
  if (!r.ok) throw new Error((body && body.error) || r.status);
  return body;
}
const postJson = (path, body) => api(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

// ---------- Tema ----------
function applyTheme(t) {
  if (t) document.documentElement.setAttribute("data-theme", t); else document.documentElement.removeAttribute("data-theme");
}
try { applyTheme(localStorage.getItem("tim-ai-theme")); } catch (e) { /* tanpa penyimpanan, ikut sistem */ }
$("theme").addEventListener("click", () => {
  const dark = document.documentElement.getAttribute("data-theme") === "dark" || (!document.documentElement.hasAttribute("data-theme") && matchMedia("(prefers-color-scheme: dark)").matches);
  const next = dark ? "light" : "dark";
  applyTheme(next);
  try { localStorage.setItem("tim-ai-theme", next); } catch (e) { /* abaikan */ }
});

