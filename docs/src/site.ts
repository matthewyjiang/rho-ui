// What Rho UI's site hands the shared theme (src/theme/config.ts has the type).
import type { SiteConfig } from './theme/config';

export const site: SiteConfig = {
  title: 'Rho UI',
  description:
    'The desktop app for Rho. Run its coding-agent sessions in a window, on this machine and on any machine you reach over ssh.',
  repo: 'https://github.com/matthewyjiang/rho-ui',
  mark: { light: 'window.png', dark: 'window-dark.png' },
  nav: [
    { label: 'Terminal', href: 'https://matthewyjiang.github.io/rho/', match: [] },
    { label: 'Desktop', href: '', match: [] },
    { label: 'Docs', href: 'guide/getting-started', match: [''] },
    { label: 'Install', href: 'guide/install', match: ['guide/install'] },
  ],
  cta: { label: 'Download', href: 'guide/install' },
};
