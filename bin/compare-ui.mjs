#!/usr/bin/env node
// compare-ui: bandingkan HASIL RENDER halaman prototype (HTML statis) dengan web (Next dev), bukan kodenya.
// Pakai:  node bin/compare-ui.mjs [halaman ...] [--mobile] [--main] [--all]
//         halaman: profil, profil-edit, pengaturan, data-cv, lowongan, lowongan-baru, proyek, proyek-baru. Tanpa argumen: baca env COMPARE_PAGES (mis. "profil,pengaturan"); kalau kosong, dilewati (exit 0).
//         Dipasang sebagai perintah verify di config.toml; `alumni --ui profil,pengaturan` mengisi COMPARE_PAGES.
// Cakupan: seluruh halaman, dilaporkan terpisah: SHELL (sidebar, header) dan ISI (<main>). --main atau COMPARE_SCOPE=main hanya memeriksa ISI.
// Teks yang hanya ada di satu sisi: data contoh (di web = muncul di respons API halaman; di prototype = tidak ada di HTML tetap) diabaikan otomatis,
//         sisanya ("nyata") menggagalkan verify, kecuali cocok dengan daftar abaikan Key di bin/compare-ui.ignore.json.
// Keluar: exit 1 kalau ada elemen yang gayanya berbeda (padding, font, warna, radius, shadow, di atas toleransi 0,6px), ada elemen yang tata letaknya
//         (lebar, tinggi, posisi x) beda lebih dari COMPARE_LAYOUT_MAX px (bawaan 100; 'off' = hanya informasi), ada teks nyata yang hanya di satu sisi, atau web dialihkan; selain itu 0.
//         Selisih tata letak di bawah ambang, tinggi halaman, dan persen piksel hanya informasi.
// Laporan lengkap dan gambar selisih di $OUT (bawaan /tmp/compare-ui); layar hanya memuat ringkasannya karena verify.log dipotong 3000 karakter terakhir.
// Server (prototype :8790, web :3000) dinyalakan sendiri kalau belum jalan, lalu dimatikan lagi.
// Login web memakai akun dev dari _dev-stub.ts repo web; login prototype lewat DB.akun.masuk dengan akun yang sama.
import { createRequire } from 'node:module';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const UDINUS = path.join(os.homedir(), 'Documents/Udinus/Semester 5');
const WEB = process.env.WEB_REPO || path.join(UDINUS, 'alumni-bengkod-web');
const PROTO = process.env.PROTO_REPO || path.join(UDINUS, 'alumni-bengkod-prototype');
let WEB_URL = process.env.WEB_URL || 'http://127.0.0.1:3000'; // kalau `next dev` Key sudah jalan di localhost:3000, dipakai itu (lihat main)
const PROTO_URL = process.env.PROTO_URL || 'http://127.0.0.1:8790';
const OUT = process.env.OUT || path.join(os.tmpdir(), 'compare-ui');
// Selisih tata letak (lebar, tinggi, atau posisi x) di atas ambang ini menggagalkan verify. Ubah lewat COMPARE_LAYOUT_MAX=<px>, atau 'off' untuk hanya informasi.
const LAYOUT_MAX = process.env.COMPARE_LAYOUT_MAX === 'off' ? Infinity : Number(process.env.COMPARE_LAYOUT_MAX || 100);
// nama: [path prototype, path web]
const PAGES = {
  profil: ['/alumni/profil.html', '/alumni/profil'], 'profil-edit': ['/alumni/edit-profil.html', '/alumni/profil/edit'], pengaturan: ['/alumni/pengaturan.html', '/alumni/pengaturan'],
  'data-cv': ['/alumni/data-cv.html', '/alumni/data-cv'], lowongan: ['/alumni/lowongan.html', '/alumni/lowongan'], 'lowongan-baru': ['/alumni/bagikan-lowongan.html', '/alumni/lowongan/baru'],
  proyek: ['/alumni/proyek.html', '/alumni/proyek'], 'proyek-baru': ['/alumni/lempar-proyek.html', '/alumni/proyek/baru'],
};
// Teks yang sengaja dibiarkan beda (data contoh, hal yang hanya ada di prototype): {"*": [regex], "<halaman>": [regex]} dicocokkan ke teks huruf kecil. Diisi Key, bukan agen.
const IGNORE_FILE = process.env.COMPARE_IGNORE || path.join(path.dirname(fileURLToPath(import.meta.url)), 'compare-ui.ignore.json');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const alive = async (url) => { try { return (await fetch(url)).status < 500; } catch { return false; } };
const kill = (p) => { try { process.kill(-p.pid, 'SIGTERM'); } catch { /* sudah mati */ } };
const started = [];
async function ensure(url, probe, cmd, args, opts) {
  if (await alive(url + probe)) return;
  const p = spawn(cmd, args, { ...opts, detached: true, stdio: 'ignore' });
  started.push(p);
  for (let i = 0; i < 240; i++) { if (await alive(url + probe)) return; await sleep(500); }
  throw new Error('server tidak naik: ' + url);
}
process.on('exit', () => started.forEach(kill));
for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => process.exit(130));

