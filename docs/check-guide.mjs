// Fails the docs build when a guide page grows past one concept's worth.
//
// A guide page covers one concept (AGENTS.md). Counted as words of prose,
// with frontmatter, code blocks and HTML tags left out, the split pages
// ran 77 to 476 words when this check came in (mcp-servers the longest).
// 500 leaves room to grow a little. Past it, split the page rather than
// raise the limit.
//
// Run by `npm run docs:build` after check-urls.mjs.
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const LIMIT = 500;
// Pages still waiting for their split. Remove each one as its PR splits it.
const NOT_YET_SPLIT = new Set(['machines.md', 'panel.md']);

const guide = join(import.meta.dirname, 'guide');

// The words a reader reads: no frontmatter, fenced code, HTML tags or
// Markdown table rules.
export function words(markdown) {
  const prose = markdown
    .replace(/^---\n[\s\S]*?\n---\n/, '')
    .replace(/^```[\s\S]*?^```/gm, '')
    .replace(/<[^>]+>/g, ' ');
  return prose.match(/[\p{L}\p{N}]+(?:['’.-][\p{L}\p{N}]+)*/gu)?.length ?? 0;
}

const over = readdirSync(guide)
  .filter((name) => name.endsWith('.md') && !NOT_YET_SPLIT.has(name))
  .map((name) => ({ name, count: words(readFileSync(join(guide, name), 'utf8')) }))
  .filter(({ count }) => count > LIMIT);
for (const { name, count } of over) {
  console.error(`guide/${name} has ${count} words; the limit is ${LIMIT} (check-guide.mjs): split it`);
}
if (over.length) process.exit(1);
console.log(`check-guide: every guide page is within ${LIMIT} words`);
