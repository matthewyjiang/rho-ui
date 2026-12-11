// The sidebar, in the order a new user reads it. The top bar's links are in
// src/site.ts. Groups other than Start stay collapsed until you open a page
// in them.
export const sidebar = [
  {
    label: 'Start',
    items: [
      { label: 'Getting started', slug: 'guide/getting-started' },
      { label: 'Install', slug: 'guide/install' },
      { label: 'Install by hand', slug: 'guide/install-by-hand' },
      { label: 'Requirements', slug: 'guide/requirements' },
      { label: 'Updating Rho UI', slug: 'guide/update-rho-ui' },
      { label: 'Updating Rho', slug: 'guide/update-rho' },
    ],
  },
  {
    label: 'Sessions',
    collapsed: true,
    items: [
      { label: 'How sessions run', slug: 'guide/sessions' },
      { label: 'Active, snoozed and settled', slug: 'guide/session-list' },
      { label: 'Done, Waiting and Watching', slug: 'guide/session-status' },
      { label: 'Notifications', slug: 'guide/notifications' },
      { label: 'Projects', slug: 'guide/projects' },
      { label: 'No project', slug: 'guide/no-project' },
      { label: 'Worktrees', slug: 'guide/worktrees' },
      { label: 'Attachments', slug: 'guide/attachments' },
      { label: 'Commands and skills', slug: 'guide/commands' },
      { label: 'Claude Code, Antigravity and Devin', slug: 'guide/runtimes' },
      { label: 'Switching models', slug: 'guide/switching-models' },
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
      { label: 'Secrets the agent asks for', slug: 'guide/secrets' },
      { label: 'Background work', slug: 'guide/background-work' },
      { label: 'Images, diagrams and forms', slug: 'guide/replies' },
      { label: 'Find and search', slug: 'guide/find' },
      { label: 'Long sessions', slug: 'guide/long-sessions' },
    ],
  },
  {
    label: 'Agents and leads',
    collapsed: true,
    items: [
      { label: 'Child sessions and subagents', slug: 'guide/child-sessions' },
      { label: 'Subagents', slug: 'guide/subagents' },
      { label: 'Questions from child sessions', slug: 'guide/child-session-questions' },
      { label: 'Child session settings', slug: 'guide/child-session-settings' },
      { label: 'Families in the session list', slug: 'guide/session-families' },
      { label: 'Leads', slug: 'guide/leads' },
      { label: "A lead's projects", slug: 'guide/lead-projects' },
      { label: 'Workstreams', slug: 'guide/workstreams' },
    ],
  },
  {
    label: 'Machines',
    collapsed: true,
    items: [
      { label: 'Remote machines', slug: 'guide/machines' },
      { label: 'Linked machines', slug: 'guide/linked-machines' },
      { label: 'What a linked machine may do', slug: 'guide/machine-access' },
      { label: 'Sessions on other machines', slug: 'guide/sessions-on-other-machines' },
      { label: 'Online, asleep and unreachable', slug: 'guide/machine-states' },
      { label: 'In a browser', slug: 'guide/browser' },
    ],
  },
  {
    label: 'Tools in a session',
    collapsed: true,
    items: [
      { label: 'Terminal', slug: 'guide/terminal' },
      { label: "The agent's browser", slug: 'guide/agent-browser' },
      { label: 'Taking over the browser', slug: 'guide/browser-takeover' },
      { label: 'Side chats', slug: 'guide/side-chats' },
      { label: 'Files and changes', slug: 'guide/files-and-changes' },
      { label: 'File links', slug: 'guide/file-links' },
      { label: 'Pull requests', slug: 'guide/pull-requests' },
    ],
  },
  {
    label: 'MCP, hooks and plugins',
    collapsed: true,
    items: [
      { label: 'MCP servers', slug: 'guide/mcp-servers' },
      { label: 'MCP server keys', slug: 'guide/mcp-keys' },
      { label: 'Hooks', slug: 'guide/hooks' },
      { label: 'Plugins', slug: 'guide/plugins' },
      { label: 'Agent definitions', slug: 'guide/agent-definitions' },
      { label: 'Trusting a project', slug: 'guide/project-trust' },
    ],
  },
  {
    label: 'Settings',
    collapsed: true,
    items: [
      { label: 'Settings', slug: 'guide/settings' },
      { label: 'Appearance', slug: 'guide/appearance' },
      { label: 'Custom themes', slug: 'guide/custom-themes' },
      { label: 'Providers and sign-in', slug: 'guide/providers' },
      { label: 'GitHub and gh', slug: 'guide/github' },
      { label: 'The daemon', slug: 'guide/daemon' },
    ],
  },
  {
    label: 'Reference',
    collapsed: true,
    items: [
      { label: 'Keyboard shortcuts', slug: 'guide/keys' },
      { label: 'Rho versions', slug: 'guide/versions' },
      { label: 'Where things are kept', slug: 'guide/files' },
      { label: 'Troubleshooting', slug: 'guide/troubleshooting' },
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
