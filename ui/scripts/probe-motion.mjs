#!/usr/bin/env node
/**
 * Measures what a click costs in the interface, on the mock engine with a history as long as a real one:
 * time from a click to the next painted frame, for a page change and for the actions of the history.
 *
 *   node scripts/probe-motion.mjs                # WebKit and Chromium, 1 200 dictations
 *   ROWS=5000 ENGINES=webkit node scripts/probe-motion.mjs
 *   BUDGET=100 node scripts/probe-motion.mjs     # exits 1 when a click takes longer than 100 ms to paint
 *   PROD=1 node scripts/probe-motion.mjs         # on the built interface (what the app ships), not the dev server
 */
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { build, createServer, preview } from 'vite';
import { chromium, webkit } from 'playwright';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const rows = Number(process.env.ROWS ?? 1200);
const engines = (process.env.ENGINES ?? 'webkit,chromium').split(',');
const budget = process.env.BUDGET ? Number(process.env.BUDGET) : null;

let server;
if (process.env.PROD) {
  await build({ root, logLevel: 'error' });
  server = await preview({ root, logLevel: 'error', preview: { port: 0, strictPort: false } });
} else {
  server = await createServer({ root, logLevel: 'error', server: { port: 0, strictPort: false } });
  await server.listen();
}
const base = server.resolvedUrls.local[0].replace(/\/$/, '');

/** Clicks an element and returns the milliseconds until the frame after React's work is painted. */
async function cost(page, selector, nth = 0) {
  return page.evaluate(async ([sel, n]) => {
    const el = document.querySelectorAll(sel)[n];
    if (!el) return null;
    const t0 = performance.now();
    el.click();
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    return Math.round((performance.now() - t0) * 10) / 10;
  }, [selector, nth]);
}

let worst = 0;
for (const name of engines) {
  const browser = await (name === 'webkit' ? webkit : chromium).launch();
  const ctx = await browser.newContext({ viewport: { width: 1180, height: 780 }, deviceScaleFactor: 2, locale: 'fr-FR' });
  const page = await ctx.newPage();
  page.on('pageerror', (e) => console.error(`  page error (${name}): ${e.message}`));
  await page.goto(`${base}/?data=extreme&rows=${rows}&page=home`, { waitUntil: 'networkidle' });
  await page.waitForSelector('.side-row');
  await page.waitForTimeout(300);
  const side = '.side-row';
  const results = [];
  const step = async (label, selector, nth) => {
    const ms = await cost(page, selector, nth);
    await page.waitForTimeout(200);
    results.push([label, ms]);
    if (ms != null) worst = Math.max(worst, ms);
  };
  await step('accueil → historique', side, 1);
  results.push(['  nœuds dans la page', await page.evaluate(() => document.querySelectorAll('*').length)]);
  results.push(['  dictées montées', await page.evaluate(() => document.querySelectorAll('.hrow').length)]);
  await step('déplier une dictée', '.hrow', 3);
  await step('copier (dictée dépliée)', '.hrow.is-expanded .action', 0);
  await step('replier', '.hrow.is-expanded .hrow-actions .btn-compact', 0);
  await step('historique → dictionnaire', side, 2);
  await step('dictionnaire → historique', side, 1);
  await step('historique → réglages', side, 6);
  await step('réglages → accueil', side, 0);
  console.log(`\n${name}, ${rows} dictées${process.env.PROD ? ', interface construite' : ''} : clic → image suivante (ms)`);
  for (const [label, v] of results) console.log(`  ${label.padEnd(30)} ${v ?? 'introuvable'}`);
  await browser.close();
}
await (server.close?.() ?? server.httpServer.close());
if (budget != null && worst > budget) {
  console.error(`\nTrop lent : ${worst} ms pour un clic, budget ${budget} ms.`);
  process.exit(1);
}
