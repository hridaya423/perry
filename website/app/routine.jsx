'use client';
import { useEffect, useState } from 'react';
import { onMotion, reduced } from '../src/motion';
import { Pointer, Swift } from './marks';
import './routine.css';

const steps = ['Open the folder', 'Select the photo', 'Attach it to a draft'];

function Film() {
  const [frame, setFrame] = useState(3);
  const [playing, setPlaying] = useState(false);

  useEffect(() => {
    if (!playing) return;
    const timer = setTimeout(() => {
      setFrame(frame + 1);
      if (frame === 2) setPlaying(false);
    }, 1250);
    return () => clearTimeout(timer);
  }, [playing, frame]);

  function seek(step) {
    setPlaying(false);
    setFrame(step);
  }

  return (
    <section id="routines" aria-labelledby="routines-title" data-frame={frame}>
      <div className="film-copy">
        <h2 id="routines-title">Show Perry once.</h2>
        <p>Save the steps. Run them again anytime.</p>
      </div>
      <div className="film-strip">
        <img
          loading="lazy"
          decoding="async"
          src="/routine.webp"
          width="1344"
          height="842"
          alt="A strip of film shows a photo moving from a Finder folder to an email draft."
        />
        {steps.map((step, index) => (
          <button key={step} aria-label={step} aria-pressed={index === frame} onClick={() => seek(index)} />
        ))}
        <span className="projection">{frame === 3 ? <Swift /> : <Pointer />}</span>
      </div>
      <div className="transport">
        <button
          onClick={() => {
            if (frame === 3) setFrame(0);
            setPlaying(!playing);
          }}
        >
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path fill="currentColor" d={playing ? 'M3 2h5v16H3zM12 2h5v16h-5z' : 'M3 1L19 10 3 19Z'} />
          </svg>
          {playing ? 'Pause' : frame === 3 ? 'Replay routine' : 'Play routine'}
        </button>
        <div className="timeline">
          <input
            type="range"
            aria-label="Routine step"
            min="0"
            max="3"
            value={frame}
            aria-valuetext={steps[frame] ?? 'Draft ready'}
            onChange={(e) => seek(e.target.valueAsNumber)}
          />
        </div>
        <span role="status">{steps[frame] ?? 'Draft ready'}</span>
      </div>
    </section>
  );
}

const marks = [
  ['Circle', 'M34 9C-9 13-6 57 41 57C119 57 112-1 49 6Q28 8 20 15'],
  ['Underline', 'M8 54Q48 51 92 53'],
  ['Point to', 'M4 61Q1 39 32 28M20 26L33 28 27 39'],
];

function Office() {
  const [feature, select] = useState('Background tasks');
  const [hour, setHour] = useState(9);
  const [queued, setQueued] = useState(false);
  const [kept, setKept] = useState(true);
  const [mark, setMark] = useState(0);
  const time = (hour % 12 || 12) + (hour % 24 < 12 ? ' AM' : ' PM');
  const details = {
    Schedules: [
      'Get a daily inbox summary. Your Mac needs to be awake and unlocked.',
      'Every day at ' + time,
      () => setHour(hour + 3),
    ],
    'Background tasks': [
      queued
        ? 'The fourth job waits until one of the three finishes.'
        : 'Perry can work on three jobs while you get on with yours.',
      queued ? 'Remove fourth job' : 'Add a fourth job',
      () => setQueued(!queued),
    ],
    Memory: [
      'Memory starts off. Turn it on and Perry keeps your preferences on your Mac.',
      (kept ? 'Forget' : 'Remember') + ' “Window seat”',
      () => setKept(!kept),
    ],
    Drawing: [
      'Ask where something is. Perry can mark it right in the app you’re using.',
      marks[(mark + 1) % marks.length][0] + ' the wing',
      () => setMark((mark + 1) % marks.length),
    ],
  };
  const [description, action, change] = details[feature];

  return (
    <section id="office" aria-labelledby="office-title">
      <h2 id="office-title">
        Meanwhile,
        <br />
        on your Mac.
      </h2>
      <div className="features" role="group" aria-label="Explore Perry’s features">
        {Object.keys(details).map((name) => (
          <button key={name} aria-pressed={feature === name} onClick={() => select(name)}>
            {name}
          </button>
        ))}
      </div>
      <div className="rooms" data-room={feature}>
        <img
          loading="lazy"
          decoding="async"
          src="/office.webp"
          width="800"
          height="800"
          alt="Three swifts at work in a Finder folder. One writes, one files and one draws."
        />
        <svg aria-hidden="true" viewBox="0 0 1254 1254">
          <defs>
            <radialGradient id="clock-face" cx=".3" cy=".75" r=".84">
              <stop stopColor="#ff951b" />
              <stop offset="1" stopColor="#ef5800" />
            </radialGradient>
          </defs>
          <g transform="translate(794 263)" stroke="#321502" strokeLinecap="round">
            <circle r="60" fill="url(#clock-face)" stroke="none" />
            {Array.from({ length: 12 }, (_, i) => (
              <path d="M0 -54v9" transform={`rotate(${30 * i})`} strokeWidth="2" key={i} />
            ))}
            <path d="M0 0V-43" strokeWidth="4" />
            <path
              className="hour-hand"
              d="M0 0V-29"
              strokeWidth="6"
              style={{ transform: `rotate(${hour * 30}deg)` }}
            />
            <circle r="5" fill="#f7b15d" strokeWidth="3" />
          </g>
          {feature === 'Drawing' && (
            <path
              className="wing-mark"
              key={mark}
              d={marks[mark][1]}
              pathLength="1"
              transform="translate(668 702) scale(2.45)"
              stroke="#cc3105"
              strokeWidth="3"
              strokeLinecap="round"
              fill="none"
            />
          )}
        </svg>
        {['Schedules', 'Memory', 'Drawing'].map((name) => (
          <button
            key={name}
            aria-label={feature === name ? action : 'Explore ' + name}
            onClick={() => (feature === name ? change() : select(name))}
          />
        ))}
        {feature === 'Memory' && kept && <span className="slip">Window seat</span>}
        {feature === 'Background tasks' && queued && (
          <span className="waiting">
            <Swift />
            Waiting
          </span>
        )}
      </div>
      <div className="feature-copy">
        <p aria-live="polite">{description}</p>
        <button className="try-feature" onClick={change}>
          {action} <span aria-hidden="true">↻</span>
        </button>
      </div>
    </section>
  );
}

export default function Routine() {
  const [paused, setPaused] = useState(false);
  useEffect(() => {
    const update = () => setPaused(reduced());
    update();
    return onMotion(update);
  }, []);
  return (
    <div className="encore" data-paused={paused || undefined}>
      <Film />
      <Office />
    </div>
  );
}
