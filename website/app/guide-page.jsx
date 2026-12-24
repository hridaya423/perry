import { getRelease, GITHUB, SITE, socialImage, LICENSE, firstBetaLicense } from './release';
import { guide, guides } from './guides';
import { guideData } from './structured-data';
import { Wordmark, Download, Swift } from './marks';
import './guides.css';
import { Burn } from './versus';

export function guideMetadata(path) {
  const { title, description } = guide(path);
  const url = SITE + path;
  const images = [socialImage];
  return {
    title,
    description,
    alternates: { canonical: url },
    openGraph: {
      title,
      description,
      url,
      images,
      type: 'article',
      siteName: 'Perry',
      locale: 'en_US',
    },
    twitter: { title, description, images, card: 'summary_large_image' },
  };
}

export function More({ current }) {
  const open = current && (guide(current).under ?? current);
  return (
    <nav className="more" aria-label="Guides">
      {guides
        .filter(({ under }) => !under)
        .map(({ path, trail }) => (
          <a
            key={path}
            href={'/' + path}
            aria-current={path === open ? (path === current ? 'page' : 'true') : undefined}
          >
            {trail}
          </a>
        ))}
    </nav>
  );
}

function Wake() {
  return (
    <div className="contrail" aria-hidden="true">
      <svg viewBox="0 0 1000 120" preserveAspectRatio="none">
        <defs>
          <linearGradient id="contrail">
            <stop stopColor="#2b62ff" stopOpacity="0" />
            <stop offset=".45" stopColor="#4d7dff" stopOpacity=".55" />
            <stop offset=".8" stopColor="#ff812c" />
            <stop offset="1" stopColor="#ffe3bd" />
          </linearGradient>
        </defs>
        <path d="M0 96C340 104 690 82 1000 25L1000 29C690 94 340 109 0 96" fill="url(#contrail)" />
        <path d="M120 60C470 82 730 66 1000 38L1000 41C730 76 470 88 120 60" fill="url(#contrail)" />
        <path d="M60 116C420 114 740 98 966 58L964 62C740 106 420 120 60 116" fill="url(#contrail)" />
      </svg>
      <Swift />
    </div>
  );
}

export function SourceLicenses() {
  return (
    <>
      <a href={LICENSE.url}>{LICENSE.name}</a> on main.{' '}
      <a href={firstBetaLicense.url}>{firstBetaLicense.name}</a> in the v0.1.0 source tag.
    </>
  );
}

export function SkydiveAccess() {
  return (
    <p>
      Regular Skydive access requires an eligible ChatGPT Pro plan or Business Premium seat.{' '}
      {Date.now() < Date.parse('2027-01-02T18:00:00Z') && (
        <>
          Eligible Plus and Business Standard users can try it for up to 60 minutes a week until January 2,
          2027 at 10 a.m. Pacific. The Plus offer excludes the UK, EEA and Switzerland.{' '}
        </>
      )}
      <a href="https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows">
        Check current eligibility
      </a>.
    </p>
  );
}

export function Versus({ rival, rows }) {
  return (
    <table>
      <thead>
        <tr>
          <td />
          <th scope="col">Perry</th>
          <th scope="col">{rival}</th>
        </tr>
      </thead>
      <tbody>
        {rows.map(([label, perry, other]) => (
          <tr key={label}>
            <th scope="row">{label}</th>
            <td>{perry}</td>
            <td>{other}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function Sources({ links }) {
  return (
    <section className="sources">
      <h2>Sources</h2>
      <ul>
        {links.map(([name, href]) => (
          <li key={href}>
            <a href={href}>{name}</a>
          </li>
        ))}
      </ul>
    </section>
  );
}

export async function GuidePage({ path, lede, rival, rounds, show, hero, children }) {
  const page = guide(path);
  const { dmg } = await getRelease();
  const download = <Download href={dmg.browser_download_url} />;
  return (
    <div className={rounds ? 'guide-page versus' : 'guide-page'}>
      <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: guideData(page) }} />
      <a className="skip" href="#guide">
        Skip to content
      </a>
      <header>
        <Wordmark home />
        <nav aria-label="Main">
          <a href="/compare">Compare</a>
          <a href="/setup">Setup</a>
          <a href={GITHUB}>GitHub</a>
        </nav>
      </header>
      <main id="guide" tabIndex="-1">
        {rounds ? (
          <Burn rival={rival} rounds={rounds}>
            <h1>{page.heading}</h1>
            <div className="close">
              <p>{lede}</p>
              {download}
            </div>
          </Burn>
        ) : (
          (hero ?? (
            <>
              <h1>{page.heading}</h1>
              <Wake />
            </>
          ))
        )}
        {show}
        <article>
          {lede && !rounds && <p className="lede">{lede}</p>}
          {children}
          <p className="dated">
            Updated{' '}
            <time dateTime={page.updated}>
              {new Date(page.updated).toLocaleDateString('en-US', {
                dateStyle: 'long',
                timeZone: 'UTC',
              })}
            </time>{' '}
            by <a href="https://www.hridya.tech">Hridya Agrawal</a>, who makes Perry.
          </p>
        </article>
      </main>
      <footer>
        <div className="get">
          {download}
          <small>Free · macOS 14+ · Apple silicon</small>
        </div>
        <More current={path} />
      </footer>
    </div>
  );
}
