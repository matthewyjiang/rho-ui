# AGENTS.md

Rules for work in `docs/`. Paths are from the repo root.

## Site

- `docs/` is also the docs site, built with Astro and Starlight and published to GitHub Pages from main (`npm run docs:dev` to preview).
- `docs/old-urls.txt` lists every URL the site has served: keep each one working, with a page or a redirect, and add to the list rather than remove from it.
- A page takes its title from its `title:` frontmatter, not a `#` heading.
- The homepage is `docs/src/pages/index.astro`, the top bar `docs/src/site.ts` and the sidebar `docs/src/nav.ts`.
- `docs/src/theme/` is a copy of rho's docs theme, shared by both sites: don't edit it here; change it in rho, then run `docs/sync-theme.sh`.

## User guide

- `docs/guide/` is the user guide. It covers what a user can't learn by using the app: setup, requirements, concepts, limits, and behavior that would surprise them. When a change alters any of those, update the guide.
- Don't narrate the UI (what a button does, what a row shows); the app shows that itself.
- Each guide page is one concept, named for the concept rather than where it sits in the window, and stays within 500 words (`docs/check-guide.mjs`).
- A Rho version a feature needs goes in `docs/guide/versions.md`, not inline.
- The guide's screenshots come from the headless UI tests through `uv run docs/shots.py`.
