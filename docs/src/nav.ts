// The sidebar, in the order a new user reads it. The top bar's links are in
// src/site.ts. Groups other than Start stay collapsed until you open a page
// in them.
export const sidebar = [
  {
    label: 'Start',
    items: [
      { label: 'Install', slug: 'guide/install' },
      { label: 'Getting started', slug: 'guide/getting-started' },
    ],
  },
  {
    label: 'Use Rho UI',
    collapsed: true,
    items: [
      { label: 'Sessions', slug: 'guide/sessions' },
      { label: 'Switching models', slug: 'guide/switching-models' },
      { label: 'The right panel', slug: 'guide/panel' },
      { label: 'Remote machines', slug: 'guide/machines' },
      { label: 'In a browser', slug: 'guide/browser' },
    ],
  },
  {
    label: 'In a conversation',
    collapsed: true,
    items: [
      { label: 'Steering a turn', slug: 'guide/steering' },
      { label: 'Edit, retry and branches', slug: 'guide/branches' },
      { label: 'Rewind', slug: 'guide/rewind' },
      { label: 'Questions with a timeout', slug: 'guide/questions' },
      { label: 'Background work', slug: 'guide/background-work' },
      { label: 'Images, diagrams and forms', slug: 'guide/replies' },
      { label: 'Find and search', slug: 'guide/find' },
      { label: 'Long sessions', slug: 'guide/long-sessions' },
    ],
  },
  {
    label: 'MCP, hooks and plugins',
    collapsed: true,
    items: [{ label: 'MCP server keys', slug: 'guide/mcp-keys' }],
  },
  {
    label: 'Reference',
    collapsed: true,
    items: [
      { label: 'Settings', slug: 'guide/settings' },
      { label: 'Keyboard shortcuts', slug: 'guide/keys' },
      { label: 'Rho versions', slug: 'guide/versions' },
    ],
  },
  {
    label: 'Project',
    collapsed: true,
    items: [
      { label: 'Architecture', slug: 'architecture' },
      { label: 'Testing', slug: 'testing' },
    ],
  },
];
