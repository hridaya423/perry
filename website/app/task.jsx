'use client';
import { useRef, useState, useCallback } from 'react';
import { gsap } from 'gsap';
import { Swift, Pointer } from './marks';

const labels = {
  paused: 'Paused',
  manual: 'Waiting for you',
  stopped: 'Stopped',
  finished: 'Notes ready',
  outline: 'Writing the outline',
  writing: 'Finishing the notes',
};
export default function Task() {
  const [state, setState] = useState('outline');
  const time = useRef(0.53);
  const pause = useRef(null);
  const ended = state === 'stopped' || state === 'finished';
  const running = state === 'outline' || state === 'writing';
  const bind = useCallback(
    (el) => {
      if (!el) return;
      const motion = matchMedia('(prefers-reduced-motion: reduce)');
      function progress(_, delta) {
        if (!running || document.hidden || motion.matches) return;
        time.current = Math.min(1, time.current + delta / 32000);
        el.style.setProperty('--completion', time.current);
        if (time.current === 1) setState('finished');
        else if (time.current > 0.75 && state !== 'writing') setState('writing');
      }
      const observer = new IntersectionObserver(
        ([entry]) => {
          if (entry.isIntersecting) {
            el.classList.add('arrived');
            if (running) gsap.ticker.add(progress);
          } else gsap.ticker.remove(progress);
        },
        { threshold: 0.4 },
      );
      observer.observe(el);
      return () => {
        observer.disconnect();
        gsap.ticker.remove(progress);
      };
    },
    [state, running],
  );
  function resume() {
    if (ended) time.current = 0;
    setState(time.current > 0.75 ? 'writing' : 'outline');
  }
  return (
    <section
      className="control"
      aria-labelledby="task-title"
      ref={bind}
      style={{ '--completion': time.current }}
    >
      <h2 id="task-title">Step in anytime.</h2>
      <p>Pause a task, take over a step, or stop it altogether.</p>
      <div className="display">
        <div className="screen">
          <canvas data-sky="dusk" aria-hidden="true" />
          <div className="notch" role="group" aria-label="Task control demo">
            <span className="camera" />
            <div className="task">
              <Swift />
              <div>
                Preparing meeting notes
                <small aria-live="polite" key={state}>
                  {labels[state]}
                </small>
              </div>
            </div>
            <div className="progress" />
            <div className="actions">
              <button
                ref={pause}
                disabled={state === 'manual'}
                className={'pause' + (running ? '' : ' changed')}
                onClick={() => (running ? setState('paused') : resume())}
              >
                {ended ? 'Replay' : state === 'paused' ? 'Resume' : 'Pause'}
              </button>
              <button
                disabled={ended}
                className={'take' + (state === 'manual' ? ' changed' : '')}
                onClick={() => (state === 'manual' ? resume() : setState('manual'))}
              >
                {state === 'manual' ? 'Hand back' : 'Take over'}
              </button>
              <button
                className="stop"
                disabled={ended}
                onClick={() => {
                  setState('stopped');
                  pause.current.focus({ preventScroll: true });
                }}
              >
                Stop
              </button>
              <span className="hand">
                <Pointer />
              </span>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
}
