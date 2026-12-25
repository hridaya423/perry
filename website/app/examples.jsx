'use client';
import { useEffect, useRef, useState } from 'react';
import { letters, wordMatrix } from '../src/identity';
import { Pointer, Swift } from './marks';
import { onMotion, reduced } from '../src/motion';
import { arrowPath } from '../src/flight/swift';
import { exposure } from '../src/flight/exposure';
import { skyPDF } from '../src/pdf';

const samples = ['Start a stopwatch', 'Export a PDF', 'Write a note'];
const duration = 3200;
function Clock() {
  return (
    <svg className="clock" aria-hidden="true" viewBox="0 0 100 100">
      <defs>
        <linearGradient id="face" x2="1" y2="1">
          <stop stopColor="#423d39" />
          <stop offset=".48" stopColor="#171619" />
          <stop offset="1" stopColor="#09090a" />
        </linearGradient>
      </defs>
      <rect width="98" height="98" x="1" y="1" rx="24" stroke="#494646" fill="url(#face)" />
      {Array.from({ length: 12 }, (_, i) => (
        <text
          key={i}
          x={(50 + 35 * Math.sin((i * Math.PI) / 6)).toFixed(3)}
          y={(54 - 35 * Math.cos((i * Math.PI) / 6)).toFixed(3)}
          textAnchor="middle"
          fontSize="12"
          fill="white"
        >
          {i || 12}
        </text>
      ))}
      <path stroke="white" strokeWidth="4" strokeLinecap="round" d="M32 39L50 50 71 35" />
      <path stroke="#ff8227" strokeWidth="2" d="M49 44L55 92" />
      <circle cx="50" cy="50" r="3" fill="#ff8227" />
    </svg>
  );
}
function Tools() {
  return (
    <span className="tools" aria-hidden="true">
      {[
        'M3 12h18M12 2q-10 10 0 20 10-10 0-20',
        'M3 5l3-3M21 5l-3-3M12 7v6l3 1M5 21l2-2m10 0 2 2',
        'M6 2h12c0 7-5 8-5 10s5 4 5 10H6c0-6 5-8 5-10S6 9 6 2Z',
        'M12 8v5m-2-11h4m-2 0v3m6 2 2-2',
      ].map((d, i) => (
        <svg
          key={i}
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.6"
          strokeLinecap="round"
        >
          {i !== 2 && <circle cx="12" cy={i === 3 ? 13.5 : 12} r={i === 0 ? 10 : 8.5} />}
          <path d={d} />
        </svg>
      ))}
    </span>
  );
}

