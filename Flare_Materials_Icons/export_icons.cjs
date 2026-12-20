// Run from this directory after: npm install sharp
const fs = require('node:fs');
const path = require('node:path');
const sharp = process.env.CODEX_PRIMARY_RUNTIME_NODE_MODULES
  ? require(process.env.CODEX_PRIMARY_RUNTIME_NODE_MODULES + '/sharp') : require('sharp');

(async () => {
  for (const file of fs.readdirSync(path.join(__dirname, 'svg')).filter(f => f.endsWith('.svg'))) {
    const source = fs.readFileSync(path.join(__dirname, 'svg', file));
    const size = file === 'flare-package-icon.svg' ? 64 : 24;
    const name = file.replace(/\.svg$/, '.png');
    for (const [pixels, folder] of [[size, size === 64 ? 'yak' : 'png_24'], [512, 'png_512']]) {
      fs.mkdirSync(path.join(__dirname, folder), { recursive: true });
      await sharp(source, { density: 72 * pixels / size }).resize(pixels, pixels)
        .ensureAlpha().png({ palette: false, compressionLevel: 9 })
        .toFile(path.join(__dirname, folder, name));
    }
  }
  console.log('Exported native icons and high-resolution previews from SVG masters.');
})().catch(error => { console.error(error); process.exit(1); });
