import { writeFile } from 'node:fs/promises';
import { bird, birdTransform, letters, logoView, wordTransform } from '../src/identity.js';

const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${logoView}" width="569.23" height="118" fill="#ff812c" fill-rule="evenodd" role="img" aria-label="Perry">
  <path transform="${birdTransform}" d="${bird}"/>
  <g transform="${wordTransform(true)}">
${letters.map((d) => `    <path d="${d}"/>`).join('\n')}
  </g>
</svg>
`;

for (const path of [
  '../public/perry.svg',
  '../../desktop/ui/public/perry.svg',
  '../../App/Assets.xcassets/PerryWordmark.imageset/perry.svg',
]) {
  await writeFile(new URL(path, import.meta.url), svg);
}