// Akun alumni yang sudah selesai tracer, dibaca dari stub dev repo web (tidak disalin ke mana pun).
function devAccount() {
  const src = fs.readFileSync(path.join(WEB, 'src/app/api/v1/auth/_dev-stub.ts'), 'utf8');
  const re = /'([^']+)':\s*\{\s*password:\s*'([^']*)',\s*user:\s*\{[^}]*?role:\s*'(\w+)',\s*hasCompletedTracer:\s*(true|false)/g;
  for (const [, email, password, role, done] of src.matchAll(re)) if (role === 'alumni' && done === 'true') return { email, password };
  throw new Error('tidak ada akun alumni dengan tracer selesai di _dev-stub.ts');
}

// Dijalankan di dalam halaman: daftar elemen yang punya teks sendiri sendiri beserta gaya hasil render.
const EXTRACT = () => {
  const PROPS = ['fontSize', 'fontWeight', 'lineHeight', 'letterSpacing', 'color', 'backgroundColor', 'borderRadius', 'borderTopWidth', 'borderTopColor',
    'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft', 'boxShadow', 'textTransform'];
  const COLORS = ['color', 'backgroundColor', 'borderTopColor'];
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  const rgb = (c) => { ctx.clearRect(0, 0, 1, 1); ctx.fillStyle = '#000'; ctx.fillStyle = c; ctx.fillRect(0, 0, 1, 1); const d = ctx.getImageData(0, 0, 1, 1).data; return `rgba(${d[0]},${d[1]},${d[2]},${(d[3] / 255).toFixed(2)})`; };
  const out = [];
  const mainEl = document.querySelector('main'), mainLeft = mainEl ? mainEl.getBoundingClientRect().left : 0;
  for (const el of document.body.querySelectorAll('*')) {
    if (['SCRIPT', 'STYLE', 'NOSCRIPT'].includes(el.tagName)) continue;
    const own = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent).join(' ').replace(/\s+/g, ' ').trim();
    if (!own) continue;
    const r = el.getBoundingClientRect(), cs = getComputedStyle(el);
    // Elemen tak terlihat (sr-only berukuran 1x1, display:none, visibility:hidden) tidak ikut: tidak ada tampilan yang bisa dibandingkan.
    if (r.width <= 1 || r.height <= 1 || cs.visibility === 'hidden') continue;
    const st = {};
    for (const p of PROPS) st[p] = COLORS.includes(p) ? rgb(cs[p]) : cs[p];
    st.fontFamily = cs.fontFamily.split(',')[0].replace(/["']/g, '').trim().toLowerCase();
    if (parseFloat(cs.borderTopWidth) === 0) st.borderTopColor = '-'; // tanpa border, warnanya tidak berarti
    // region: 'isi' = di dalam <main>, 'shell' = sidebar dan header. x isi dihitung dari tepi kiri <main> supaya kolom yang bergeser kelihatan.
    const inMain = !!mainEl && mainEl.contains(el);
    out.push({ region: inMain ? 'isi' : 'shell', key: own.toLowerCase().slice(0, 80), tag: el.tagName.toLowerCase(), st, w: Math.round(r.width), h: Math.round(r.height), x: Math.round(r.left - (inMain ? mainLeft : 0)) });
  }
  return out;
};

// Data profil di prototype tertanam di komponen Alpine halaman profil.html. Dibaca dari sana, lalu dipetakan ke OwnProfile web.
async function prototypeData(ctx) {
  const page = await ctx.newPage();
  await page.goto(PROTO_URL + PAGES.profil[0], { timeout: 120000 });
  await page.waitForFunction(() => window.Alpine && document.querySelector('[x-data^="alumniProfileApp"]')?._x_dataStack, null, { timeout: 30000 });
  const data = await page.evaluate(() => {
    const a = window.Alpine.$data(document.querySelector('[x-data^="alumniProfileApp"]'));
    return JSON.parse(JSON.stringify(Object.fromEntries(['profile', 'experiences', 'projects', 'skills', 'educations', 'certifications', 'organizations'].map((k) => [k, a[k]]))));
  });
  await page.close();
  return data;
}

// ponytail: pemetaan pendekatan. Bidang prototype yang tidak punya padanan di model web (nilai IPK, tag pendidikan, ID sertifikat, tautan sertifikat,
// level skill, lokasi/tipe pekerjaan) tidak dikirim, jadi muncul di laporan sebagai "Hanya di prototype": itu selisih isi yang nyata, bukan galat skrip.
function toOwnProfile(d) {
  const { profile: p } = d, yr = (s) => Number(String(s).match(/\d{4}/)?.[0]) || 2026;
  const entry = (pre, list, title, sub, per) => list.map((x, i) => ({ id: `${pre}-${i + 1}`, title: title(x), subtitle: sub(x), period: per(x) }));
  const isIntern = (e) => /magang/i.test(e.type);
  return {
    id: 'usr-alumni-01', name: p.name, email: p.email, nim: p.nim, role: 'alumni', avatarUrl: p.avatarUrl || null,
    entryYear: Number(p.entryYear), graduationYear: Number(p.gradYear), bio: p.about, cityDomicile: p.city, whatsappNumber: p.whatsapp,
    linkedinUrl: p.linkedin, githubUrl: p.github, skills: d.skills.map((s) => s.name),
    tracer: { careerStatus: 'Bekerja Full Time', updatedAt: '2026-11-20', job: { companyName: p.companyName, jobTitle: p.jobTitle }, furtherStudy: null, sideJob: null },
    portfolio: d.projects.map((x, i) => ({ id: `pf-${i + 1}`, title: x.title, role: '-', year: yr(x.period), techStack: x.tags, url: x.linkUrl, description: x.desc, source: 'project' })),
    cvHistory: {
      academic: entry('ac', d.educations, (e) => e.name, (e) => e.major, (e) => e.period),
      job: entry('jb', d.experiences.filter((e) => !isIntern(e)), (e) => e.place, (e) => e.title, (e) => e.period),
      internship: entry('in', d.experiences.filter(isIntern), (e) => e.place, (e) => e.title, (e) => e.period),
      organization: entry('og', d.organizations, (o) => o.name, (o) => o.role, (o) => o.period),
      award: [], course: entry('cs', d.certifications, (c) => c.name, (c) => c.issuer, (c) => c.date), skill: [],
    },
  };
}

// Bentuk CvData (GET /alumni/me/cv) dari data prototype, pemetaan pendekatan seperti toOwnProfile.
function toCvData(d) {
  const yr = (s) => Number(String(s).match(/\d{4}/)?.[0]) || null;
  const span = (s) => String(s || '').split(/\s+[–-]\s+/);
  const work = (pre) => (e, i) => { const [a, b] = span(e.period); return { id: `${pre}-${i + 1}`, company: e.place, position: e.title, startPeriod: a || null, endPeriod: b || null, city: e.location || null, country: null, notes: e.note || null }; };
  const isIntern = (e) => /magang/i.test(e.type);
  return {
    academic: d.educations.map((e, i) => { const [a, b] = span(e.period); return { id: `ac-${i + 1}`, university: e.name, major: e.major, gpa: Number(String(e.grade).match(/IPK\s*([\d.]+)/)?.[1]) || null, entryYear: yr(a), graduationYear: yr(b), city: null, country: null, notes: e.grade }; }),
    job: d.experiences.filter((e) => !isIntern(e)).map(work('jb')),
    project: d.projects.map((x, i) => ({ id: `pf-${i + 1}`, title: x.title, role: null, year: yr(x.period), techStack: x.tags, url: x.linkUrl, description: x.desc, source: 'project', publicationStatus: null, publicationUrl: null })),
    internship: d.experiences.filter(isIntern).map(work('in')),
    organization: d.organizations.map((o, i) => { const [a, b] = span(o.period); return { id: `og-${i + 1}`, name: o.name, position: o.role, startPeriod: a || null, endPeriod: b || null, city: null, country: null, notes: o.desc }; }),
    award: [], skill: [],
    course: d.certifications.map((c, i) => ({ id: `cs-${i + 1}`, trainingName: c.name, institution: c.issuer, level: null, year: yr(c.date) })),
  };
}

// Cegat respons API di browser web: halaman web menampilkan orang yang sama dengan prototype. Repo web tidak diubah.
async function syncData(ctx, fixture, cv) {
  await ctx.route('**/api/v1/alumni/me/cv', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: cv }) : route.fallback()));
  await ctx.route('**/api/v1/alumni/me/profile', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: fixture }) : route.fallback()));
  await ctx.route('**/api/v1/auth/me', async (route) => {
    const res = await route.fetch(), body = await res.json();
    await route.fulfill({ response: res, json: { ...body, name: fixture.name, email: fixture.email } });
  });
}

