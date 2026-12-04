// Cek kecil untuk logika murni compare-ui: jalankan `node --test tests/compare-ui.test.mjs`.
import assert from 'node:assert/strict';
import test from 'node:test';
import { classify, compare, isDataWeb, plain, same, strings } from '../bin/compare-ui.mjs';

const el = (key, st, w = 100, h = 20) => ({ key, tag: 'p', st, w, h });

test('same: px dalam 0,6 dianggap sama, lebih dari itu beda', () => {
  assert.ok(same('14px', '14.5px'));
  assert.ok(!same('14px', '15px'));
  assert.ok(same('rgba(0,0,0,1.00)', 'rgba(0,0,0,1.00)'));
  assert.ok(!same('normal', '-0.16px'));
  assert.ok(same('50%', '3.35544e+07px')); // lingkaran penuh: dua cara menulis yang sama
  assert.ok(!same('8px', '50%'));
});

test('compare: teks sama beda gaya, teks hanya di satu sisi, teks kembar dipasangkan berurutan', () => {
  const a = [el('halo', { fontSize: '14px' }), el('halo', { fontSize: '14px' }), el('hanya prototype', { fontSize: '14px' })];
  const b = [el('halo', { fontSize: '14px' }), el('halo', { fontSize: '16px' }), el('hanya web', { fontSize: '14px' })];
  const r = compare(a, b);
  assert.equal(r.matched, 2);
  assert.equal(r.styles.length, 1);
  assert.deepEqual(r.only.proto.map((o) => o.text), ['"hanya prototype" <p>']);
  assert.deepEqual(r.only.web.map((o) => o.text), ['"hanya web" <p>']);
});

test('compare: selisih tata letak (lebar dan posisi x) diurutkan dari yang terbesar dan tidak menggagalkan', () => {
  const a = [el('kecil', { fontSize: '14px' }, 100, 20), el('besar', { fontSize: '14px' }, 569, 22), el('geser', { fontSize: '14px' }, 100, 20)];
  const b = [el('kecil', { fontSize: '14px' }, 104, 20), el('besar', { fontSize: '14px' }, 914, 22), el('geser', { fontSize: '14px' }, 100, 20)];
  a[2].x = 0; b[2].x = 40;
  const r = compare(a, b);
  assert.equal(r.styles.length, 0);
  assert.equal(r.maxLayout, 345);
  assert.deepEqual(r.sizes.map((s) => s.split(' ')[0]), ['Δ345px', 'Δ40px', 'Δ4px']);
});

test('compare: ambang tata letak menghitung hanya selisih di atas batas', () => {
  const a = [el('kecil', { fontSize: '14px' }, 100, 20), el('besar', { fontSize: '14px' }, 569, 22)];
  const b = [el('kecil', { fontSize: '14px' }, 140, 20), el('besar', { fontSize: '14px' }, 914, 22)];
  assert.equal(compare(a, b, 100).over, 1); // hanya Δ345px
  assert.equal(compare(a, b, 30).over, 2); // Δ40px dan Δ345px
  assert.equal(compare(a, b).over, 0); // tanpa ambang (Infinity): hanya informasi
});

test('plain: tag, skrip, dan entitas dibuang, huruf kecil, spasi dirapikan', () => {
  assert.equal(plain('<p>Halo&nbsp;<b>Dunia</b> &amp; Kawan</p><script>var x="Rahasia";</script>'), ' halo dunia & kawan ');
});

test('isDataWeb: teks yang muncul di respons API dianggap data, label tetap tidak', () => {
  const set = strings({ nama: 'PT Nusantara Tech', status: 'aktif', list: [{ judul: 'Frontend Engineer (React / Next.js)' }] });
  assert.ok(isDataWeb(set, 'pt nusantara tech'));
  assert.ok(isDataWeb(set, 'frontend engineer (react / next.js)'));
  assert.ok(!isDataWeb(set, 'bagikan lowongan'));
});

test('classify: daftar abaikan Key menang, lalu data contoh, sisanya nyata', () => {
  const items = [{ key: '5', text: 'a' }, { key: 'aisha', text: 'b' }, { key: 'bagikan lowongan', text: 'c' }];
  const r = classify(items, (k) => k === 'aisha', [/^\d+$/]);
  assert.deepEqual([r.manual.length, r.data.length, r.real.map((o) => o.key)], [1, 1, ['bagikan lowongan']]);
});
