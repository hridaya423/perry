import { GITHUB } from './release';

export default function Support({ stars }) {
  return (
    <div className="support">
      <a
        href={GITHUB}
        aria-label={stars == null ? 'Perry on GitHub' : 'Perry on GitHub, ' + stars + ' stars'}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M12 2.1l3.05 6.42 7.08.9-5.2 4.86 1.34 7.02L12 17.87l-6.27 3.43 1.34-7.02-5.2-4.86 7.08-.9Z" />
        </svg>
        {stars == null ? 'GitHub' : stars.toLocaleString('en-US')}
      </a>
      <a href="https://github.com/sponsors/hridaya423" aria-label="Sponsor Perry">
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M12 21C10 19 2 13.4 2 8.4 2 2.8 8.7 1 12 5.9 15.3 1 22 2.8 22 8.4 22 13.4 14 19 12 21Z" />
        </svg>
        <span>Sponsor</span>
      </a>
    </div>
  );
}
