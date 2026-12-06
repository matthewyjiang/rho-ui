// Sätteri plugins that keep the Markdown VitePress understood working on
// Starlight. They see the Markdown body only.
//
// - ```mermaid fences become `<pre class="mermaid" data-pagefind-ignore>`
//   holding the diagram source, which the shared theme's MarkdownContent
//   renders in the browser (mermaidBlocks, an mdast plugin, so Expressive
//   Code never sees them). Search leaves the source out of its index.
//
// The rest is the default export, a hast plugin:
//
// - Root-relative links and images get the site's base, so
//   `[Install](/guide/install)` and `![](/shots/x.webp)` work under the base.
// - Relative links to Markdown files drop `.md`, so `guide/install.md#update`
//   (which GitHub follows too) points at the built page.
// - Headings get the ids VitePress gave them (its slugify, `-1` on repeats),
//   so links to a section keep working. A heading ending in `{#id}` takes that
//   id, and the suffix is dropped.

// VitePress's slugify (@mdit-vue/shared).
const slugify = (text) =>
  text
    .normalize('NFKD')
    .replace(/[\u0300-\u036F]/g, '')
    .replace(/[\u0000-\u001f]/g, '')
    .replace(/[\s~`!@#$%^&*()\-_+=[\]{}|\\;:"'“”‘’<>,.?/]+/g, '-')
    .replace(/-{2,}/g, '-')
    .replace(/^-+|-+$/g, '')
    .replace(/^(\d)/, '_$1')
    .toLowerCase();

const escapeHtml = (text) =>
  text.replace(/[&<>]/g, (char) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[char]);

// An `html` node is written out as is, so the diagram source keeps its braces
// and indentation.
export const mermaidBlocks = {
  name: 'mermaid-blocks',
  code(node) {
    if (node.lang !== 'mermaid') return undefined;
    // data-pagefind-ignore keeps diagram source out of the search index.
    return { type: 'html', value: `<pre class="mermaid" data-pagefind-ignore>${escapeHtml(node.value)}</pre>` };
  },
};

export default function vitepressCompat({ base }) {
  const prefix = base.replace(/\/$/, '');

  const fixUrl = (url) => {
    if (typeof url !== 'string' || /^[a-z][a-z0-9+.-]*:/i.test(url) || url.startsWith('//')) {
      return url;
    }
    const page = url.replace(/\.md(?=[#?]|$)/, '');
    const rooted = page.startsWith('/') && page !== prefix && !page.startsWith(`${prefix}/`);
    return rooted ? prefix + page : page;
  };

  const fixAttribute = (attribute) => (node, ctx) => {
    const url = node.properties?.[attribute];
    const fixed = fixUrl(url);
    if (fixed !== url) ctx.setProperty(node, attribute, fixed);
  };

  // Sätteri calls this once per document.
  return () => {
    // Ids given so far in this document, for VitePress's `-1` suffixes.
    const used = new Set();
    const uniqueId = (slug) => {
      let id = slug;
      for (let n = 1; used.has(id); n++) id = `${slug}-${n}`;
      used.add(id);
      return id;
    };

    return {
      name: 'vitepress-compat',
      element: [
        { filter: ['a'], visit: fixAttribute('href') },
        { filter: ['img'], visit: fixAttribute('src') },
        {
          filter: ['h1', 'h2', 'h3', 'h4', 'h5', 'h6'],
          visit(node, ctx) {
            const last = node.children?.at(-1);
            const match = last?.type === 'text' && last.value.match(/\s*\{#([\w-]+)\}\s*$/);
            if (match) {
              ctx.replaceNode(last, { type: 'text', value: last.value.slice(0, match.index) });
              ctx.setProperty(node, 'id', uniqueId(match[1]));
            } else {
              ctx.setProperty(node, 'id', uniqueId(slugify(ctx.textContent(node))));
            }
          },
        },
      ],
    };
  };
}
