// The top nav's links, drawn before the social icons by the shared theme's
// src/theme/components/SocialIcons.astro, which imports this file: each site
// keeps its own. Internal links are slugs, external ones full URLs.
export const nav: { label: string; link: string }[] = [
  { label: 'Install', link: 'guide/install' },
  { label: 'Guide', link: 'guide/getting-started' },
  { label: 'rho', link: 'https://matthewyjiang.github.io/rho/' },
];
