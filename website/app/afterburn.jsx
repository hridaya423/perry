'use client';
import { useEffect, useRef } from 'react';
import { fly } from '../src/afterburn';
import { arrowPath, swiftPath } from '../src/flight/swift';

export default function Flight() {
  const ref = useRef(null);
  useEffect(() => fly(ref.current), []);
  return (
    <div className="flight" ref={ref} aria-hidden="true">
      <span className="frame">
        <svg className="ignition" viewBox="0 0 1600 550">
          <defs>
            <linearGradient id="spark">
              <stop stopColor="#fb4802" stopOpacity="0" />
              <stop offset=".73" stopColor="#fa5600" stopOpacity=".62" />
              <stop offset="1" stopColor="#fff3d6" />
            </linearGradient>
            <radialGradient id="heat">
              <stop stopColor="#ffcd8a" />
              <stop offset=".45" stopColor="#ff6010" stopOpacity=".77" />
              <stop offset="1" stopColor="#ce2600" stopOpacity="0" />
            </radialGradient>
            <radialGradient id="cobalt">
              <stop stopColor="#3869fb" stopOpacity=".9" />
              <stop offset="1" stopColor="#0d29ed" stopOpacity="0" />
            </radialGradient>
          </defs>
          <g className="resting" fill="url(#heat)">
            <ellipse cx="570" cy="437" rx="780" ry="50" transform="skewY(-9)" fill="url(#cobalt)" />
            <ellipse
              cx="908"
              cy="219"
              rx="505"
              ry="19"
              transform="skewY(-5)"
              fill="url(#cobalt)"
              opacity=".45"
            />
            <ellipse cx="1141" cy="469" rx="320" ry="79" transform="skewY(-13)" />
            <ellipse cx="723" cy="462" rx="530" ry="25" transform="skewY(-4)" />
            <ellipse cx="1138" cy="379" rx="210" ry="66" />
            <ellipse cx="433" cy="327" rx="255" ry="51" transform="skewY(-5)" />
            <path fill="url(#spark)" d="M246 248 604 288 217 358 465 291Z" opacity=".7" />
            <path fill="url(#spark)" d="M631 163 989 259 654 413 802 304Z" />
            <path fill="#fff3d6" d="M631 163 989 259 772 317 808 299 972 259Z" opacity=".72" />
            <path
              fill="url(#spark)"
              d="M0 460 1170 364 896 398ZM436 433 1150 378 922 404ZM678 278 1355 118 1061 205Z"
            />
            <path fill="#446aff" d="M0 435 1101 252 354 389ZM492 170 1168 114 831 148Z" opacity=".53" />
          </g>
          <g className="swift-start">
            <ellipse cx="-208" cy="-2" rx="168" ry="72" fill="url(#heat)" opacity=".64" />
            <ellipse cx="-258" cy="93" rx="132" ry="26" fill="url(#cobalt)" />
            <path fill="url(#spark)" d="M-630 21L-107 -41L-2 0L-120 29Z" opacity=".4" />
            <path fill="url(#spark)" d="M-635 43L-48 -3L0 0L-53 6ZM-557 72L-101 25L-128 38Z" />
            <path fill="#fff5e1" d={swiftPath} />
          </g>
        </svg>
        <canvas className="plume" />
        <canvas hidden className="fallback" />
        <i className="origin" />
        <svg className="tip" viewBox="-365 0 365 330">
          <defs>
            <linearGradient id="porcelain" x1="0" x2="1" y1=".5" y2=".45">
              <stop stopColor="#ffd195" stopOpacity=".85" />
              <stop offset=".075" stopColor="#ffe7c7" stopOpacity=".94" />
              <stop offset=".27" stopColor="#fff2df" />
              <stop offset=".8" stopColor="#fffaf0" />
              <stop offset="1" stopColor="#fff5dd" />
            </linearGradient>
          </defs>
          <path fill="url(#porcelain)" d={arrowPath} />
        </svg>
      </span>
    </div>
  );
}
