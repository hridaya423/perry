'use client';
import { useEffectEvent, useEffect, useRef, useState } from 'react';
import { providers, marks } from '../src/providers';
import { drawStill, flight } from '../src/wake';
import { reduced } from '../src/motion';
import './models.css';

function Mark({ id }) {
  return (
    <svg aria-hidden="true" viewBox="0 0 24 24" fill="currentColor" fillRule="evenodd">
      {marks[id].map((d, i) => (
        <path key={i} d={d} />
      ))}
    </svg>
  );
}
export default function Models() {
  const ref = useRef(null),
    effect = useRef(null),
    rail = useRef(null),
    drag = useRef(null);
  const [index, setIndex] = useState(0);
  const [key, name, detail] = providers[index];
  const current = useEffectEvent(() => index);
  useEffect(() => {
    const stage = ref.current,
      canvas = stage.querySelector('canvas'),
      still = stage.querySelector('#still');
    function backup() {
      canvas.hidden = true;
      still.hidden = false;
      drawStill(still.querySelector('canvas'));
    }
    function open() {
      const gl = canvas.getContext('webgl2', {
        alpha: false,
        antialias: false,
      });
      if (!gl) return backup();
      canvas.hidden = false;
      try {
        effect.current = flight(gl, stage, canvas, still, current(), backup);
      } catch {
        backup();
      }
    }
    function close(e) {
      e?.preventDefault();
      effect.current?.dispose();
      effect.current = null;
      canvas.hidden = true;
      still.hidden = false;
      if (e) backup();
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.at(-1).isIntersecting) {
          observer.disconnect();
          open();
        }
      },
      { rootMargin: '220px' },
    );
    observer.observe(stage);
    canvas.addEventListener('webglcontextlost', close);
    canvas.addEventListener('webglcontextrestored', open);
    return () => {
      observer.disconnect();
      canvas.removeEventListener('webglcontextlost', close);
      canvas.removeEventListener('webglcontextrestored', open);
      close();
    };
  }, []);
  useEffect(() => {
    effect.current?.select(index);
    const nav = rail.current,
      item = nav.children[index];
    nav.scrollTo({
      left: item.offsetLeft - (nav.clientWidth - item.offsetWidth) / 2,
      behavior: reduced() ? 'instant' : 'smooth',
    });
  }, [index]);
  function next(step) {
    return (index + step + providers.length) % providers.length;
  }
  function track(e) {
    const p = drag.current;
    if (p?.id !== e.pointerId) return;
    const x = e.clientX - p.x;
    const dt = e.timeStamp - p.t;
    if (dt > 0) {
      const speed = (x - p.offset) / dt;
      p.speed = dt > 60 || !p.speed ? speed : p.speed * 0.4 + speed * 0.6;
    }
    p.t = e.timeStamp;
    p.offset = x;
    effect.current?.rotate(Math.atan(x / p.radius) * 0.56);
  }
  function release(e) {
    const p = drag.current;
    if (p?.id !== e.pointerId) return;
    drag.current = null;
    const dx = e.type === 'pointerup' ? e.clientX - p.x : p.offset;
    const swipe = e.type === 'pointerup' && Math.abs(dx) > Math.abs(e.clientY - p.y) * 1.5;
    const speed = swipe && e.timeStamp - p.t < 95 ? p.speed : 0;
    const flick = Math.abs(dx) > 18 && speed * Math.sign(dx) > 0.35;
    if (swipe && (Math.abs(dx) > p.radius * 0.52 || flick)) {
      setIndex(next(dx < 0 ? 1 : -1));
    }
    effect.current?.rotate(
      Math.atan(dx / p.radius) * 0.56,
      Math.max(-3, Math.min(3, (speed * 560) / p.radius)),
    );
  }
  return (
    <section ref={ref} className="models" aria-labelledby="models">
      <div
        className="art"
        aria-hidden="true"
        onPointerDown={(e) => {
          if (!e.isPrimary || e.button !== 0 || e.pointerType === 'mouse') return;
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = {
            id: e.pointerId,
            x: e.clientX,
            y: e.clientY,
            t: e.timeStamp,
            offset: 0,
            speed: 0,
            radius: Math.min(e.currentTarget.clientWidth * 0.25, 158),
          };
        }}
        onPointerMove={track}
        onPointerUp={release}
        onPointerCancel={release}
        onLostPointerCapture={release}
      >
        <canvas />
        <div id="still">
          <canvas width="1140" height="540" />
          <Mark id={key} />
        </div>
      </div>
      <div className="content">
        <h2 id="models">Pick your AI.</h2>
        <p className="intro">
          Use the Claude, ChatGPT, Google or Copilot plan you already have. Or an API&nbsp;key, or a model on
          your Mac.
        </p>
        <div className="selection">
          <div aria-live="polite" aria-atomic="true">
            <h3>{name}</h3>
            <p id="hint">
              {detail ||
                'Connect with ' +
                  (name === 'OpenRouter' ? 'an ' : 'a ') +
                  name.replace(' API', '') +
                  ' API key.'}
            </p>
          </div>
          <div className="arrows" role="group" aria-label="Change provider">
            <button aria-label="Previous provider" onClick={() => setIndex(next(-1))}>
              <svg aria-hidden="true" viewBox="0 0 24 24">
                <path d="M15 5l-7 7 7 7" />
              </svg>
            </button>
            <span aria-hidden="true">
              {String(index + 1).padStart(2, '0')} <span>/ {providers.length}</span>
            </span>
            <button aria-label="Next provider" onClick={() => setIndex(next(1))}>
              <svg aria-hidden="true" viewBox="0 0 24 24">
                <path d="M9 5l7 7-7 7" />
              </svg>
            </button>
          </div>
        </div>
        <nav
          ref={rail}
          aria-label="AI providers"
          style={{ '--active': index }}
          onKeyDown={(e) => {
            const i = {
              ArrowLeft: next(-1),
              ArrowRight: next(1),
              Home: 0,
              End: providers.length - 1,
            }[e.key];
            if (i === undefined) return;
            e.preventDefault();
            setIndex(i);
            e.currentTarget.children[i].focus({ preventScroll: true });
          }}
        >
          {providers.map(([id, label], i) => (
            <button
              key={id}
              aria-pressed={index === i}
              aria-label={label}
              tabIndex={index === i ? 0 : -1}
              onClick={() => setIndex(i)}
            >
              <Mark id={id} />
              <span>{label}</span>
            </button>
          ))}
        </nav>
      </div>
    </section>
  );
}
