// The sidebar, in the order a new user reads it. The top bar's links are in
// src/site.ts.
export const sidebar = [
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
    ],
  },
  {
    label: 'Reference',
    items: [
      { label: 'Settings', slug: 'guide/settings' },
      { label: 'Keyboard shortcuts', slug: 'guide/keys' },
    ],
  },
  {
    label: 'Project',
    items: [
      { label: 'Architecture', slug: 'architecture' },
      { label: 'Testing', slug: 'testing' },
    ],
  },
];
