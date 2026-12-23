'use client';

import { useRef, useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { reduced, onMotion } from '../src/motion';
import { Lettering } from './marks';
import FinishFlag from './finish-flag';
import { study, results } from './benchmarks';
import { raceMotion } from '../src/race-motion';
import './compare.css';

const views = ['OSWorld-50', 'Aim Trainer'];
const descriptions = [
  'Fifty desktop tasks with partial credit for progress.',
  'Time from a target appearing to the first click.',
];

function boardFor(view, mean) {
  const runs = results(view, mean);
  const aim = view === 'Aim Trainer';
  const end = Math.max(1, ...runs.map((run) => run.time));
  const tick = [1, 2, 4, 5, 8, 10, 20, 100].find((n) => n * 6 >= end) ?? Math.ceil(end / 6);
  const horizon = Math.ceil(end / tick) * tick;
  return {
    runs,
    horizon,
    grid: tick / horizon,
    stamps: Array.from({ length: horizon / tick + 1 }, (_, i) => i * tick),
    unit: aim ? 'ms' : 's',
    precision: aim ? 0 : mean ? 1 : 2,
    metric: aim ? 'Mean per target' : (mean ? 'Mean' : 'Median') + ' per task',
  };
}

function Reel({ index, children, className = '' }) {
  return (
    <div className={className ? 'reel ' + className : 'reel'}>
      {children.map((face, i) => (
        <div key={views[i]} aria-hidden={i !== index || undefined} style={{ '--face': i }}>
          {face}
        </div>
      ))}
    </div>
  );
}

function Entrant({ run }) {
  return (
    <div className="entrant">
      <strong>
        {run.name === 'Perry' ? (
          <>
            <Lettering withBird />
            <span className="brand-name">{run.name}</span>
          </>
        ) : (
          run.name
        )}
      </strong>
      <span>
        {run.input}
        {run.score && <b>{run.score}</b>}
      </span>
    </div>
  );
}

function Timeline({ boards, index }) {
  const active = boards[index];
  const perry = active.runs.at(-1);
  return (
    <div className="elapsed-chart" id="elapsed-chart" style={{ '--grid': active.grid * 100 + '%' }}>
      <Reel index={index} className="race-scale">
        {boards.map(({ metric, unit, stamps, horizon }) => (
          <div className="ruler" key={metric}>
            <span>{metric}</span>
            <div aria-hidden="true">
              {stamps.map((t) => (
                <span key={t} style={{ left: (t / horizon) * 100 + '%' }}>
                  {t}
                  {unit}
                </span>
              ))}
            </div>
          </div>
        ))}
      </Reel>
      <ol aria-label={active.metric}>
        {[0, 1, 2].map((rank) => {
          const extra = rank === 2;
          const entries = extra ? [boards[0]] : boards;
          const selected = extra ? 0 : index;
          const board = entries[selected];
          const run = board.runs[rank];
          return (
            <li key={rank} style={{ color: run.ink }} aria-hidden={(extra && index !== 0) || undefined}>
              <Reel index={selected}>
                {entries.map(({ runs }) => (
                  <Entrant key={runs[rank].name} run={runs[rank]} />
                ))}
              </Reel>
              <div className="spool" aria-hidden="true">
                <div
                  className="elapsed"
                  data-time={run.time}
                  style={{ '--rest': (run.time / board.horizon) * 100 + '%' }}
                >
                  <canvas width="1000" height="128" />
                  <svg viewBox="0 0 17 24">
                    <path
                      fill="currentColor"
                      d="M.5.6Q.36.07.9.44L16.6 11.6Q17.13 12 16.6 12.4L.9 23.56Q.36 23.93.5 23.4L4 12Z"
                    />
                  </svg>
                </div>
              </div>
              <Reel index={selected}>
                {entries.map(({ runs, unit, precision }) => (
                  <span className="finish" key={runs[rank].name}>
                    {runs[rank].time.toFixed(precision)}
                    <small>{unit}</small>
                  </span>
                ))}
              </Reel>
            </li>
          );
        })}
        <li data-unmeasured style={{ color: perry.ink }}>
          <Entrant run={perry} />
          <div className="spool" aria-hidden="true" />
          <span className="finish">—</span>
        </li>
      </ol>
    </div>
  );
}

function Timing({ os }) {
  const dialog = useRef(null);
  return (
    <div className="timing-notes">
      <p>
        <a href={study}>FlashCUA study</a>
        <span>
          {' · '}
          {os ? 'Percentages show average task scores.' : 'Each time is the average across 30 targets.'}
        </span>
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
        {os ? (
          <p>
            <a href="https://cuaspeedrun.com/">CUA-Speedrun</a> uses 50 OSWorld tasks. The timer starts when
            the instruction is sent and stops when the agent finishes or times out. Scores include partial
            credit.
          </p>
        ) : (
          <p>
            Human Benchmark Aim Trainer displays a new target after each hit. The study measured the delay
            from each target appearing to the click, including rendering. FlashCUA used Qwen4.
          </p>
        )}
        {os && (
          <p>
            The median is the middle time or the average of the middle pair. The mean averages all timed runs.
          </p>
        )}
      </dialog>
    </div>
  );
}

function useRaceScroll(track, still, boards) {
  const [index, setIndex] = useState(0);
  const progress = useRef(0);
  const motion = useRef(null);
  useLayoutEffect(() => {
    const controller = raceMotion(track.current, boards, progress, setIndex, still);
    motion.current = controller;
    return () => controller.dispose();
  }, [track, still, boards]);
  useLayoutEffect(() => {
    motion.current.show(index);
  }, [index, boards, still]);
  function choose(i) {
    if (i === index) return;
    if (still) setIndex(i);
    else motion.current.go(i);
  }
  return { index, choose, progress };
}

export default function Compare() {
  const track = useRef(null);
  const [mean, setMean] = useState(false);
  const [still, pause] = useState(false);
  const boards = useMemo(() => views.map((view) => boardFor(view, mean)), [mean]);
  const { index, choose, progress } = useRaceScroll(track, still, boards);
  const os = views[index] === 'OSWorld-50';
  useEffect(() => {
    const sync = () => pause(reduced());
    sync();
    return onMotion(sync);
  }, []);
  return (
    <section
      ref={track}
      id="compare"
      className="comparison"
      aria-labelledby="compare-title"
      data-still={still || undefined}
      style={{ '--extra': os ? '25%' : '0%', '--aim': os ? 0 : 1 }}
    >
      <div className="standings">
        <div className="photo-finish">
          <h2 id="compare-title">Who finished first?</h2>
          <FinishFlag still={still} progress={progress} />
        </div>
        <div className="events" role="group" aria-label="Benchmark">
          {views.map((item, i) => (
            <button
              key={item}
              aria-pressed={i === index}
              aria-controls="elapsed-chart"
              onClick={() => choose(i)}
            >
              {item}
            </button>
          ))}
          <i aria-hidden="true" />
        </div>
        <div className="test-head">
          <Reel index={index} className="race-description">
            {descriptions.map((text) => (
              <p key={text}>{text}</p>
            ))}
          </Reel>
          <div className="averages" role="group" aria-label="Time per task" inert={!os}>
            <button aria-pressed={!mean} onClick={() => setMean(false)}>
              Median
            </button>
            <button aria-pressed={mean} onClick={() => setMean(true)}>
              Mean
            </button>
          </div>
        </div>
        <Timeline boards={boards} index={index} />
        <Timing os={os} />
      </div>
    </section>
  );
}
