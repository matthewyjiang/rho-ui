import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import { docsSchema } from '@astrojs/starlight/schema';

// The pages stay where they always were (docs/*.md, docs/guide/*.md), so the
// repo's links to docs/guide/, docs/architecture.md and docs/testing.md hold.
export const collections = {
  docs: defineCollection({
    loader: glob({ base: '.', pattern: ['*.md', 'guide/*.md'] }),
    schema: docsSchema(),
  }),
};
