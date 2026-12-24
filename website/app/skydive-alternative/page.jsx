import { GuidePage, SourceLicenses, SkydiveAccess, Versus, Sources, guideMetadata } from '../guide-page';
import Models from '../models';
import { Tally } from '../versus';
const path = 'skydive-alternative';
export const metadata = guideMetadata(path);

const rounds = [
  {
    who: 'Skydive costs',
    them: '$100',
    their: 'a month and up, with ChatGPT Pro.',
    we: 'Perry costs',
    us: '$0',
    ours: 'Use the AI plan you already have.',
  },
  {
    who: 'Skydive runs on',
    them: 'OpenAI',
    their: 'and nothing else.',
    we: 'Perry runs on',
    us: 'Your AI',
    ours: 'Claude, ChatGPT, Google, Copilot or a model on your Mac.',
  },
  {
    who: 'Skydive includes about',
    them: '5 hours',
    their: 'a week on the $100 plan. Usage is shared with Work and Codex.',
    we: 'Perry has',
    us: 'No cap',
    ours: 'Only your AI provider’s own limits apply.',
  },
  {
    who: 'Skydive needs',
    them: 'macOS 26',
    their: 'or later.',
    we: 'Perry needs',
    us: 'macOS 14',
    ours: 'or later, on Apple silicon.',
  },
];

const show = (
  <>
    <Tally count={17719} label="moving targets hit. One got away.">
      Each bird marks a hit in ten one-minute trials on a Mac mini. An earlier development build faced four
      lookalike decoys per trial. One target timed out. There were no wrong clicks. We tested the click
      driver alone, without speech or AI reasoning. The result can’t tell you which app finishes a task
      faster.{' '}
      <a href="https://github.com/hridaya423/perry/blob/515ca965468eb3465316577a71284026ed993d6c/docs/perry-latency.md#L56">
        Read the method and results
      </a>.
    </Tally>
    <Models />
  </>
);

export default function Page() {
  return (
    <GuidePage
      path={path}
      rival="Skydive"
      rounds={rounds}
      show={show}
      lede="Perry is a free, open-source Mac app you can use instead of OpenAI Skydive. Say what you want, and it points, clicks and types for you."
    >
      <h2>Side by side</h2>
      <Versus
        rival="Skydive"
        rows={[
          [
            'AI plans',
            'Claude, ChatGPT, Google AI, Copilot, Cursor and more',
            'ChatGPT Pro or Business Premium',
          ],
          ['Local models', 'Yes, through Ollama, LM Studio and others', 'No'],
          ['Points at the screen', 'Yes. It waits for your click, then shows the next step.', 'Yes'],
          ['Learns a task you show it', 'Yes, as a routine', 'Not described in its help pages'],
          ['UK, EEA and Switzer\u00adland', 'Yes', 'Business Premium for regular access'],
          ['Source code', <SourceLicenses />, 'Closed'],
        ]}
      />
      <h2>If you can’t get Skydive</h2>
      <p>
        ChatGPT Pro doesn’t include Skydive in the European Economic Area, the UK or Switzerland. On a Mac it
        also needs macOS 26. Perry runs on any Apple silicon Mac with macOS 14 or later, and sets no country
        limits. Check that the AI you choose works where you live.
      </p>
      <h2>Which ChatGPT plans work?</h2>
      <SkydiveAccess />
      <p>
        The five-hour estimate for Pro varies with usage. Available credits can extend a task.
        Perry works with ChatGPT Plus through Codex, subject to your plan’s limits.
      </p>
      <h2>When to choose Skydive</h2>
      <p>
        Choose it if you use Windows or an Intel Mac, or if you already pay for ChatGPT Pro and want a
        finished product from OpenAI. Perry is still in beta.
      </p>
      <p>
        <a href="/compare">Compare all four apps</a>, or <a href="/setup">set up Perry</a>.
      </p>
      <Sources
        links={[
          ['OpenAI, Meet Skydive', 'https://openai.com/index/meet-skydive/'],
          [
            'OpenAI Help Center, Using Skydive on Mac and Windows',
            'https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows',
          ],
          ['DataCamp, What is OpenAI Skydive? (prices)', 'https://www.datacamp.com/blog/openai-skydive'],
        ]}
      />
    </GuidePage>
  );
}
