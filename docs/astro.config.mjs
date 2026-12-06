import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import mermaid from 'astro-mermaid';
import { satteri } from '@astrojs/markdown-satteri';
import vitepressCompat from './src/theme/vitepress-compat.mjs';

const base = '/rho-ui';

// The guide's sidebar, in the order a new user reads it. The developer notes
// (architecture.md, testing.md) are built but left out: the README links them.
const sidebar = [
  {
    label: 'Start',
    items: [
      { label: 'Install', slug: 'guide/install' },
      { label: 'Getting started', slug: 'guide/getting-started' },
    ],
  },
  {
    label: 'Use rho-ui',
    items: [
      { label: 'Sessions', slug: 'guide/sessions' },
      { label: 'Working with a turn', slug: 'guide/turns' },
      { label: 'The right panel', slug: 'guide/panel' },
      { label: 'Remote machines', slug: 'guide/machines' },
      { label: 'In a browser', slug: 'guide/browser' },
      { label: 'Settings', slug: 'guide/settings' },
      { label: 'Keyboard shortcuts', slug: 'guide/keys' },
    ],
  },
];

export default defineConfig({
  site: 'https://matthewyjiang.github.io',
  base,
  // Pages build to `page.html`, so `/rho-ui/page.html` is the page itself and
  // GitHub Pages answers `/rho-ui/page` with it. Links leave off `.html`, and
  // relative links in the guide (`./install`) resolve, as on the VitePress site.
  trailingSlash: 'never',
  build: { format: 'preserve' },
  markdown: {
    processor: satteri({
      hastPlugins: [vitepressCompat({ base })],
      // VitePress left quotes and dashes as typed.
      features: { smartPunctuation: false },
    }),
  },
  integrations: [
    // Must come before Starlight, so its remark step sees ```mermaid blocks
    // before Expressive Code turns them into code.
    mermaid({
      autoTheme: true,
      enableLog: false,
      mermaidConfig: { securityLevel: 'strict' },
    }),
    starlight({
      title: 'rho-ui',
      description: 'The desktop app for rho.',
      logo: { src: './public/icon.svg' },
      favicon: '/icon.svg',
      social: [
        { icon: 'github', label: 'GitHub', href: 'https://github.com/matthewyjiang/rho-ui' },
      ],
      editLink: { baseUrl: 'https://github.com/matthewyjiang/rho-ui/edit/main/docs/' },
      lastUpdated: true,
      // The pages live outside src/content/docs, so name their folder for
      // Starlight's Markdown steps (heading anchor links, asides).
      markdown: { processedDirs: ['.'] },
      tableOfContents: { minHeadingLevel: 2, maxHeadingLevel: 3 },
      sidebar,
      customCss: ['./src/theme/fonts.css', './src/theme/theme.css'],
      routeMiddleware: './src/theme/route-data.ts',
      components: {
        SocialIcons: './src/theme/components/SocialIcons.astro',
      },
    }),
  ],
});
