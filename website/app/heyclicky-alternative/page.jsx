import { GuidePage, Versus, Sources, guideMetadata } from '../guide-page';
import Models from '../models';
import { Ask } from '../versus';
import { LICENSE } from '../release';
const path = 'heyclicky-alternative';
export const metadata = guideMetadata(path);

const rounds = [
  {
    who: 'HeyClicky costs',
    them: '$20',
    their: 'a month, once the free daily limit isn’t enough.',
    we: 'Perry costs',
    us: '$0',
    ours: 'Use the AI plan you already have.',
  },
  {
    who: 'HeyClicky runs on',
    them: 'Its AI',
    their: 'It picks from OpenAI, Anthropic and Google.',
    we: 'Perry runs on',
    us: 'Your AI',
    ours: 'Claude, ChatGPT, Google, Copilot or a model on your Mac.',
  },
  {
    who: 'HeyClicky’s code is',
    them: 'Closed',
    their: 'The original Clicky project is open.',
    we: 'Perry’s code is',
    us: 'Open',
    ours: 'Read it, change it, build it yourself.',
  },
];

const questions = [
  {
    ask: 'Can I use my Google plan?',
    target: '.models nav [aria-label="Google"]',
    press: true,
    below: true,
    say: 'Yes. I picked it for you.',
  },
  {
    ask: 'Where do I get Perry?',
    target: 'footer .download',
    say: 'Right here. It’s free.',
  },
  {
    ask: 'Who says HeyClicky costs $20?',
    target: '.sources a',
    say: 'HeyClicky does. Read its plans here.',
  },
];
const show = (
  <>
    <Ask questions={questions} />
    <Models />
  </>
);

export default function Page() {
  return (
    <GuidePage
      path={path}
      rival="HeyClicky"
      rounds={rounds}
      show={show}
      lede="Perry sees your screen, points at the button you need, and can take over and do the job. It’s free, and you choose the AI."
    >
      <h2>Side by side</h2>
      <Versus
        rival="HeyClicky"
        rows={[
          ['Points at controls', 'Yes. It waits for your click, then shows the next step.', 'Yes'],
          ['Does the task', 'Yes, with pause, take over and stop', 'Yes'],
          ['Learns a task you show it', 'Yes, as a routine', 'Not described on its site'],
          ['Local models', 'Yes', 'No'],
          ['Account', 'None', 'Required'],
          ['Your conver\u00adsations', 'Kept on your Mac', 'Kept by HeyClicky so it can remember'],
          ['Source code', `Open, ${LICENSE.name}`, 'Closed. The original Clicky project is open.'],
        ]}
      />
      <h2>From “show me” to “do it”</h2>
      <p>
        Hold <kbd>⌃</kbd> <kbd>⌥</kbd> and ask how to do something in the app you have open. Perry marks one
        control, waits while you click it, then marks the next. Choose <b>Do it for me</b> at any step to hand
        over the rest.
      </p>
      <h2>When to choose HeyClicky</h2>
      <p>
        Choose it if you use Windows or an Intel Mac, or if you want the AI included and don’t want to connect
        anything yourself.
      </p>
      <h2>Is Perry a version of Clicky?</h2>
      <p>
        No. Clicky showed that people wanted a companion that draws on their screen. Perry was written
        separately, with its own code. The original is still{' '}
        <a href="https://github.com/farzaa/clicky">on GitHub</a>.
      </p>
      <p>
        <a href="/compare">Compare all four apps</a>, <a href="/setup">set up Perry</a>, or read{' '}
        <a href="/privacy">what it can see</a>.
      </p>
      <Sources
        links={[
          ['HeyClicky, plans and requirements', 'https://www.heyclicky.com/for-mac'],
          ['HeyClicky, trust', 'https://www.heyclicky.com/trust'],
          ['Clicky on GitHub', 'https://github.com/farzaa/clicky'],
        ]}
      />
    </GuidePage>
  );
}
