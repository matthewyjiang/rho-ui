import { defineRouteMiddleware } from '@astrojs/starlight/route-data';

// Pages build to `page.html`, but the site links to them without `.html`
// (`build.format: 'preserve'`), as VitePress did. Starlight builds the
// canonical and og:url from the file's path, so drop `.html` there too, and
// `index` for the homepage.
export const onRequest = defineRouteMiddleware(({ locals }) => {
  for (const { attrs } of locals.starlightRoute.head) {
    const key =
      attrs?.rel === 'canonical' ? 'href' : attrs?.property === 'og:url' ? 'content' : null;
    const url = key && attrs?.[key];
    if (typeof url === 'string') attrs[key] = url.replace(/(?:(?<=\/)index)?\.html$/, '');
  }
});
