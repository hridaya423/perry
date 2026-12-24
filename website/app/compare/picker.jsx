'use client';
import { useState } from 'react';
import { Swift } from '../marks';

const apps = [
  { name: 'Perry', href: '/setup', line: 'Free and open. Bring any AI plan.' },
  { name: 'Skydive', href: '/skydive-alternative', line: 'Made by OpenAI. From $100 a month.' },
  {
    name: 'HeyClicky',
    href: '/heyclicky-alternative',
    line: 'AI included. $20 a month, or free with a daily limit.',
  },
  { name: 'Freefall', href: '/freefall-alternative', line: 'Free and open. ChatGPT plan or API key.' },
];

// `out` rules an app out. `but` keeps it, with a catch.
const needs = [
  {
    label: 'Free',
    out: { Skydive: 'From $100 a month' },
    but: { HeyClicky: 'Free up to a daily limit' },
  },
  {
    label: 'My Claude or Google plan',
    out: {
      Skydive: 'ChatGPT plans only',
      HeyClicky: 'Sells its own plans',
      Freefall: 'ChatGPT plans only. Claude needs an API key',
    },
  },
  { label: 'Open source', out: { Skydive: 'Closed source', HeyClicky: 'Closed source' } },
  {
    label: 'Local models',
    out: { Skydive: 'OpenAI’s models only', HeyClicky: 'No local models' },
  },
  {
    label: 'AI included',
    out: { Perry: 'You connect your own AI', Freefall: 'You connect your own AI' },
    but: { Skydive: 'Comes with your ChatGPT plan' },
  },
  { label: 'macOS 14', out: { Skydive: 'Needs macOS 26' }, but: { HeyClicky: 'Needs macOS 14.2' } },
  {
    label: 'Intel Mac',
    out: { Perry: 'Apple silicon only', Freefall: 'Apple silicon only' },
  },
  { label: 'Windows', out: { Perry: 'Mac only' }, but: { Freefall: 'Early preview' } },
  { label: 'UK or EU', but: { Skydive: 'Needs ChatGPT Business Premium there' } },
];

const list = new Intl.ListFormat('en', { type: 'conjunction' });

export default function Picker({ heading }) {
  const [picked, setPicked] = useState([]);
  const reasons = (kind, name) => picked.map((i) => needs[i][kind]?.[name]).filter(Boolean);
  const left = apps.filter(({ name }) => !reasons('out', name).length).map(({ name }) => name);
  let result = 'Pick what matters to you.';
  if (picked.length)
    result = left.length
      ? `${list.format(left)} ${left.length > 1 ? 'fit' : 'fits'}.`
      : 'None of these do all of that.';
  return (
    <section className="picker">
      <h1>{heading}</h1>
      <p className="result">
        <span role="status">{result}</span>
        {picked.length > 0 && <button onClick={() => setPicked([])}>Clear</button>}
      </p>
      <div className="needs" role="group" aria-label="What matters to you">
        {needs.map(({ label }, i) => (
          <button
            key={label}
            aria-pressed={picked.includes(i)}
            onClick={() => setPicked((all) => (all.includes(i) ? all.filter((n) => n !== i) : [...all, i]))}
          >
            {label}
          </button>
        ))}
      </div>
      <ul>
        {apps.map(({ name, href, line }) => {
          const out = reasons('out', name),
            but = reasons('but', name);
          return (
            <li key={name} data-out={out.length > 0 || undefined}>
              <a href={href}>
                <span className="name">
                  {name}
                  <i aria-hidden="true">
                    <Swift />
                  </i>
                </span>
                <span className="why">
                  {out.length ? out.join('. ') : but.length ? but.join('. ') : line}
                </span>
              </a>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
