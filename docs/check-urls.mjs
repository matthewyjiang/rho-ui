// Fails the docs build when a URL or a public file stops working.
//
// - Every URL in old-urls.txt must resolve in docs/dist the way GitHub Pages
//   resolves it: `/x/` to `x/index.html`, `/x` to the file `x`, else `x.html`,
//   else the folder `x/` (`x/index.html`). A redirect page counts.
// - Every page in docs/dist must be in old-urls.txt in both forms (`/x` and
//   `/x.html`), so a new page joins the list the day it ships.
// - Every file in docs/public must reach docs/dist byte for byte, so the
//   install scripts and screenshots serve unchanged.
// - Every link and `#anchor` inside the site must point at something in
//   docs/dist.
//
// Run by `npm run docs:build` after `astro build`.
import { readFileSync, readdirSync, statSync, existsSync } from 'node:fs';
import { join, relative } from 'node:path';

const docs = import.meta.dirname;
const dist = join(docs, 'dist');
const base = '/rho-ui/';

const isFile = (path) => existsSync(path) && statSync(path).isFile();

// The file in dist that GitHub Pages serves for a URL path, if any.
function servedFile(path) {
  if (`${path}/` === base) path = base; // GitHub Pages redirects `/rho-ui` there.
  if (!path.startsWith(base)) return undefined;
  const file = join(dist, decodeURIComponent(path.slice(base.length)));
  const candidates = path.endsWith('/')
    ? [join(file, 'index.html')]
    : [file, `${file}.html`, join(file, 'index.html')];
  return candidates.find(isFile);
}

function* files(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) yield* files(path);
    else yield path;
  }
}

const errors = [];

const urls = readFileSync(join(docs, 'old-urls.txt'), 'utf8')
  .split('\n')
  .map((line) => line.trim())
  .filter((line) => line && !line.startsWith('#'));
for (const url of urls) {
  if (!servedFile(url)) errors.push(`no page or redirect for ${url}`);
}

const pages = [...files(dist)]
  .map((path) => relative(dist, path))
  .filter((name) => name.endsWith('.html') && !name.startsWith('_astro/'));
const listed = new Set(urls);
for (const name of pages) {
  const forms = [base + name, base + name.replace(/(?:(?<=^|\/)index)?\.html$/, '')];
  for (const url of forms.filter((form) => !listed.has(form))) {
    errors.push(`${url} is not in old-urls.txt: add it`);
  }
}

const publicDir = join(docs, 'public');
for (const name of [...files(publicDir)].map((path) => relative(publicDir, path))) {
  const built = join(dist, name);
  if (!isFile(built) || !readFileSync(built).equals(readFileSync(join(publicDir, name)))) {
    errors.push(`public/${name} is missing or changed in dist`);
  }
}

const ids = new Map();
const idsOf = (file) => {
  if (!ids.has(file)) {
    const html = readFileSync(file, 'utf8');
    ids.set(file, new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1])));
  }
  return ids.get(file);
};
for (const name of pages) {
  const file = join(dist, name);
  const pageUrl = new URL(base + name, 'https://site.invalid');
  const html = readFileSync(file, 'utf8');
  for (const [, link] of html.matchAll(/\s(?:href|src)="([^"]+)"/g)) {
    const url = new URL(link.replaceAll('&amp;', '&'), pageUrl);
    if (url.origin !== pageUrl.origin) continue;
    const target = servedFile(url.pathname);
    if (!target) errors.push(`${name} links to ${link}, which has no page`);
    else if (url.hash && target.endsWith('.html') && !idsOf(target).has(decodeURIComponent(url.hash.slice(1)))) {
      errors.push(`${name} links to ${link}, which has no such anchor`);
    }
  }
}

for (const error of errors) console.error(error);
if (errors.length) process.exit(1);
console.log(
  `check-urls: ${urls.length} listed URLs resolve, ${pages.length} pages listed, public files match, links resolve`,
);
