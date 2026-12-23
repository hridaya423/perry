import { SITE, REPO, WRITEUP, title, description } from './release';
const AUTHOR = 'https://www.hridya.tech/#person';
export function structuredData({ version, dmg, release, faq }) {
  const shot = (file, caption) => ({
    '@type': 'ImageObject',
    url: `https://raw.githubusercontent.com/${REPO}/main/.github/assets/${file}`,
    caption,
  });

  const graph = {
    '@context': 'https://schema.org',
    '@graph': [
      {
        '@type': 'WebSite',
        '@id': `${SITE}#website`,
        url: SITE,
        name: 'Perry',
        inLanguage: 'en',
        publisher: { '@id': AUTHOR },
      },
      {
        '@type': 'Person',
        '@id': AUTHOR,
        name: 'Hridya Agrawal',
        url: 'https://www.hridya.tech',
        sameAs: [
          'https://github.com/hridaya423',
          'https://www.linkedin.com/in/hridya-agrawal-067236317/',
          'https://x.com/hridyaagrawal',
        ],
      },
      {
        '@type': 'WebPage',
        '@id': `${SITE}#webpage`,
        url: SITE,
        name: title,
        description,
        inLanguage: 'en',
        isPartOf: { '@id': `${SITE}#website` },
        about: { '@id': `${SITE}#app` },
        primaryImageOfPage: { '@type': 'ImageObject', url: `${SITE}og.png`, width: 1200, height: 630 },
        dateModified: new Date().toISOString(),
      },
      {
        '@type': 'SoftwareApplication',
        '@id': `${SITE}#app`,
        name: 'Perry',
        url: SITE,
        description,
        applicationCategory: 'UtilitiesApplication',
        applicationSubCategory: 'AI assistant',
        operatingSystem: 'macOS 14 or later',
        processorRequirements: 'Apple silicon (arm64)',
        softwareVersion: version,
        datePublished: release.published_at,
        releaseNotes: release.html_url,
        downloadUrl: dmg.browser_download_url,
        installUrl: dmg.browser_download_url,
        fileSize: `${Math.round(dmg.size / 1048576)} MB`,
        license: 'https://www.apache.org/licenses/LICENSE-2.0',
        isAccessibleForFree: true,
        offers: {
          '@type': 'Offer',
          price: '0',
          priceCurrency: 'USD',
          availability: 'https://schema.org/InStock',
        },
        author: { '@id': AUTHOR },
        image: `${SITE}og.png`,
        screenshot: [
          shot('guide.png', 'A guide step in the notch with Done and Do it for me buttons'),
          shot('task.png', 'A running task in the notch with Pause, Take over and Stop'),
        ],
        featureList: [
          'Points at each control in any Mac app, one step at a time',
          'Does the task for you while you watch, with a stop button in reach',
          'Answers questions about the window in front of you',
          'Saves a task you show it once as a routine',
          'Works with a ChatGPT or Claude plan, an API key, or a model on your Mac',
          'Asks once before any action you cannot undo',
        ],
        sameAs: [`https://github.com/${REPO}`, WRITEUP],
        subjectOf: { '@type': 'TechArticle', url: WRITEUP },
      },
      {
        '@type': 'FAQPage',
        '@id': `${SITE}#faq`,
        isPartOf: { '@id': `${SITE}#webpage` },
        mainEntity: faq.map(({ q, a }) => ({
          '@type': 'Question',
          name: q,
          acceptedAnswer: { '@type': 'Answer', text: a },
        })),
      },
    ],
  };
  return JSON.stringify(graph).replace(/</g, '\\u003c');
}