const num = (v) => String(v).replace(/-?\d+(\.\d+)?/g, (m) => Number(m).toFixed(1));
const PX = /^-?\d+(\.\d+)?px$/;
// Nilai px dianggap sama kalau selisihnya di bawah 0,6px (pembulatan browser); selain itu bandingkan teksnya.
// Sudut bulat penuh (50% atau px sangat besar seperti rounded-full 3.35544e+07px) tampil sama, jadi dianggap sama.
const pill = (v) => v === '50%' || (/px$/.test(v) && parseFloat(v) >= 1000);
const same = (a, b) => (pill(a) && pill(b) ? true : PX.test(a) && PX.test(b) ? Math.abs(parseFloat(a) - parseFloat(b)) <= 0.6 : num(a) === num(b));
const group = (list) => { const m = new Map(); for (const e of list) m.set(e.key, [...(m.get(e.key) || []), e]); return m; };

// Teks tanpa tag HTML, huruf kecil, spasi dirapikan: bahan menentukan apakah teks prototype itu markup tetap atau dirender dari data.
const plain = (html) => html.replace(/<(script|style)[\s\S]*?<\/\1>/gi, ' ').replace(/<[^>]+>/g, ' ').replace(/&nbsp;/g, ' ').replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>')
  .replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/\s+/g, ' ').toLowerCase();
