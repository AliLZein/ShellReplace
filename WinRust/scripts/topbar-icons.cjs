// Optional regeneration only. The normal Rust build includes the checked-in masks.
// In an empty directory, install these tools and run this script from there:
// npm install --prefix . --ignore-scripts @resvg/resvg-js@2.6.2 @iconify-json/lucide@1.2.169 @iconify-json/fluent@1.2.63 @iconify-json/material-symbols@1.2.103 @iconify-json/tabler@1.2.54
// node <checkout>/scripts/topbar-icons.cjs [--write]
const fs = require('node:fs');
const path = require('node:path');
const tool = require('node:module').createRequire(path.resolve('package.json'));
const { Resvg } = tool('@resvg/resvg-js');
const dir = path.join(__dirname, '../plugins/topbar/src/status');
const output = path.join(dir, 'system-icons.alpha');
const hover = require(path.join(dir, 'itshover.json'));
const notices = fs.readFileSync(path.join(dir, 'system-icons-NOTICES.txt'), 'utf8').split(/\r?\n/);
const masks = [];

// Keep the exact glyph lists next to the source versions in the license notices.
// ItsHover paths are static frames, with partial signal/charge levels made by
// omitting arcs or bars. Use Lucide for missing controls and Tabler for Ethernet.
function artwork(theme, id, index) {
    if (theme === 'its') {
        if (hover[index]) return hover[index];
        theme = index === 4 ? 'tabler' : 'lucide';
    }
    const pack = tool('@iconify-json/' + theme + '/icons.json');
    const suffix = { fluent: '-24-filled', 'material-symbols': '-rounded' }[theme] || '';
    const key = id + suffix;
    const icon = pack.icons[pack.aliases?.[key]?.parent || key];
    let body = icon.body;
    if (theme === 'material-symbols' && index < 2) {
        body = '<g opacity="0.33">' + pack.icons['wifi-rounded'].body + '</g>' + body;
    }
    return { w: icon.width || pack.width, body };
}

for (const set of ['lucide', 'fluent', 'material-symbols', 'its', 'tabler']) {
    const line = notices.findIndex(s => s.startsWith(set + ' '));
    const names = notices[line + 1].split(' ');
    if (line < 0 || names.length !== 34) throw Error('Invalid glyph list for ' + set);
    names.forEach((id, i) => {
        const { w, body } = artwork(set, id, i);
        const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 '
            + w + ' ' + w + '" color="white">' + body + '</svg>';
        const raster = new Resvg(svg, { font: { loadSystemFonts: false } }).render();
        masks.push(Buffer.from(raster.pixels).filter((_, n) => n % 4 === 3));
    });
}
const bytes = Buffer.concat(masks);
if (process.argv.includes('--write')) fs.writeFileSync(output, bytes);
else if (!bytes.equals(fs.readFileSync(output))) throw Error('Icon masks differ. Review the sources before regenerating.');
console.log(masks.length + ' system icons verified');
