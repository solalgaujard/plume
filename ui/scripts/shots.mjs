#!/usr/bin/env node
/**
 * Screenshots of every page of the interface on the mock engine, in WebKit and Chromium, light and dark, small and
 * large window, three data sets, plus the scenarios and the board of the pill.
 *
 *   npm run shots                         # all, into ./shots
 *   SHOTS_DIR=/tmp/x npm run shots        # elsewhere
 *   NATIVE_DIR=/path/to/swift/snapshots   # also writes compare.html next to SHOTS_DIR, web beside native
 *   ONLY=home,history ENGINES=webkit THEMES=light SIZES=grande DATA=extreme npm run shots   # a subset
 *
 * Names follow the Swift snapshot (`Dictee --snapshot`): page_data_theme_size[_scenario]_engine.png,
 * so both can be paired. The `courant` data set stands opposite the Swift `reel` one.
 */
import { mkdirSync, writeFileSync, existsSync, readdirSync } from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { chromium, webkit } from 'playwright';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const out = resolve(process.env.SHOTS_DIR ?? join(root, 'shots'));
const native = process.env.NATIVE_DIR ? resolve(process.env.NATIVE_DIR) : null;
const list = (name, all) => (process.env[name] ? process.env[name].split(',') : all);

const PAGES = list('ONLY', ['home', 'history', 'dictionary', 'snippets', 'ai', 'improvement', 'settings', 'diagnostics']);
const DATA = list('DATA', ['courant', 'extreme', 'vide']);
const THEMES = list('THEMES', ['light', 'dark']);
const SIZES = { petite: { width: 820, height: 560 }, grande: { width: 1180, height: 780 } };
const SIZE_NAMES = list('SIZES', Object.keys(SIZES));
const ENGINES = list('ENGINES', ['webkit', 'chromium']);
const SCENARIOS = process.env.NO_SCENARIOS ? [] : [
  ['history', 'extreme', 'deplie'], ['history', 'extreme', 'copie'], ['history', 'extreme', 'edition'],
  ['history', 'courant', 'recherche'], ['history', 'extreme', 'sans-resultat'], ['dictionary', 'extreme', 'corrections'],
  ['ai', 'extreme', 'essai'], ['snippets', 'extreme', 'edition'], ['home', 'vide', 'installation'], ['settings', 'vide', 'installation'],
  ['diagnostics', 'extreme', 'copie'], ['home', 'extreme', 'message'],
];
const themeName = { light: 'clair', dark: 'sombre' };

mkdirSync(out, { recursive: true });
const server = await createServer({ root, logLevel: 'error', server: { port: 0, strictPort: false } });
await server.listen();
const base = server.resolvedUrls.local[0].replace(/\/$/, '');

const shots = [];
async function shoot(page, url, file) {
  await page.goto(url, { waitUntil: 'networkidle' });
  await page.evaluate(() => document.fonts.ready);
  await page.waitForSelector('#root > *');
  await page.waitForTimeout(250);
  await page.screenshot({ path: join(out, file) });
  shots.push(file);
}

for (const name of ENGINES) {
  const browser = await (name === 'webkit' ? webkit : chromium).launch();
  for (const sizeName of SIZE_NAMES) {
    for (const theme of THEMES) {
      const ctx = await browser.newContext({ viewport: SIZES[sizeName], deviceScaleFactor: 2, colorScheme: theme, reducedMotion: 'reduce', locale: 'fr-FR' });
      const page = await ctx.newPage();
      page.on('pageerror', (e) => console.error(`  page error (${name}): ${e.message}`));
      for (const data of DATA) {
        for (const p of PAGES) {
          await shoot(page, `${base}/?data=${data}&page=${p}`, `${p}_${data}_${themeName[theme]}_${sizeName}_${name}.png`);
        }
      }
      if (sizeName === 'grande') {
        for (const [p, data, scenario] of SCENARIOS) {
          if (!PAGES.includes(p)) continue;
          await shoot(page, `${base}/?data=${data}&page=${p}&scenario=${scenario}`, `${p}_${data}_${themeName[theme]}_grande_${scenario}_${name}.png`);
        }
      }
      await ctx.close();
    }
  }
  // The pill board: every state, light and dark backgrounds, without and with simulated glass.
  if (!process.env.ONLY || PAGES.includes('pastille')) {
    const ctx = await browser.newContext({ viewport: { width: 2000, height: 900 }, deviceScaleFactor: 2, reducedMotion: 'reduce' });
    const page = await ctx.newPage();
    await page.goto(`${base}/pill.html?board=1`, { waitUntil: 'networkidle' });
    await page.evaluate(() => document.fonts.ready);
    await page.waitForTimeout(300);
    await page.locator('.board').screenshot({ path: join(out, `pastille_${name}.png`) });
    shots.push(`pastille_${name}.png`);
    await ctx.close();
  }
  await browser.close();
}
await server.close();
console.log(`${shots.length} captures dans ${out}`);

