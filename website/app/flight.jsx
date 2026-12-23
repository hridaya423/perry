'use client';
import { mountFlight } from '../src/flight/stage';

export default function Flight({ children }) {
  return (
    <div className="flight" ref={mountFlight}>
      <div className="scene">
        {children}
        <canvas className="poster" aria-hidden="true" />
        <canvas className="atmosphere" aria-hidden="true" />
        <button className="motion" aria-label="Pause animation" title="Pause animation">
          <svg viewBox="0 0 24 24" aria-hidden="true" fill="currentColor">
            <path className="hold" d="M7 5h3.5v14H7zM14 5h3.5v14H14z" />
            <path className="resume" d="M7 4l13 8-13 8z" />
          </svg>
        </button>
      </div>
      <div id="guide" aria-hidden="true" />
    </div>
  );
}
