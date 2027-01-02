// Keep subtopics visible when their section opens.
function topic(label: string, slug: string, pages: { label: string; slug: string }[]) {
  return {
    label,
    collapsed: false,
    items: [{ label: 'Overview', slug, attrs: { 'aria-label': `Overview: ${label}` } }, ...pages],
  };
}

// Sections follow reading order. The top bar's links are in src/site.ts.
export const sidebar = [
  {
    label: 'Start',
    items: [
      { label: 'Getting started', slug: 'guide/getting-started' },
      topic('Install', 'guide/install', [
        { label: 'Install by hand', slug: 'guide/install-by-hand' },
        { label: 'Requirements', slug: 'guide/requirements' },
      ]),
      { label: 'Updating Rho UI', slug: 'guide/update-rho-ui' },
      { label: 'Updating Rho', slug: 'guide/update-rho' },
      { label: 'Stable and the 4.0 beta', slug: 'guide/releases' },
    ],
  },
  {
    label: 'Sessions',
    collapsed: true,
    items: [
      { label: 'How sessions run', slug: 'guide/sessions' },
      topic('Guest links', 'guide/guest-links', [
        { label: 'Tailscale Serve', slug: 'guide/guest-tailscale' },
        { label: 'NetBird and Caddy', slug: 'guide/guest-caddy' },
        { label: 'Cloudflare Tunnel', slug: 'guide/guest-cloudflare' },
      ]),
      { label: 'Active, snoozed and settled', slug: 'guide/session-list' },
      { label: 'Done, Failed, Waiting and Watching', slug: 'guide/session-status' },
      { label: 'Notifications', slug: 'guide/notifications' },
      topic('Projects', 'guide/projects', [
        { label: 'No project', slug: 'guide/no-project' },
        { label: 'Worktrees', slug: 'guide/worktrees' },
      ]),
      { label: 'Attachments', slug: 'guide/attachments' },
      { label: 'Commands and skills', slug: 'guide/commands' },
      topic('Claude Code, Antigravity and previews', 'guide/runtimes', [
        { label: 'Devin', slug: 'guide/devin' },
        { label: 'Kiro', slug: 'guide/kiro' },
      ]),
      { label: "Claude Code's adapter", slug: 'guide/claude-code-adapter' },
      { label: 'Switching models', slug: 'guide/switching-models' },
    ],
  },
  {
    label: 'In a conversation',
    collapsed: true,
    items: [
      { label: 'Steering a turn', slug: 'guide/steering' },
      { label: 'Suggested next message', slug: 'guide/suggested-message' },
      { label: 'Edit, retry and branches', slug: 'guide/branches' },
      { label: 'Rewind', slug: 'guide/rewind' },
      { label: 'Questions with a timeout', slug: 'guide/questions' },
      { label: 'Secrets the agent asks for', slug: 'guide/secrets' },
      { label: 'Background work', slug: 'guide/background-work' },
      { label: 'Triggers', slug: 'guide/triggers' },
      { label: 'Images, diagrams and forms', slug: 'guide/replies' },
      { label: 'Find and search', slug: 'guide/find' },
      { label: 'What was shared', slug: 'guide/shared' },
      { label: 'Long sessions', slug: 'guide/long-sessions' },
    ],
  },
  {
    label: 'Agents and leads',
    collapsed: true,
    items: [
      topic('Child sessions and subagents', 'guide/child-sessions', [
        { label: 'Subagents', slug: 'guide/subagents' },
        { label: 'Questions from child sessions', slug: 'guide/child-session-questions' },
        { label: 'Messages between sessions', slug: 'guide/session-messages' },
        { label: 'Child session settings', slug: 'guide/child-session-settings' },
        { label: 'Families in the session list', slug: 'guide/session-families' },
      ]),
      topic('Leads', 'guide/leads', [
        { label: "A lead's projects", slug: 'guide/lead-projects' },
        { label: 'Workstreams', slug: 'guide/workstreams' },
      ]),
      { label: 'Bots', slug: 'guide/bots' },
    ],
  },
  {
    label: 'Machines',
    collapsed: true,
    items: [
      { label: 'Remote machines', slug: 'guide/machines' },
      { label: 'Sync settings', slug: 'guide/sync-settings' },
      topic('Linked machines', 'guide/linked-machines', [
        { label: 'Adding every linked machine', slug: 'guide/adding-linked-machines' },
        { label: 'Setting up a new machine', slug: 'guide/new-machine' },
        { label: 'Every linked machine at once', slug: 'guide/every-linked-machine' },
        { label: 'What a linked machine may do', slug: 'guide/machine-access' },
        { label: 'Sessions on other machines', slug: 'guide/sessions-on-other-machines' },
        { label: 'Online, asleep and unreachable', slug: 'guide/machine-states' },
      ]),
      topic('In a browser', 'guide/browser', [
        { label: 'From another machine', slug: 'guide/browser-remote' },
        { label: 'Links to sessions', slug: 'guide/session-links' },
        { label: "What a browser can't do", slug: 'guide/browser-limits' },
      ]),
    ],
  },
  {
    label: 'Tools in a session',
    collapsed: true,
    items: [
      { label: 'Terminal', slug: 'guide/terminal' },
      topic("The agent's browser", 'guide/agent-browser', [
        { label: 'Taking over the browser', slug: 'guide/browser-takeover' },
      ]),
      { label: 'Side chats', slug: 'guide/side-chats' },
      topic('Files and changes', 'guide/files-and-changes', [
        { label: 'File links', slug: 'guide/file-links' },
      ]),
      { label: 'Pull requests', slug: 'guide/pull-requests' },
    ],
  },
  {
    label: 'MCP, hooks and plugins',
    collapsed: true,
    items: [
      topic('MCP servers', 'guide/mcp-servers', [
        { label: 'MCP server keys', slug: 'guide/mcp-keys' },
        { label: 'MCP server sign-in', slug: 'guide/mcp-sign-in' },
      ]),
      { label: 'Hooks', slug: 'guide/hooks' },
      { label: 'Plugins', slug: 'guide/plugins' },
      { label: 'Skills', slug: 'guide/skills' },
      { label: 'Instructions and prompts', slug: 'guide/prompts' },
      { label: 'Agent definitions', slug: 'guide/agent-definitions' },
      { label: 'Trusting a project', slug: 'guide/project-trust' },
    ],
  },
  {
    label: 'Settings',
    collapsed: true,
    items: [
      { label: 'Settings', slug: 'guide/settings' },
      topic('Appearance', 'guide/appearance', [
        { label: 'Custom themes', slug: 'guide/custom-themes' },
      ]),
      topic('Custom panels', 'guide/custom-panels', [
        { label: "A panel's program", slug: 'guide/panel-program' },
        { label: "A panel's view", slug: 'guide/panel-view' },
        { label: 'Panel components', slug: 'guide/panel-components' },
        { label: 'Panel controls', slug: 'guide/panel-controls' },
        { label: 'Share a panel', slug: 'guide/panel-sharing' },
      ]),
      { label: 'Providers and sign-in', slug: 'guide/providers' },
      { label: 'Usage limits', slug: 'guide/limits' },
      { label: 'Source control', slug: 'guide/source-control' },
      { label: 'The daemon', slug: 'guide/daemon' },
    ],
  },
  {
    label: 'Reference',
    collapsed: true,
    items: [
      topic('Keyboard shortcuts', 'guide/keys', [
        { label: 'Terminal shortcuts', slug: 'guide/terminal-keys' },
      ]),
      topic('Rho versions', 'guide/versions', [
        { label: 'Older Rho versions', slug: 'guide/versions-older' },
      ]),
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
