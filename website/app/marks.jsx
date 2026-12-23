import { bird, birdTransform, letters, logoView, wordTransform, wordView } from '../src/identity';
export const swiftPath = bird;
export function Swift() {
  return (
    <svg aria-hidden="true" viewBox="0 0 158 96">
      <path fill="currentColor" fillRule="evenodd" d={bird} />
    </svg>
  );
}
export function Lettering({ withBird = false }) {
  return (
    <svg aria-hidden="true" viewBox={withBird ? logoView : wordView}>
      {withBird && (
        <g className="swift">
          <path transform={birdTransform} fill="currentColor" fillRule="evenodd" d={bird} />
        </g>
      )}
      <g fill="currentColor" fillRule="evenodd" transform={wordTransform(withBird)}>
        {letters.map((d, i) => (
          <path key={i} d={d} />
        ))}
      </g>
    </svg>
  );
}
export function Wordmark({ home = false }) {
  return (
    <a className="brand" href={home ? '/' : '#top'} aria-label={home ? 'Perry home' : 'Perry, back to top'}>
      <Lettering withBird />
    </a>
  );
}
export function Pointer() {
  return (
    <svg aria-hidden="true" viewBox="0 0 60 70">
      <path
        d="M5 4L54 42L32 44L44 63L33 68L22 47L7 63Z"
        fill="#fff7e2"
        stroke="currentColor"
        strokeWidth="4"
        strokeLinejoin="round"
      />
    </svg>
  );
}
export function Lights() {
  return <span aria-hidden="true" className="lights" />;
}
export function Download({ href }) {
  return (
    <a data-get="" className="download" href={href}>
      <svg aria-hidden="true" viewBox="0 0 24 24" fill="currentColor">
        <path d="M17 1q0 5-5 5Q12 2 17 1M12 7C6 4 2 8 3 14s5 11 8 8q1-1 3 0 4 3 7-5-6-3-1-9-3-3-8-1" />
      </svg>
      Download for Mac
    </a>
  );
}
