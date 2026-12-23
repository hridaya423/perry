export const study = 'https://cmu-l3.github.io/blog/2026/flashcua/';

const perry = { name: 'Perry', input: 'Not measured', time: null, ink: '#ff8028' };
const skydive = { name: 'Skydive', ink: '#ffbb7b' };
const flash = { name: 'FlashCUA', ink: '#6397ff', input: 'Qwen4-35B-A3B' };

function ranked(...entries) {
  return [...entries, perry].sort((a, b) => (a.time ?? Infinity) - (b.time ?? Infinity));
}

export function results(view, mean) {
  if (view === 'OSWorld-50')
    return ranked(
      { ...flash, time: mean ? 16.1 : 6.36, score: '75.8%' },
      { ...skydive, input: 'Fastest', time: mean ? 13 : 7.98, score: '88.3%' },
      { ...skydive, input: 'Default', time: mean ? 20.7 : 13.4, score: '87.6%' },
    );
  return ranked({ ...flash, time: 219 }, { ...skydive, input: 'OpenAI', time: 504 });
}