const strings = (v, out = new Set()) => {
  if (typeof v === 'string') { const s = v.replace(/\s+/g, ' ').trim().toLowerCase(); if (s.length >= 3) out.add(s); } else if (v && typeof v === 'object') for (const x of Object.values(v)) strings(x, out);
  return out;
};
// Teks web dianggap data kalau muncul sebagai isi respons API halaman itu.
const isDataWeb = (set, key) => { for (const s of set) if (s === key || (key.length >= 6 && s.includes(key)) || (s.length >= 6 && key.includes(s))) return true; return false; };
// Bagi teks yang hanya ada di satu sisi: diabaikan Key (manual), data contoh (otomatis), atau nyata (menggagalkan verify).
function classify(items, isData, patterns) {
  const out = { real: [], data: [], manual: [] };
  for (const o of items) (patterns.some((re) => re.test(o.key)) ? out.manual : isData(o.key) ? out.data : out.real).push(o);
  return out;
}
function ignorePatterns(file, page) {
  let j = {};
  try { j = JSON.parse(fs.readFileSync(file, 'utf8')); } catch { /* tanpa berkas: tidak ada yang diabaikan */ }
  return [...(j['*'] || []), ...(j[page] || [])].map((s) => new RegExp(s, 'i'));
}

function compare(a, b, layoutMax = Infinity) {
  const ga = group(a), gb = group(b), only = { proto: [], web: [] }, styles = [], sizes = [];
  let matched = 0;
  for (const [key, la] of ga) {
    const lb = gb.get(key) || [];
    la.forEach((ea, i) => {
      const eb = lb[i];
      if (!eb) return only.proto.push({ key, text: `"${key}" <${ea.tag}>` });
      matched++;
      const diffs = Object.keys(ea.st).filter((p) => !same(ea.st[p], eb.st[p])).map((p) => `${p}: ${ea.st[p]} → ${eb.st[p]}`);
      if (diffs.length) styles.push(`"${key}" <${ea.tag}>: ${diffs.join('; ')}`);
      const mag = Math.max(Math.abs(ea.w - eb.w), Math.abs(ea.h - eb.h), Math.abs((ea.x ?? 0) - (eb.x ?? 0)));
      if (mag > 2) sizes.push({ mag, text: `Δ${mag}px "${key}" <${ea.tag}>: ${ea.w}x${ea.h} di x=${ea.x ?? 0} → ${eb.w}x${eb.h} di x=${eb.x ?? 0}` });
    });
  }
  for (const [key, lb] of gb) lb.slice((ga.get(key) || []).length).forEach((e) => only.web.push({ key, text: `"${key}" <${e.tag}>` }));
  sizes.sort((p, q) => q.mag - p.mag); // selisih tata letak terbesar dulu
  return { matched, only, styles, sizes: sizes.map((s) => s.text), maxLayout: sizes[0]?.mag ?? 0, over: sizes.filter((s) => s.mag > layoutMax).length };
}

