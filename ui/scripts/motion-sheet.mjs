#!/usr/bin/env node
/**
 * Contact sheets of the interface's animations: each one is frozen and photographed at fixed instants, so a motion
 * can be judged frame by frame (and compared between WebKit, the Mac's engine, and Chromium, Windows's).
 *
 *   node scripts/motion-sheet.mjs                 # into ./shots/motion
 *   SHOTS_DIR=/tmp/x ENGINES=webkit node scripts/motion-sheet.mjs
 *
 * How: after the click, every running transition is paused (Web Animations API) and moved to the instant wanted.
 */
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { chromium, webkit } from 'playwright';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const out = resolve(process.env.SHOTS_DIR ?? join(root, 'shots', 'motion'));
const engines = (process.env.ENGINES ?? 'webkit,chromium').split(',');
const TIMES = [0, 30, 60, 90, 120, 160, 200, 260, 340, 450, 600];
mkdirSync(out, { recursive: true });

const server = await createServer({ root, logLevel: 'error', server: { port: 0, strictPort: false } });
await server.listen();
const base = server.resolvedUrls.local[0].replace(/\/$/, '');

/** Runs `act` in the page, then photographs `clip(page)` at each instant of the transitions it started. */
async function sheet(page, name, act, clipOf, times = TIMES) {
  await page.evaluate(act);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  await page.evaluate(() => document.getAnimations().forEach((a) => a.pause()));
  const clip = await clipOf(page);
  const files = [];
  for (const t of times) {
    await page.evaluate((ms) => document.getAnimations().forEach((a) => { a.currentTime = ms; }), t);
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
    const file = `${name}_${String(t).padStart(3, '0')}.png`;
    await page.screenshot({ path: join(out, file), clip });
    files.push([t, file]);
  }
  await page.evaluate(() => document.getAnimations().forEach((a) => a.finish()));
  return { name, files };
}

const box = (selector, pad = 6, nth = 0) => async (page) => {
  const b = await page.locator(selector).nth(nth).boundingBox();
  return { x: Math.max(0, b.x - pad), y: Math.max(0, b.y - pad), width: b.width + pad * 2, height: b.height + pad * 2 };
};

const sheets = [];
for (const engine of engines) {
  const browser = await (engine === 'webkit' ? webkit : chromium).launch();
  for (const theme of ['light', 'dark']) {
    const ctx = await browser.newContext({ viewport: { width: 1180, height: 780 }, deviceScaleFactor: 4, colorScheme: theme, locale: 'fr-FR' });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => console.error(`  page error (${engine}): ${e.message}`));
    const tag = `${engine}_${theme}`;
    await page.goto(`${base}/?data=courant&page=history`, { waitUntil: 'networkidle' });
    await page.waitForSelector('.hrow');
    await page.waitForTimeout(300);

    // « Copier » on a hovered row: the icon alone.
    await page.locator('.hrow').nth(1).hover();
    sheets.push(await sheet(page, `copie-ligne_${tag}`, () => document.querySelectorAll('.hrow')[1].querySelector('.hrow-copy').click(), box('.hrow >> nth=1 >> .hrow-copy', 8)));

    // « Copier » with its label, on an expanded dictation.
    await page.locator('.hrow').nth(2).click({ position: { x: 40, y: 12 } });
    await page.waitForSelector('.hrow.is-expanded .action');
    await page.mouse.move(600, 20);
    sheets.push(await sheet(page, `copie-libelle_${tag}`, () => document.querySelector('.hrow.is-expanded .action').click(), box('.hrow.is-expanded .action', 8)));

    // The message at the bottom, on a removal.
    sheets.push(await sheet(page, `message_${tag}`, () => document.querySelector('.hrow.is-expanded .btn-destructive').click(),
      async () => ({ x: 380, y: 690, width: 560, height: 84 }), [0, 30, 60, 90, 120, 160, 200, 260]));

    // The theme icon.
    sheets.push(await sheet(page, `theme_${tag}`, () => document.querySelector('.theme-button').click(), box('.theme-button', 6)));
    await ctx.close();
  }
  await browser.close();
}
await server.close();

const html = `<!doctype html><meta charset="utf-8"><title>Plume, animations image par image</title>
<style>body{font:13px system-ui;margin:24px;background:#8a8a8a;color:#111}h2{font-size:13px;margin:22px 0 6px}
.row{display:flex;gap:6px;flex-wrap:wrap;align-items:flex-end}figure{margin:0;text-align:center}img{display:block;height:88px;image-rendering:auto;border-radius:4px}
figcaption{font-size:11px;padding-top:2px}</style>
${sheets.map((s) => `<h2>${s.name}</h2><div class="row">${s.files.map(([t, f]) => `<figure><img src="${f}"><figcaption>${t} ms</figcaption></figure>`).join('')}</div>`).join('\n')}`;
writeFileSync(join(out, 'index.html'), html);
console.log(`${sheets.length} planches dans ${out}`);
