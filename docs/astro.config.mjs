import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import { satteri } from '@astrojs/markdown-satteri';
import vitepressCompat, { mermaidBlocks } from './src/markdown/vitepress-compat.mjs';
import { tableScroll } from './src/theme/table-scroll.mjs';
import { sidebar } from './src/nav.ts';
import { site } from './src/site.ts';

const base = '/rho-ui';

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
      mdastPlugins: [mermaidBlocks],
      hastPlugins: [vitepressCompat({ base }), tableScroll],
      // VitePress left quotes and dashes as typed.
      features: { smartPunctuation: false },
    }),
  },
  integrations: [
    starlight({
      title: site.title,
      description: site.description,
      favicon: `/${site.mark.light}`,
      // The top bar draws its own GitHub link; this one shows in the mobile menu.
      social: [{ icon: 'github', label: 'GitHub', href: site.repo }],
      editLink: { baseUrl: `${site.repo}/edit/main/docs/` },
      lastUpdated: true,
      // expressiveCode, customCss and components wire in the shared theme:
      // keep them the same as rho's docs/astro.config.mjs.
      expressiveCode: {
        themes: ['github-dark-default', 'github-light-default'],
        styleOverrides: {
          borderRadius: 'var(--r-panel)',
          codeFontFamily: 'var(--font-mono)',
          uiFontFamily: 'var(--font-sans)',
        },
      },
      // The pages live outside src/content/docs, so name their folder for
      // Starlight's Markdown steps (heading anchor links, asides).
      markdown: { processedDirs: ['.'] },
      tableOfContents: { minHeadingLevel: 2, maxHeadingLevel: 3 },
      sidebar,
      routeMiddleware: './src/routeData.ts',
      // The shared theme, a copy of rho's (src/theme/SOURCE.md).
      customCss: ['./src/theme/fonts.css', './src/theme/tokens.css', './src/theme/theme.css'],
      components: {
        Header: './src/theme/components/Header.astro',
        MarkdownContent: './src/theme/components/MarkdownContent.astro',
        PageTitle: './src/theme/components/PageTitle.astro',
        ThemeProvider: './src/theme/components/ThemeProvider.astro',
        ThemeSelect: './src/theme/components/ThemeToggle.astro',
      },
    }),
  ],
});
