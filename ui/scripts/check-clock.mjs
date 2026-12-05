// The clock of a long dictation appears at 30 s while the pill is open: the pill must grow to hold it.
// Needs the dev server (`npm run dev`). Prints the widths and writes a picture: node scripts/check-clock.mjs <out.png>
import { webkit } from 'playwright';
const out = process.argv[2] ?? 'clock.png';
const browser = await webkit.launch();
const page = await browser.newPage({ viewport: { width: 480, height: 90 }, deviceScaleFactor: 2 });
await page.goto('http://localhost:1420/pill.html?phase=crossing', { waitUntil: 'networkidle' });
await page.waitForTimeout(4000);
const r = await page.evaluate(() => {
  const shell = document.querySelector('.pill-shell');
  const live = document.querySelector('.pill-live .pill-active');
  const clock = document.querySelector('.pill-live .pill-clock');
  return { shell: shell?.getBoundingClientRect().width, content: live?.scrollWidth, clock: clock?.textContent ?? null,
           clockRight: clock?.getBoundingClientRect().right, shellRight: shell?.getBoundingClientRect().right };
});
console.log(JSON.stringify(r));
await page.screenshot({ path: out });
await browser.close();
process.exit(r.clock && r.clockRight <= r.shellRight - 4 ? 0 : 1);
