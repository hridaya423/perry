import { getRelease, GITHUB } from './release';
import { structuredData } from './structured-data';
import { Wordmark, Lettering, Download } from './marks';
import Questions from './questions';
import Flight from './afterburn';
import Examples from './examples';
import Routine from './routine';
import Models from './models';
import Compare from './compare';
import Support from './support';
import { More } from './guide-page';
import Flock, { MotionSwitch } from './flock';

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
              <a href="#compare">Speed</a>
              <Support stars={data.stars} />
            </nav>
          </header>
          <h1 id="headline">
            Control your computer <span>in real time.</span>
          </h1>
          <Flight />
          <div className="hero-bottom">
            <p>
              Talk to Perry. It points, clicks and types for you.
              <br />
              <span>Free and open source.</span>
            </p>
            {download}
          </div>
        </section>
        <Examples />
        <Compare />
        <nav className="more rivals" aria-label="Compare Perry with other assistants">
          <a href="/compare">Compare all four</a>
          <a href="/skydive-alternative">Skydive</a>
          <a href="/heyclicky-alternative">HeyClicky</a>
          <a href="/freefall-alternative">Freefall</a>
        </nav>
        <Models />
        <Routine />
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
        <More />
      </footer>
    </>
  );
}
