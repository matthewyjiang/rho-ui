// Fails the docs build when a guide page grows past one concept's worth.
//
// A guide page covers one concept (AGENTS.md). Counted as the words a
// reader reads, the split pages ran 76 to 476 words when this check came
// in (versions the longest). 500 leaves room to grow a little. Past it,
// split the page rather than raise the limit.
//
// Run by `npm run docs:build` after check-urls.mjs.
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const LIMIT = 500;
// Pages still waiting for their split. The check fails once one is gone or
// within the limit, so the PR that splits it drops it from here.
const NOT_YET_SPLIT = new Set(['machines.md', 'panel.md']);

const guide = join(import.meta.dirname, 'guide');

// The words a reader reads: no frontmatter, code blocks (indented ones in
// lists too), link targets, HTML tags or Markdown table rules.
function words(markdown) {
  const prose = markdown
    .replace(/^---\n[\s\S]*?\n---\n/, '')
    .replace(/^ *(```|~~~)[\s\S]*?^ *\1/gm, '')
    .replace(/\]\([^)\s]*\)/g, ']')
    .replace(/<[^>\n]+>/g, ' ');
  return prose.match(/[\p{L}\p{N}]+(?:['’.-][\p{L}\p{N}]+)*/gu)?.length ?? 0;
}

const pages = new Map(
  readdirSync(guide)
    .filter((name) => name.endsWith('.md'))
    .map((name) => [name, words(readFileSync(join(guide, name), 'utf8'))]),
);
const errors = [];
for (const [name, count] of pages) {
  if (NOT_YET_SPLIT.has(name)) {
    if (count <= LIMIT) errors.push(`guide/${name} has ${count} words, within ${LIMIT}: remove it from NOT_YET_SPLIT`);
  } else if (count > LIMIT) {
    errors.push(`guide/${name} has ${count} words; the limit is ${LIMIT} (check-guide.mjs): split it`);
  }
}
for (const name of NOT_YET_SPLIT) {
  if (!pages.has(name)) errors.push(`guide/${name} is gone: remove it from NOT_YET_SPLIT`);
}
for (const error of errors) console.error(error);
if (errors.length) process.exit(1);
console.log(`check-guide: every guide page is within ${LIMIT} words`);