function Stopwatch() {
  const [running, setRunning] = useState(true);
  const elapsed = useRef(0),
    display = useRef(null);
  useEffect(() => {
    if (!running) return;
    const start = performance.now();
    const update = () => {
      const value = elapsed.current + performance.now() - start;
      const pad = (n) => String(Math.floor(n)).padStart(2, '0');
      display.current.textContent =
        pad(value / 60000) + ':' + pad((value / 1000) % 60) + '.' + pad((value / 10) % 100);
    };
    let interval;
    const observer = new IntersectionObserver(([entry]) => {
      clearInterval(interval);
      if (entry.isIntersecting) interval = setInterval(update, 37);
    });
    observer.observe(display.current);
    return () => {
      observer.disconnect();
      elapsed.current += performance.now() - start;
      clearInterval(interval);
    };
  }, [running]);
  return (
    <button
      className="timer"
      aria-label={running ? 'Stop stopwatch' : 'Resume stopwatch'}
      onClick={() => setRunning(!running)}
    >
      <span ref={display}>00:00.00</span>
      <b>{running ? 'Stop' : 'Resume'}</b>
    </button>
  );
}
function Sentence({ value, finished }) {
  return (
    <div className="sentence">
      <div className="line">
        Open Clock,{' '}
        <span className="object" data-active={value > 0.31}>
          <Clock />
        </span>
      </div>
      <div className="line" data-active={value > 0.375}>
        go to the <em style={{ '--draw': Math.min(1, Math.max(0, (value - 0.49) * 5)) }}>stopwatch</em>
        <span className="object" data-active={value > 0.62}>
          <Tools />
          <span className="hand" data-active={value > 0.65 && value < 0.96}>
            <Pointer />
          </span>
        </span>
      </div>
      <div className="line" data-active={value > 0.68}>
        and start it. {finished ? <Stopwatch /> : <span className="zeros">00:00.00</span>}
      </div>
    </div>
  );
}
const peaks = [
  1, 1, 1, 1, 4, 25, 39, 40, 40, 40, 40, 38, 36, 20, 10, 5, 2, 2, 6, 16, 19, 33, 33, 29, 33, 32, 29, 31,
  30, 23, 16, 10, 26, 20, 14, 11, 9, 10, 23, 36, 39, 40, 39, 36, 35, 33, 29, 30, 27, 29, 30, 24, 18, 13,
  11, 11, 7, 3, 2, 1, 3, 13, 8, 8, 8, 8, 6, 4, 3, 2, 1, 1, 0, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
  2, 2, 1, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 0, 1, 9, 25, 13, 30, 40, 40, 40, 38, 39, 40, 36, 25, 23,
  38, 40, 25, 17, 12, 14, 17, 30, 35, 35, 26, 23, 22, 19, 17, 17, 16, 20, 18, 5, 4, 19, 13, 40, 40, 37,
  40, 37, 40, 34, 35, 26, 22, 14, 5, 2, 2, 3, 10, 8, 26, 26, 34, 39, 38, 36, 38, 37, 40, 36, 38, 33, 27,
  28, 21, 16, 8, 9, 10, 14, 18, 17, 21, 15, 15, 7, 3, 8, 19, 19, 23, 23, 26, 31, 30, 28, 28, 25, 18, 17,
  17, 17, 17, 18, 19, 18, 8, 4, 5, 20, 32, 39, 37, 40, 38, 35, 32, 31, 29, 27, 26, 21, 13, 12, 19, 19, 18,
  18, 16, 13, 15, 6, 7, 4, 13, 12, 11, 11, 9, 9, 6, 4, 3, 3, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
];
const waveform = peaks.map((h, i) => 'M' + (i * 4 + 2) + ' ' + (42 - h) + 'v' + (2 * h + 2)).join('');
function Wave({ value, seek }) {
  return (
    <label className="wave">
      <svg preserveAspectRatio="none" viewBox={'0 0 ' + peaks.length * 4 + ' 84'} aria-hidden="true">
        <defs>
          <linearGradient id="signal">
            <stop offset={value} stopColor="#ff812c" />
            <stop offset={value} stopColor="#605c61" />
          </linearGradient>
        </defs>
        <path d={waveform} stroke="url(#signal)" strokeWidth="2.4" strokeLinecap="round" />
      </svg>
      <input
        type="range"
        aria-label="Scrub the voice demo"
        min="0"
        max={duration}
        value={Math.round(value * duration)}
        onChange={(e) => seek(+e.target.value)}
      />
    </label>
  );
}
function Point() {
  const [state, set] = useState('guide');
  const [available, ready] = useState(false);
  const canvas = useRef(null);
  useEffect(() => {
    exposure().then((layer) => {
      if (!canvas.current) return;
      const c = canvas.current.getContext('2d');
      c.fillStyle = 'black';
      c.fillRect(0, 0, 1600, 550);
      c.drawImage(layer, 0, 0, 1600, 550);
      c.fillStyle = '#fff7e8';
      c.save();
      c.translate(64, 46);
      c.scale(0.7, 0.7);
      c.transform(...wordMatrix);
      for (const path of letters) c.fill(new Path2D(path), 'evenodd');
      c.restore();
      c.translate(1512, 77);
      c.fill(new Path2D(arrowPath));
      ready(true);
    });
  }, []);
  useEffect(() => {
    if (state !== 'auto') return;
    const id = setTimeout(() => set('ready'), reduced() ? 0 : 720);
    return () => clearTimeout(id);
  }, [state]);
  function save() {
    const url = URL.createObjectURL(skyPDF(canvas.current));
    const link = document.createElement('a');
    link.href = url;
    link.download = 'Perry.pdf';
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
  }
  return (
    <div className="point">
      <div>
        <h3>
          How do I save
          <br />
          this as a PDF?
        </h3>
        <p>Perry points to the next step. Click it yourself or hand it over.</p>
        {state === 'ready' ? (
          <button className="pill" onClick={() => set('guide')}>
            Replay ↻
          </button>
        ) : (
          <button className="pill" onClick={() => set('auto')}>
            <Swift /> Do it for me
          </button>
        )}
      </div>
      <div className="preview" data-mode={state}>
        <div className="toolbar">
          <i />
          Perry.jpg
        </div>
        <canvas width="1600" height="550" ref={canvas} aria-label="Perry poster" />
        {state === 'ready' ? (
          <div className="sheet">
            <strong>Perry.pdf</strong>
            <button disabled={!available} onClick={save}>
              Save PDF ↓
            </button>
          </div>
        ) : (
          <div className="menu">
            <div>Duplicate</div>
            <div>Rename…</div>
            <button onClick={() => set('ready')}>
              Export as PDF…
              <Pointer />
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
const note = 'Meet me by the window at six. Bring the camera.';
function Note() {
  const area = useRef(null);
  const [text, setText] = useState(''),
    [typing, setTyping] = useState(true);
  useEffect(() => {
    if (!typing) return;
    if (reduced()) {
      setText(note);
      setTyping(false);
      return;
    }
    let i = 0;
    const id = setInterval(() => {
      if (document.activeElement === area.current) return;
      setText(note.slice(0, ++i));
      if (i >= note.length) setTyping(false);
    }, 48);
    return () => clearInterval(id);
  }, [typing]);
  return (
    <div className="point">
      <div>
        <h3>
          Type this
          <br />
          in Notes.
        </h3>
        <p>Tell Perry what to write. Take over at any point to make an edit.</p>
        <button
          className="pill"
          onClick={() => {
            if (!typing) setText('');
            else area.current.focus({ preventScroll: true });
            setTyping(!typing);
          }}
        >
          {typing ? 'Take over' : 'Replay ↻'}
        </button>
      </div>
      <div className="preview notes">
        <div className="toolbar">
          <i />
          Notes
        </div>
        <textarea
          ref={area}
          aria-label="Edit the example note"
          value={text}
          onFocus={() => setTyping(false)}
          onChange={(e) => setText(e.target.value)}
        />
      </div>
    </div>
  );
}
export default function Examples() {
  const [sample, choose] = useState(0),
    [value, setValue] = useState(0),
    [playing, play] = useState(false);
  const [sound, enable] = useState(false),
    audio = useRef(null),
    mutedByUser = useRef(false);
  const section = useRef(null),
    position = useRef(0),
    started = useRef(false);
  function seek(ms) {
    position.current = ms;
    setValue(ms / duration);
  }
  function pause() {
    audio.current?.pause();
    play(false);
  }
  async function resume(audible = !mutedByUser.current) {
    const clip = audio.current;
    clip.muted = !audible;
    enable(audible);
    clip.currentTime = position.current / 1000;
    try {
      await clip.play();
    } catch (err) {
      if (err.name === 'AbortError' || audio.current !== clip) return;
      enable(false);
      if (audible && err.name === 'NotAllowedError') return resume(false);
      play(false);
    }
  }
  function restart(audible) {
    seek(0);
    resume(audible);
  }

  useEffect(() => {
    const demo = section.current;
    let visible = false,
      clicked = false,
      skipping = location.hash === '#compare';
    function activate(event) {
      if (!event.isTrusted) return;
      clicked = true;
      skipping = !!event.target.closest?.('a[href="#compare"]');
    }
    function hide() {
      if (document.hidden) pause();
    }
    function land() {
      if (visible && !document.hidden && !started.current && !skipping && !reduced()) {
        const button = demo.querySelector('#play');
        if (!button || button.getBoundingClientRect().bottom < 0) return;
        started.current = true;
        button.animate(
          [
            { transform: 'scale(.93)', boxShadow: '0 0 0 0 #ff7f22cc' },
            { transform: 'scale(1)', boxShadow: '0 0 0 22px #ff7e2000' },
          ],
          { duration: 420, easing: 'cubic-bezier(.2,.75,.21,1)' },
        );
        restart(clicked);
      }
    }
    const observer = new IntersectionObserver(([entry]) => {
      visible = entry.isIntersecting;
      if (!visible) pause();
      else if (document.querySelector('.flight[data-landed]')) land();
    });
    document.addEventListener('click', activate, true);
    document.addEventListener('visibilitychange', hide);
    demo.addEventListener('perry-landing', land);
    observer.observe(demo);
    const off = onMotion(() => {
      if (reduced()) pause();
    });
    return () => {
      document.removeEventListener('click', activate, true);
      document.removeEventListener('visibilitychange', hide);
      demo.removeEventListener('perry-landing', land);
      observer.disconnect();
      off();
    };
  }, []);
  useEffect(() => {
    if (!playing) return;
    let id;
    function tick() {
      seek(Math.min(duration, audio.current.currentTime * 1000));
      id = requestAnimationFrame(tick);
    }
    id = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(id);
  }, [playing]);
  return (
    <section id="examples" ref={section} aria-label="Interactive examples" tabIndex="-1">
      <audio
        ref={audio}
        src="/clock.mp3?v=will"
        preload="metadata"
        onPlay={() => play(true)}
        onEnded={() => {
          play(false);
          seek(duration);
        }}
        onPause={() => {
          if (audio.current?.paused) play(false);
        }}
      />
      <div className="demo-top">
        <h2>
          {
            [
              'Start a stopwatch with your voice.',
              'Perry can show you where to click.',
              'Perry can type in the app you’re using.',
            ][sample]
          }
        </h2>
        <div className="switcher" role="group" aria-label="Examples">
          {samples.map((name, i) => (
            <button
              key={name}
              aria-pressed={sample === i}
              onClick={() => {
                started.current = true;
                choose(i);
                if (i === 0) restart();
                else pause();
              }}
            >
              {name}
            </button>
          ))}
        </div>
      </div>
      {sample === 0 ? (
        <>
          <Sentence value={value} finished={value === 1} />
          <div className="player">
            <button
              id="play"
              aria-label={playing ? 'Pause demo' : 'Play demo'}
              onClick={() => {
                started.current = true;
                if (playing) pause();
                else if (value === 1) restart();
                else resume();
              }}
            >
              <svg viewBox="0 0 24 24">
                <path d={playing ? 'M6 4h4v16H6zm8 0h4v16h-4z' : 'M6 3L21 12 6 21Z'} />
              </svg>
            </button>
            <Wave
              value={value}
              seek={(ms) => {
                pause();
                started.current = true;
                seek(ms);
              }}
            />
            <button
              className="audio"
              aria-label={sound ? 'Mute demo' : 'Hear the command'}
              aria-pressed={sound}
              onClick={() => {
                started.current = true;
                mutedByUser.current = sound;
                if (!sound && !playing) restart(true);
                else {
                  audio.current.muted = sound;
                  enable(!sound);
                }
              }}
            >
              <svg
                viewBox="0 0 24 24"
                stroke="currentColor"
                strokeWidth="1.7"
                strokeLinecap="round"
                strokeLinejoin="round"
                fill="none"
              >
                <path d="M3 9h4l5-4v14l-5-4H3Z" />
                <path d={sound ? 'M16 8q4 4 0 8M19 5q6 7 0 14' : 'M16 10l5 5m0-5-5 5'} />
              </svg>
            </button>
            <button
              aria-label="Restart demo"
              onClick={() => {
                started.current = true;
                restart();
              }}
            >
              ↻
            </button>
          </div>
          <p className="caption">
            Hold <kbd aria-label="Control">⌃</kbd> <kbd aria-label="Option">⌥</kbd> and ask Perry to open Clock and start the stopwatch. Then let go.
          </p>
        </>
      ) : sample === 1 ? (
        <Point />
      ) : (
        <Note />
      )}
    </section>
  );
}
