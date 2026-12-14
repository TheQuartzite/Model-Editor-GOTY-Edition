// Render an app's SVG icon to the PNG sizes desktops and the window icon use.
//
//   node packaging/icons/render-icons.js model-editor/flatpak/<id>.svg model-editor/crates/editor/assets/icon
//
// Writes icon-48.png, icon-64.png, icon-128.png and icon-256.png into the output
// folder. Uses Playwright's Chromium, so the PNGs match how browsers draw the SVG.
const { chromium } = require('playwright');
const fs = require('fs');
const path = require('path');

(async () => {
  const [svgPath, outDir] = process.argv.slice(2);
  if (!svgPath || !outDir) {
    console.error('usage: render-icons.js <icon.svg> <out-dir>');
    process.exit(1);
  }
  const svg = fs.readFileSync(svgPath, 'utf8');
  fs.mkdirSync(outDir, { recursive: true });
  const browser = await chromium.launch();
  for (const s of [48, 64, 128, 256]) {
    const page = await browser.newPage({ viewport: { width: s, height: s } });
    const sized = svg.replace(/<svg([^>]*?)\swidth="\d+"\sheight="\d+"/, `<svg$1 width="${s}" height="${s}"`);
    await page.setContent(`<html><body style="margin:0;background:transparent">${sized}</body></html>`);
    const out = path.join(outDir, `icon-${s}.png`);
    await page.screenshot({ path: out, omitBackground: true, clip: { x: 0, y: 0, width: s, height: s } });
    await page.close();
    console.log(out);
  }
  await browser.close();
})();