async function pixelDiff(context, a, b) {
  const page = await context.newPage();
  try {
    return await page.evaluate(async ([pa, pb]) => {
      const load = (s) => new Promise((res) => { const i = new Image(); i.onload = () => res(i); i.src = 'data:image/png;base64,' + s; });
      const [ia, ib] = await Promise.all([load(pa), load(pb)]);
      const w = Math.min(ia.width, ib.width), h = Math.min(ia.height, ib.height);
      const data = (i) => { const c = document.createElement('canvas'); c.width = w; c.height = h; const x = c.getContext('2d'); x.drawImage(i, 0, 0); return x.getImageData(0, 0, w, h); };
      const da = data(ia), db = data(ib), out = new ImageData(w, h);
      let n = 0;
      for (let i = 0; i < da.data.length; i += 4) {
        const d = Math.abs(da.data[i] - db.data[i]) + Math.abs(da.data[i + 1] - db.data[i + 1]) + Math.abs(da.data[i + 2] - db.data[i + 2]);
        const g = 255 - (255 - (da.data[i] + da.data[i + 1] + da.data[i + 2]) / 3) * 0.25;
        if (d > 48) { n++; out.data.set([255, 0, 0, 255], i); } else out.data.set([g, g, g, 255], i);
      }
      const c = document.createElement('canvas'); c.width = w; c.height = h; c.getContext('2d').putImageData(out, 0, 0);
      return { n, w, h, hp: ia.height, hw: ib.height, png: c.toDataURL('image/png').split(',')[1] };
    }, [a.toString('base64'), b.toString('base64')]);
  } finally { await page.close(); }
}

const FREEZE = '*,*::before,*::after{animation:none!important;transition:none!important;caret-color:transparent!important;scroll-behavior:auto!important}nextjs-portal{display:none!important}';
async function settle(page) {
  await page.waitForLoadState('networkidle', { timeout: 60000 }).catch(() => {});
  await page.addStyleTag({ content: FREEZE });
  await page.evaluate(() => document.fonts.ready);
  await sleep(600);
}

