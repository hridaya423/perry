import { SITE } from './release';
export const dynamic = 'force-static';
export default function robots() {
  const crawlers = [
    '*',
    'Googlebot',
    'Bingbot',
    'Applebot',
    'DuckDuckBot',
    'OAI-SearchBot',
    'ChatGPT-User',
    'GPTBot',
    'Claude-SearchBot',
    'Claude-User',
    'ClaudeBot',
    'PerplexityBot',
    'Google-Extended',
    'Applebot-Extended',
    'CCBot',
  ];
  return { rules: crawlers.map((userAgent) => ({ userAgent, allow: '/' })), sitemap: SITE + 'sitemap.xml' };
}
