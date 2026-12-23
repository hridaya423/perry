import { SITE } from './release';
export const dynamic = 'force-static';
export default function sitemap() {
  return [{ url: SITE, lastModified: new Date() }];
}
