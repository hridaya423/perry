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
export function Wordmark() {
  return (
    <a className="brand" href="#top" aria-label="Perry, back to top">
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
