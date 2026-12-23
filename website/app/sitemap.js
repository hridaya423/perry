import { SITE, updated } from './release';
import { guides } from './guides';
export const dynamic = 'force-static';
export default function sitemap() {
  return [
    { url: SITE, lastModified: updated },
    ...guides.map((guide) => ({ url: SITE + guide.path, lastModified: guide.updated })),
  ];
}
