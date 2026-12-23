'use client';
import { useRef, useState, useEffect } from 'react';
import { reduced, setMotion, onMotion } from '../src/motion';
import { flock } from '../src/flock';

export function MotionSwitch() {
  const [paused, setPaused] = useState(false);
  useEffect(() => {
    const update = () => setPaused(reduced());
    update();
    return onMotion(update);
  }, []);
  return (
    <button className="skip" onClick={() => setMotion(!paused)}>
      {paused ? 'Play motion' : 'Pause motion'}
    </button>
  );
}

export default function Flock() {
  const canvas = useRef(null);
  useEffect(() => {
    let art;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (!entry.isIntersecting) return;
        observer.disconnect();
        art = flock(canvas.current);
      },
      { rootMargin: '160px' },
    );
    observer.observe(canvas.current);
    return () => {
      observer.disconnect();
      art?.dispose();
    };
  }, []);
  return <canvas ref={canvas} width="1800" height="756" aria-hidden="true" />;
}
