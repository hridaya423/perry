'use client';
import { Lights } from './marks';
import { attachFinder } from '../src/finder';

const models = [
  ['Icons', 'M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z'],
  ['List', 'M3 6h1m4 0h13M3 12h1m4 0h13M3 18h1m4 0h13'],
  ['Columns', 'M4 4h16v16H4zM9 4v16M15 4v16'],
];
const files = [
  ['dawn', 'Dawn'],
  ['noon', 'Noon'],
  ['evening', 'Dusk'],
];

export default function Finder() {
  return (
    <section className="speed" aria-labelledby="speed-title" ref={attachFinder}>
      <div className="speed-copy">
        <h2 id="speed-title">Already on it.</h2>
        <p>
          Perry starts looking for controls while you speak. Familiar commands can run without waiting for a
          model.
        </p>
      </div>
      <div className="example">
        <div className="saying">
          <svg className="wave" aria-hidden="true" viewBox="0 0 600 220">
            {Array.from({ length: 60 }, (_, i) => {
              const bell = (x, r) => Math.exp(-(((i - x) / r) ** 2));
              const h =
                5 +
                (72 * bell(10, 5) +
                  177 * bell(18, 5) +
                  79 * bell(31, 8) +
                  93 * bell(45, 5) +
                  28 * bell(53, 4)) *
                  (0.77 + 0.23 * Math.sin(i * 5.6));
              return (
                <rect
                  key={i}
                  x={i * 10}
                  y={110 - h / 2}
                  width="4.8"
                  height={h}
                  rx="2.4"
                  fill="currentColor"
                />
              );
            })}
          </svg>
          <p aria-live="polite">“Show it as a list”</p>
        </div>
        <div className="finder">
          <div className="toolbar">
            <Lights />
            Flights
            <div className="views" role="group" aria-label="Finder demo view">
              {models.map(([label, d], i) => (
                <button key={label} aria-label={label} title={label} aria-pressed={i === 1}>
                  <svg aria-hidden="true" viewBox="0 0 24 24">
                    <path d={d} />
                  </svg>
                </button>
              ))}
            </div>
          </div>
          <div className="files list">
            {files.map(([id, name]) => (
              <div key={id}>
                <canvas aria-hidden="true" data-sky={id} />
                <span>{name}.jpg</span>
              </div>
            ))}
          </div>
        </div>
        <canvas className="signal" aria-hidden="true" />
      </div>
      <div className="player">
        <button type="button" className="play" aria-label="Play Finder demo" title="Play Finder demo" />
        <span>Finder</span>
        <input type="range" min="0" max="1000" defaultValue="600" aria-label="Finder demo position" />
        <button className="rate" title="Toggle demo speed">
          1×<span> Demo</span>
        </button>
        <button type="button" className="prev" aria-label="Previous demo" title="Previous demo" />
        <button type="button" className="next" aria-label="Next demo" title="Next demo" />
      </div>
    </section>
  );
}
