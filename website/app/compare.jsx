'use client';

import { useRef, useEffect, useState } from 'react';
import { reduced, onMotion } from '../src/motion';
import { Lettering } from './marks';
import FinishFlag from './finish-flag';
import { drawTrail } from '../src/race-trail';
import './compare.css';

const horizon = 600;
const stamps = [0, 100, 200, 300, 400, 500, 600];
const runs = [
  { name: 'Perry', input: 'Version 0.2.0', time: 98, ink: '#ff8028' },
  { name: 'FlashCUA', input: 'Qwen4-35B-A3B', time: 219, ink: '#6397ff' },
  { name: 'Skydive', input: 'OpenAI', time: 504, ink: '#ffbb7b' },
];

function Trail({ run }) {
  const canvas = useRef(null);
  useEffect(() => {
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.at(-1).isIntersecting) return;
        observer.disconnect();
        drawTrail(canvas.current, run.ink);
      },
      { rootMargin: '320px' },
    );
    observer.observe(canvas.current);
    return () => observer.disconnect();
  }, [run]);
  return (
    <div className="spool" aria-hidden="true">
      <div className="elapsed" style={{ width: (run.time / horizon) * 100 + '%' }}>
        <canvas width="1000" height="128" ref={canvas} />
        <svg viewBox="0 0 17 24">
          <path
            fill="currentColor"
            d="M.5.6Q.36.07.9.44L16.6 11.6Q17.13 12 16.6 12.4L.9 23.56Q.36 23.93.5 23.4L4 12Z"
          />
        </svg>
      </div>
    </div>
  );
}

function Timing() {
  const dialog = useRef(null);
  return (
    <div className="timing-notes">
      <p>
        <a href="https://cmu-l3.github.io/blog/2026/flashcua/">FlashCUA study</a>
        <span>{' · '}Perry’s AI picks the target once, then Perry follows it on your Mac. The others ask their AI for every click.</span>
      </p>
      <button aria-haspopup="dialog" onClick={() => dialog.current.showModal()}>
        How timing works
      </button>
      <dialog
        ref={dialog}
        aria-labelledby="timing-title"
        onClick={(e) => {
          if (e.target === dialog.current) dialog.current.close();
        }}
      >
        <form method="dialog">
          <h3 id="timing-title">How timing works</h3>
          <button aria-label="Close timing details">×</button>
        </form>
        <p>
          Human Benchmark Aim Trainer shows a new target after each hit. After 30 targets, the site gives the average
          time per target.
        </p>
        <p>
          We ran Perry 0.2.0’s code in Safari on a Mac mini. Three runs in a row scored 97, 106 and 92 ms, an average of 98 ms.
        </p>
        <p>
          FlashCUA and Skydive’s times come from the FlashCUA study. We didn’t run them ourselves, and they used
          different computers. FlashCUA used Qwen4.
        </p>
      </dialog>
    </div>
  );
}

export default function Compare() {
  const [still, pause] = useState(false);
  useEffect(() => {
    const sync = () => pause(reduced());
    sync();
    return onMotion(sync);
  }, []);
  return (
    <section id="compare" className="comparison" aria-labelledby="compare-title">
      <div className="photo-finish">
        <h2 id="compare-title">Who finished first?</h2>
        <FinishFlag still={still} />
      </div>
      <p className="race-description">
        <b>Aim Trainer</b> Time from a target appearing to the first click.
      </p>
      <div className="elapsed-chart" style={{ '--grid': 100 / 6 + '%' }}>
        <div className="ruler">
          <span>Mean per target</span>
          <div aria-hidden="true">
            {stamps.map((t) => (
              <span key={t} style={{ left: (t / horizon) * 100 + '%' }}>
                {t}ms
              </span>
            ))}
          </div>
        </div>
        <ol aria-label="Mean per target">
          {runs.map((run) => (
            <li key={run.name} style={{ color: run.ink }}>
              <div className="entrant">
                <strong>
                  {run.name === 'Perry' ? (
                    <>
                      <Lettering withBird />
                      <span className="brand-name">Perry</span>
                    </>
                  ) : (
                    run.name
                  )}
                </strong>
                <span>{run.input}</span>
              </div>
              <Trail run={run} />
              <span className="finish">
                {run.time}
                <small>ms</small>
              </span>
            </li>
          ))}
        </ol>
      </div>
      <Timing />
    </section>
  );
}
