import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { defineCollection } from 'astro:content';
import type { Loader } from 'astro/loaders';
import { glob } from 'astro/loaders';
import { docsSchema } from '@astrojs/starlight/schema';

// The pages stay where they always were (docs/*.md, docs/guide/*.md), so the
// repo's links to docs/guide/, docs/architecture.md and docs/testing.md hold.
// AGENTS.md is for agents, not a page.
const pages = glob({ base: '.', pattern: ['*.md', '!AGENTS.md', 'guide/*.md'] });

// Starlight's build only reads git dates for pages under src/content/docs, so
// this loader gives each page its last commit date itself, as `lastUpdated`.
// A page whose frontmatter sets `lastUpdated` keeps it.
const pagesWithDates: Loader = {
  name: 'pages-with-git-dates',
  async load(context) {
    await pages.load(context);
    const root = fileURLToPath(context.config.root);
    for (const entry of context.store.values()) {
      if (entry.data.lastUpdated !== undefined || !entry.filePath) continue;
      const seconds = execFileSync('git', ['log', '-1', '--format=%ct', '--', entry.filePath], {
        cwd: root,
        encoding: 'utf8',
      }).trim();
      if (!seconds) continue; // Not committed yet.
      context.store.set({
        ...entry,
        data: { ...entry.data, lastUpdated: new Date(Number(seconds) * 1000) },
        // The store skips a set whose digest it already has.
        digest: `${entry.digest}:${seconds}`,
      });
    }
  },
};

export const collections = {
  docs: defineCollection({ loader: pagesWithDates, schema: docsSchema() }),
};
