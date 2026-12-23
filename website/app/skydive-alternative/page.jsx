import { GuidePage, Versus, Sources, guideMetadata } from '../guide-page';
import Models from '../models';
import { Tally } from '../versus';
import { LICENSE } from '../release';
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
    us: 'Any AI',
    ours: 'Claude, ChatGPT, Google, Copilot or a model on your Mac.',
  },
  {
    who: 'Skydive stops after',
    them: '5 hours',
    their: 'a week, roughly, on the $100 plan.',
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
      We ran a development build of Perry’s click engine for ten minutes on a Mac mini, with lookalike decoys
      on screen. Each bird is one hit. It clicked nothing by mistake. This tests Perry’s hands, with no AI
      model involved, so it can’t be compared with Skydive’s published times.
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
          ['UK, EEA and Switzer\u00adland', 'Yes', 'Business Premium only'],
          ['Source code', `Open, ${LICENSE.name}`, 'Closed'],
        ]}
      />
      <h2>If you can’t get Skydive</h2>
      <p>
        ChatGPT Pro doesn’t include Skydive in the European Economic Area, the UK or Switzerland. On a Mac it
        also needs macOS 26. Perry runs on any Apple silicon Mac with macOS 14 or later, and sets no country
        limits. Check that the AI you choose works where you live.
      </p>
      <h2>Trying Skydive without Pro</h2>
      <p>
        ChatGPT Plus subscribers outside those regions can try Skydive for up to 60 minutes a week until
        January 2, 2027. After that it needs Pro or Business Premium. Perry works with Plus through Codex, and
        that doesn’t have an end date.
      </p>
      <h2>When to choose Skydive</h2>
      <p>
        Choose it if you use Windows or an Intel Mac, or if you already pay for ChatGPT Pro and want a
        finished product from OpenAI. Perry is still in beta.
      </p>
      <p>
        See Perry next to <a href="/heyclicky-alternative">HeyClicky</a> or{' '}
        <a href="/freefall-alternative">Freefall</a>, or <a href="/setup">set it up</a>.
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
