'use client';
import { useEffect, useRef, useState } from 'react';
import { burn, travel } from '../src/burn';
import { tally } from '../src/tally';
import { pointAt } from '../src/pointing';
import { reduced, onMotion } from '../src/motion';
import './versus.css';

export function Burn({ rival, rounds, children }) {
  const section = useRef(null);
  useEffect(() => {
    const el = section.current;
    let stop;
    const fail = () => {
      el.dataset.still = '';
    };
    function sync() {
      stop?.();
      stop = undefined;
      if (reduced()) return fail();
      delete el.dataset.still;
      stop = burn(el, el.querySelector('canvas'), rounds, fail);
    }
    sync();
    const off = onMotion(sync);
    return () => {
      off();
      stop?.();
    };
  }, [rounds]);
  return (
    <section
      ref={section}
      className="burn"
      aria-label={`Perry and ${rival}`}
      style={{ '--travel': travel(rounds.length) }}
    >
      <div className="pane">
        <canvas aria-hidden="true" />
        <div className="opening">{children}</div>
      </div>
      <div className="facts">
        {rounds.map(({ who, them, their, we, us, ours }) => (
          <dl key={who}>
            <div>
              <dt>{who}</dt>
              <dd>
                {them} <small>{their}</small>
              </dd>
            </div>
            <div>
              <dt>{we}</dt>
              <dd>
                {us} <small>{ours}</small>
              </dd>
            </div>
          </dl>
        ))}
      </div>
    </section>
  );
}

export function Tally({ count, label, children }) {
  const canvas = useRef(null);
  const text = count.toLocaleString('en-US');
  useEffect(() => {
    let stop;
    const near = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting) return;
        near.disconnect();
        stop = tally(canvas.current, count, text);
      },
      { rootMargin: '400px' },
    );
    near.observe(canvas.current);
    return () => {
      near.disconnect();
      stop?.();
    };
  }, [count, text]);
  return (
    <section className="tally">
      <h2>
        <span className="number">
          {text}
          <canvas ref={canvas} aria-hidden="true" />
        </span>{' '}
        {label}
      </h2>
      <p>{children}</p>
    </section>
  );
}

export function Ask({ questions }) {
  const layer = useRef(null),
    stop = useRef(null);
  const [answer, setAnswer] = useState('');
  function clear() {
    stop.current?.();
    stop.current = null;
    setAnswer('');
  }
  useEffect(() => {
    const quit = (e) => {
      if (e.type === 'pointerdown' || e.key === 'Escape') clear();
    };
    window.addEventListener('pointerdown', quit);
    window.addEventListener('keydown', quit);
    return () => {
      window.removeEventListener('pointerdown', quit);
      window.removeEventListener('keydown', quit);
      stop.current?.();
    };
  }, []);
  function ask(event, { target, say, press, below }) {
    clear();
    const el = document.querySelector(target);
    stop.current = pointAt(layer.current, event.currentTarget, el, below, () => {
      if (press) el.click();
      el.focus({ preventScroll: true });
      setAnswer(say);
    });
  }
  return (
    <section className="ask" aria-labelledby="ask">
      <h2 id="ask">Ask this page.</h2>
      <p>Pick a question. Perry flies to the answer and circles it, like it does in your Mac apps.</p>
      <div className="questions">
        {questions.map((question) => (
          <button key={question.ask} onClick={(event) => ask(event, question)}>
            {question.ask}
          </button>
        ))}
      </div>
      <div className="pointing" ref={layer}>
        <canvas aria-hidden="true" />
        <p role="status">{answer}</p>
      </div>
    </section>
  );
}