async function main() {
  const args = process.argv.slice(2), mobile = args.includes('--mobile');
  const scope = args.includes('--main') || process.env.COMPARE_SCOPE === 'main' ? 'main' : 'all'; // all: sidebar dan header ikut, main: hanya isi halaman
  const fromEnv = (process.env.COMPARE_PAGES || '').split(',').map((s) => s.trim()).filter(Boolean);
  const names = args.filter((a) => !a.startsWith('--')), pick = args.includes('--all') ? Object.keys(PAGES) : names.length ? names : fromEnv;
  for (const n of pick) if (!PAGES[n]) { console.error(`halaman tidak dikenal: ${n} (pilihan: ${Object.keys(PAGES).join(', ')})`); process.exit(2); }
  if (!pick.length) { console.log('compare-ui dilewati: tidak ada halaman (isi COMPARE_PAGES atau jalankan alumni --ui profil).'); process.exit(0); }
  const { chromium } = createRequire(path.join(WEB, 'package.json'))('playwright');
  const view = mobile ? { width: 390, height: 844 } : { width: 1280, height: 800 };
  fs.mkdirSync(OUT, { recursive: true });

  // Server dev Key biasanya jalan lewat `npm run dev` dengan API di http://localhost:3000: alamat halaman harus sama (host beda = cookie dan API gagal).
  if (!process.env.WEB_URL && (await alive('http://localhost:3000/login'))) WEB_URL = 'http://localhost:3000';
  const api = `${WEB_URL}/api/v1`;
  await Promise.all([
    ensure(PROTO_URL, '/login.html', 'python3', ['-m', 'http.server', new URL(PROTO_URL).port, '--bind', '127.0.0.1', '--directory', PROTO]),
    ensure(WEB_URL, '/login', path.join(WEB, 'node_modules/.bin/next'), ['dev', '-p', new URL(WEB_URL).port, '-H', '127.0.0.1'],
      { cwd: WEB, env: { ...process.env, NEXT_PUBLIC_API_BASE_URL: api, API_INTERNAL_BASE_URL: api, SESSION_COOKIE_NAME: 'bengkod_session' } }),
  ]);

  const browser = await chromium.launch({ channel: 'chrome' });
  const acc = devAccount();
  const cw = await browser.newContext({ viewport: view });
  const cp = await browser.newContext({ viewport: view });
  const login = await cw.request.post(`${WEB_URL}/api/v1/auth/login`, { data: acc });
  if (!login.ok()) throw new Error(`login web gagal (${login.status()})`);
  const pl = await cp.newPage();
  await pl.goto(`${PROTO_URL}/login.html`);
  const ok = await pl.evaluate(({ email, password }) => !!(window.DB && window.DB.akun.masuk(email, password).ok), acc);
  if (!ok) throw new Error('login prototype gagal: akun dev web tidak dikenali oleh DB.akun.masuk');
  await pl.close();
  const proto = await prototypeData(cp), fixture = toOwnProfile(proto);
  await syncData(cw, fixture, toCvData(proto));
  // Nama di header web dirender di server dari sesi (tidak bisa dicegat di browser): ganti teksnya setelah halaman siap.
  const who = (await login.json()), ini = (n) => n.split(/\s+/).slice(0, 2).map((w) => w[0]).join('').toUpperCase();
  const swap = { [who.name]: fixture.name, [ini(who.name)]: ini(fixture.name), [who.email]: fixture.email };

  let bad = 0;
  for (const name of pick) {
    const [pp, pw] = PAGES[name];
    const [ppage, wpage] = [await cp.newPage(), await cw.newPage()];
    const apiText = new Set(); // semua teks dari respons API web: yang muncul di sini dianggap data contoh
    wpage.on('response', async (res) => {
      try { if (res.url().includes('/api/v1/') && (res.headers()['content-type'] || '').includes('json')) strings(await res.json(), apiText); } catch { /* bukan JSON */ }
    });
    await Promise.all([ppage.goto(PROTO_URL + pp, { timeout: 120000 }), wpage.goto(WEB_URL + pw, { timeout: 120000 })]);
    await Promise.all([settle(ppage), settle(wpage)]);
    await wpage.evaluate((m) => {
      const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      for (let n = w.nextNode(); n; n = w.nextNode()) { const t = n.textContent.trim(); if (m[t]) n.textContent = m[t]; }
    }, swap);
    const gone = new URL(wpage.url()).pathname !== pw ? `web dialihkan ke ${new URL(wpage.url()).pathname}` : '';
    const [ea, eb] = await Promise.all([ppage.evaluate(EXTRACT), wpage.evaluate(EXTRACT)]);
    const [sa, sb] = await Promise.all([ppage.screenshot({ fullPage: true }), wpage.screenshot({ fullPage: true })]);
    const px = await pixelDiff(cw, sa, sb);
    const png = path.join(OUT, `${name}-${mobile ? 'mobile' : 'desktop'}-diff.png`);
    fs.writeFileSync(png, Buffer.from(px.png, 'base64'));
    fs.writeFileSync(path.join(OUT, `${name}-prototype.png`), sa);
    fs.writeFileSync(path.join(OUT, `${name}-web.png`), sb);

    const rawProto = plain(await (await fetch(PROTO_URL + pp)).text()), patterns = ignorePatterns(IGNORE_FILE, name);
    const cut = (s) => (s.length > 170 ? s.slice(0, 167) + '...' : s);
    const part = (t, l, lim) => [`${t} (${l.length})`, ...l.slice(0, lim).map((x) => '  - ' + cut(x)), ...(l.length > lim ? [`  ... ${l.length - lim} lagi, lengkap di berkas laporan`] : [])];
    const report = path.join(OUT, `${name}-laporan.txt`);
    const h1 = (l) => (l.find((e) => e.tag === 'h1') || {}).key || '-';
    const full = [`\n== ${name} (${view.width}x${view.height}, ${scope === 'main' ? 'hanya <main>' : 'seluruh halaman'}) ==${gone ? '\n' + gone : ''}`], brief = [...full], sums = [];
    for (const g of scope === 'main' ? ['isi'] : ['shell', 'isi']) {
      const r = compare(ea.filter((e) => e.region === g), eb.filter((e) => e.region === g), LAYOUT_MAX);
      const op = classify(r.only.proto, (k) => !rawProto.includes(k), patterns), ow = classify(r.only.web, (k) => isDataWeb(apiText, k), patterns);
      const sec = (lim) => [`-- ${g === 'shell' ? 'SHELL (sidebar, header)' : 'ISI halaman (main)'}: prototype ${ea.filter((e) => e.region === g).length} elemen berteks, web ${eb.filter((e) => e.region === g).length}, cocok ${r.matched}`,
        ...part('Teks hanya di prototype (nyata)', op.real.map((o) => o.text), lim), ...part('Teks hanya di web (nyata)', ow.real.map((o) => o.text), lim),
        ...part('Selisih tata letak (ukuran, posisi x) >2px, terbesar dulu', r.sizes, lim + 2), ...part('Selisih gaya (prototype → web)', r.styles, lim * 2)];
      full.push(...sec(1e9), `Teks hanya di satu sisi yang dianggap data contoh: prototype ${op.data.length}, web ${ow.data.length}; diabaikan Key: ${op.manual.length + ow.manual.length}`);
      brief.push(...sec(4));
      sums.push(`RINGKASAN ${name} ${g.toUpperCase()}: ${r.styles.length} beda gaya, ${r.over} tata letak lewat batas ${LAYOUT_MAX}px (${r.sizes.length} beda >2px, terbesar Δ${r.maxLayout}px), ${op.real.length} teks nyata hanya di prototype, ${ow.real.length} hanya di web (semua HARUS 0); data contoh diabaikan: ${op.data.length + ow.data.length}`);
      if (r.styles.length || r.over || op.real.length || ow.real.length) bad = 1;
    }
    if (gone) bad = 1;
    const pct = (100 * px.n / (px.w * px.h)).toFixed(1);
    const page = `HALAMAN ${name}: tinggi ${px.hp} vs ${px.hw}px, piksel ${pct}% (informasi) | lengkap: ${report}`;
    if (!ea.some((e) => e.tag === 'h1') && !eb.some((e) => e.tag === 'h1')) brief.push('(tidak ada h1 di kedua sisi)'); else brief.push(`h1: prototype "${h1(ea)}", web "${h1(eb)}"`);
    fs.writeFileSync(report, [...full, ...sums, page].join('\n'));
    console.log([...brief, ...sums, page].join('\n'));
    await Promise.all([ppage.close(), wpage.close()]);
  }
  await browser.close();
  process.exit(bad);
}

export { compare, same, plain, strings, isDataWeb, classify };
if (process.argv[1] && import.meta.url === pathToFileURL(fs.realpathSync(process.argv[1])).href) {
  main().catch((e) => { console.error('compare-ui gagal: ' + e.message); process.exit(3); });
}
