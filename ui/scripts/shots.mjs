#!/usr/bin/env node
/**
 * Screenshots of every page of the interface on the mock engine, in WebKit and Chromium, light and dark, small and
 * large window, three data sets, plus the scenarios and the board of the pill.
 *
 *   npm run shots                         # all, into ./shots
 *   SHOTS_DIR=/tmp/x npm run shots        # elsewhere
 *   ONLY=home,history ENGINES=webkit THEMES=light SIZES=grande DATA=extreme npm run shots   # a subset
 *
 * Names: page_data_theme_size[_scenario]_engine.png.
 */
import { mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { chromium, webkit } from 'playwright';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const out = resolve(process.env.SHOTS_DIR ?? join(root, 'shots'));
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