// ─── Comparison page ─────────────────────────────────────────────────────────────────────────────────────────

if (native && existsSync(native)) {
  const nativeFiles = new Set(readdirSync(native));
  const target = join(dirname(out), 'compare.html');
  const rel = (p) => relative(dirname(target), p);
  const rows = [];
  const groups = new Map();
  // Every screenshot in the folder, not only this run's: a partial run (ONLY=…) keeps the full page.
  const all = readdirSync(out).filter((f) => f.endsWith('.png')).sort();
  for (const file of all.filter((f) => f.endsWith('_webkit.png'))) {
    const stem = basename(file, '_webkit.png');
    const swift = stem.replace(/_courant_/, '_reel_');
    const nativeName = stem.startsWith('pastille') ? 'pastille.png' : `${swift}.png`;
    const page = stem.split('_')[0];
    if (!groups.has(page)) groups.set(page, []);
    groups.get(page).push({
      stem,
      native: nativeFiles.has(nativeName) ? rel(join(native, nativeName)) : null,
      webkit: rel(join(out, file)),
      chromium: all.includes(`${stem}_chromium.png`) ? rel(join(out, `${stem}_chromium.png`)) : null,
    });
  }
  for (const [page, items] of groups) {
    rows.push(`<h2 id="${page}">${page}</h2>`);
    for (const it of items) {
      rows.push(`<section><h3>${it.stem}</h3><div class="row">
        <figure><figcaption>Swift (natif)</figcaption>${it.native ? `<img loading="lazy" src="${it.native}">` : '<div class="none">pas de capture native</div>'}</figure>
        <figure><figcaption>Web · WebKit</figcaption><img loading="lazy" src="${it.webkit}"></figure>
        ${it.chromium ? `<figure><figcaption>Web · Chromium</figcaption><img loading="lazy" src="${it.chromium}"></figure>` : ''}
      </div></section>`);
    }
  }
  writeFileSync(target, `<!doctype html><meta charset="utf-8"><title>Plume : natif et web</title>
<style>
  body{font:13px system-ui;margin:0;padding:16px 24px;background:#f4f3f1;color:#1c1b1e}
  nav{position:sticky;top:0;background:#f4f3f1;padding:8px 0;z-index:1}
  nav a{margin-right:12px;color:#96590f}
  h2{margin:32px 0 8px;font-size:18px} h3{font:500 12px ui-monospace,monospace;color:#5e5b60;margin:20px 0 6px}
  .row{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:12px;align-items:start}
  figure{margin:0} figcaption{font-size:11px;color:#767378;margin-bottom:4px}
  img{width:100%;display:block;border-radius:8px;box-shadow:0 0 0 1px rgb(0 0 0/.08)}
  .none{padding:40px;text-align:center;color:#767378;border:1px dashed #ccc;border-radius:8px}
</style>
<h1>Plume : l'app Swift à gauche, l'interface web à droite</h1>
<p>Jeu « courant » du web en face du jeu « reel » du Swift (contenus différents, même mise en page). Captures à l'échelle 2.</p>
<nav>${[...groups.keys()].map((p) => `<a href="#${p}">${p}</a>`).join('')}</nav>
${rows.join('\n')}`);
  console.log(`Comparaison : ${target}`);
}
