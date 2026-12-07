// What Rho UI's site hands the shared theme (src/theme/config.ts has the type).
import type { SiteConfig } from './theme/config';

export const site: SiteConfig = {
  title: 'Rho UI',
  description:
    'The desktop app for Rho. Run its coding-agent sessions in a window, on this machine and on any machine you reach over ssh.',
  repo: 'https://github.com/matthewyjiang/rho-ui',
  mark: { image: 'icon.svg' },
  nav: [
    { label: 'Docs', href: 'guide/getting-started', match: [''] },
    { label: 'Install', href: 'guide/install', match: ['guide/install'] },
    { label: 'Rho', href: 'https://matthewyjiang.github.io/rho/', match: [], external: true },
  ],
  cta: { label: 'Download', href: 'guide/install' },
};
