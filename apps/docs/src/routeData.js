// The landing page has no sidebar beside it, but on a phone it still needs the menu that the
// sidebar becomes. So it gets the sidebar, and starling-mono.css hides it on wide screens.
import { defineRouteMiddleware } from "@astrojs/starlight/route-data";

export const onRequest = defineRouteMiddleware((context) => {
  const route = context.locals.starlightRoute;
  if (route.entry.data.template === "splash") route.hasSidebar = true;
});
