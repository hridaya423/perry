export const bird =
  'M4 3C58 1 96 18 123 47Q143 42 158 55Q139 55 118 67C86 86 46 94 1 94C40 82 63 67 73 54C65 36 40 16 4 3ZM65 16L112 49Q92 27 65 16Z';

const p =
  'M-23 16Q7 -1 46 -1C71 -1 83 8 83 26C83 47 67 57 38 57H27L26 79L1 82L6 14Q-9 14 -23 16ZM29 13L28 43H39C53 43 59 37 59 27Q59 12 40 12Z';
const e =
  'M108 57C109 65 115 68 124 68Q137 68 148 61L145 75Q134 82 118 82C96 82 85 71 85 53C85 32 102 18 124 18C143 18 153 28 153 42Q153 47 151 51ZM108 46L132 42C132 35 129 31 122 31Q110 31 108 46Z';
const r = (x) => `M${x} 80l2-56 21-5 -1 15q8-18 29-16l-6 21q-22-1-22 21l-1 20Z`;
const y =
  'M272 22L296 18Q305 34 309 58Q319 39 324 20H348C339 47 328 70 312 87C293 107 260 111 165 92C229 95 270 96 289 78Q282 46 272 22Z';

export const letters = [p, e, r(160), r(216), y];
export const wordMatrix = [1, 0, -0.31, 1, 27, 0];
export const wordView = '0 -6 370 118';
export const logoView = '0 -6 569.23 118';
export const birdTransform = 'translate(0 -5.6913) scale(.972736)';
export const wordTransform = (withBird) =>
  `${withBird ? 'translate(199.23 0) ' : ''}matrix(${wordMatrix.join(' ')})`;
