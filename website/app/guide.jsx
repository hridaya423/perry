'use client';
import { useRef, useState, useCallback } from 'react';
import { Lights, Pointer, Swift } from './marks';
import { skyPDF } from '../src/pdf';

export default function Guide() {
  const [mode, setMode] = useState('show');
  const [done, setDone] = useState(false);
  const sky = useRef(null),
    action = useRef(null),
    replay = useRef(null),
    timer = useRef(null),
    first = useRef(null);
  const bind = useCallback((node) => {
    if (node) return () => clearTimeout(timer.current);
  }, []);
  function finish() {
    clearTimeout(timer.current);
    const focused = document.activeElement === action.current;
    setDone(true);
    if (focused) requestAnimationFrame(() => replay.current?.focus({ preventScroll: true }));
  }
  function choose(next) {
    clearTimeout(timer.current);
    setMode(next);
    setDone(false);
    if (next === 'auto')
      timer.current = setTimeout(finish, matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 790);
  }
  function save() {
    const url = URL.createObjectURL(skyPDF(sky.current));
    const link = document.createElement('a');
    link.href = url;
    link.download = 'Clouds.pdf';
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
  }
  return (
    <section className="guide" aria-labelledby="point-title" data-mode={mode} data-done={done} ref={bind}>
      <canvas className="canopy" aria-hidden="true" data-sky="canopy" />
      <div className="point-copy">
        <h2 id="point-title">
          Right <br />
          there.
        </h2>
        <p>
          Perry points to the next step.
          <br />
          Click it yourself or let Perry finish.
        </p>
        <div className="modes" role="group" aria-label="PDF export demo">
          <button ref={first} aria-pressed={mode === 'show'} onClick={() => choose('show')}>
            Show me
          </button>
          <button aria-pressed={mode === 'auto'} onClick={() => choose('auto')}>
            Do it for me
          </button>
        </div>
      </div>
      <div className="preview">
        <canvas ref={sky} data-sky="print" aria-label="Clouds at sunrise" />
        <div className="toolbar">
          <Lights />
          <svg aria-hidden="true" viewBox="0 0 24 24">
            <rect x="2" y="3" width="20" height="18" rx="3" />
            <circle cx="8" cy="9" r="2" />
            <path d="m3 18 6-5 4 3 4-5 5 5" />
          </svg>
          Clouds.jpg
          <svg aria-hidden="true" viewBox="0 0 24 24">
            <path d="M6 1v17h17M1 6h17v17" />
          </svg>
          <svg aria-hidden="true" viewBox="0 0 24 24">
            <path d="M2 5h20M2 12h20M2 19h20" />
            <circle cx="7" cy="5" r="2" />
            <circle cx="16" cy="12" r="2" />
            <circle cx="10" cy="19" r="2" />
          </svg>
        </div>
        <div className="menu" inert={done}>
          <div className="options" aria-hidden="true">
            Save
            <br />
            Duplicate
            <br />
            Rename…
          </div>
          <button className="export" ref={action} onClick={finish}>
            Export as PDF…
          </button>
          <span className="pointer" aria-hidden="true">
            <Pointer />
            <span>
              <Swift />
              Here
            </span>
          </span>
        </div>
        {done && (
          <div className="receipt">
            <div role="status">
              <b>✓</b> Clouds.pdf
            </div>
            <button
              ref={replay}
              onClick={() => {
                choose('show');
                first.current.focus({ preventScroll: true });
              }}
            >
              Replay
            </button>
            <button className="save" onClick={save}>
              Save PDF
            </button>
          </div>
        )}
      </div>
    </section>
  );
}
