// Fails the docs build when an old URL or a public file stops working.
//
// - Every URL in old-urls.txt must resolve in docs/dist the way GitHub Pages
//   resolves it: `/x/` to `x/index.html`, `/x` to the file `x`, else `x.html`,
//   else the folder `x/` (`x/index.html`). A redirect page counts.
// - Every file in docs/public must reach docs/dist byte for byte, so the
//   install scripts and screenshots serve unchanged.
//
// Run by `npm run docs:build` after `astro build`.
import { readFileSync, readdirSync, statSync, existsSync } from 'node:fs';
import { join, relative } from 'node:path';

const docs = import.meta.dirname;
const dist = join(docs, 'dist');
const base = '/rho-ui/';

const isFile = (path) => existsSync(path) && statSync(path).isFile();

function resolves(url) {
  if (!url.startsWith(base)) return false;
  const path = join(dist, decodeURIComponent(url.slice(base.length)));
  if (url.endsWith('/')) return isFile(join(path, 'index.html'));
  return isFile(path) || isFile(`${path}.html`) || isFile(join(path, 'index.html'));
}

function* files(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) yield* files(path);
    else yield path;
  }
}

const urls = readFileSync(join(docs, 'old-urls.txt'), 'utf8')
  .split('\n')
  .map((line) => line.trim())
  .filter((line) => line && !line.startsWith('#'));
const missing = urls.filter((url) => !resolves(url));

const publicDir = join(docs, 'public');
const changed = [...files(publicDir)]
  .map((path) => relative(publicDir, path))
  .filter((name) => {
    const built = join(dist, name);
    return !isFile(built) || !readFileSync(built).equals(readFileSync(join(publicDir, name)));
  });

for (const url of missing) console.error(`no page or redirect for ${url}`);
for (const name of changed) console.error(`public/${name} is missing or changed in dist`);
if (missing.length || changed.length) process.exit(1);
console.log(`check-urls: ${urls.length} old URLs resolve, public files match`);
