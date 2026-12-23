import { getRelease, GITHUB } from './release';
import { structuredData } from './structured-data';
import { Wordmark, Lettering } from './marks';
import Questions from './questions';
import Flight from './afterburn';
import Examples from './examples';
import Models from './models';
import Compare from './compare';
import Support from './support';
import Flock, { MotionSwitch } from './flock';

function Download({ href }) {
  return (
    <a data-get="" className="download" href={href}>
      <svg aria-hidden="true" viewBox="0 0 24 24" fill="currentColor">
        <path d="M17 1q0 5-5 5Q12 2 17 1M12 7C6 4 2 8 3 14s5 11 8 8q1-1 3 0 4 3 7-5-6-3-1-9-3-3-8-1" />
      </svg>
      Download for Mac
    </a>
  );
}

export default async function Home() {
  const data = await getRelease();
  const download = <Download href={data.dmg.browser_download_url} />;
  return (
    <>
      <script type="application/ld+json" dangerouslySetInnerHTML={{ __html: structuredData(data) }} />
      <a className="skip" href="#examples">
        Skip to examples
      </a>
      <MotionSwitch />
      <main>
        <section className="hero" aria-labelledby="headline">
          <header>
            <Wordmark />
            <nav aria-label="Main">
              <a href="#examples">Examples</a>
              <a href="#compare">Compare</a>
              <Support stars={data.stars} />
            </nav>
          </header>
          <h1 id="headline">
            Control your computer <span>in real time.</span>
          </h1>
          <Flight />
          <div className="hero-bottom">
            <p>
              Talk to Perry. It points, clicks and types as you speak.
              <br />
              <span>Free and open source.</span>
            </p>
            {download}
          </div>
        </section>
        <Examples />
        <Compare />
        <Models />
      </main>
      <footer>
        <Flock />
        <Support stars={data.stars} />
        <div className="bar">
          <span className="word" role="img" aria-label="Perry">
            <Lettering />
          </span>
          <nav aria-label="Footer">
            <a href={GITHUB}>GitHub</a>
            <Questions faq={data.faq} />
            <a href={GITHUB + '/releases'}>Releases</a>
            <a href={GITHUB + '/issues'}>Help</a>
          </nav>
          <div className="get">
            {download}
            <small>Free · macOS 14+ · Apple silicon</small>
          </div>
        </div>
      </footer>
    </>
  );
}
