import { GuidePage, Versus, Sources, guideMetadata } from '../guide-page';
import Models from '../models';
import { LICENSE } from '../release';
const path = 'freefall-alternative';
export const metadata = guideMetadata(path);

const rounds = [
  {
    who: 'The plan you can use in Freefall is',
    them: 'ChatGPT',
    their: 'Other AIs need an API key or a local model.',
    we: 'The plan you can use in Perry is',
    us: 'Yours',
    ours: 'Claude, ChatGPT, Google, Copilot, Cursor, Grok and more.',
  },
  {
    who: 'The first time you open Freefall, macOS',
    them: 'blocks it',
    their: 'It isn’t signed yet, so you approve it in System Settings.',
    we: 'The first time you open Perry, it',
    us: 'opens',
    ours: 'It’s signed, and checked by Apple.',
  },
  {
    who: 'Freefall’s Guide mode',
    them: 'shows you',
    their: 'It never clicks. Doing the task is a separate mode.',
    we: 'Perry shows you, then',
    us: 'takes over',
    ours: 'Choose Do it for me at any step.',
  },
];

export default function Page() {
  return (
    <GuidePage
      path={path}
      rival="Freefall"
      rounds={rounds}
      show={<Models />}
      lede="Both are free, open source and controlled by voice. Perry works with far more AI plans, and can save a task after you show it once."
    >
      <h2>Side by side</h2>
      <Versus
        rival="Freefall"
        rows={[
          ['Price', 'Free', 'Free'],
          ['Signed and notarized', 'Yes', 'Not yet'],
          [
            'Teaches you an app',
            'Yes. It waits for each click, and can take over at any step.',
            'Yes, in Guide mode, which never clicks',
          ],
          ['API keys and local models', 'Yes', 'Yes'],
          ['Asks before it sends or deletes', 'Yes', 'Yes'],
          ['License', LICENSE.name, 'MIT'],
        ]}
      />
      <h2>When to choose Freefall</h2>
      <p>
        Choose it if you want the bigger community, a command-line version, or the early Windows and Linux
        builds. It has over 41,000 stars on GitHub, and Perry is just getting started.
      </p>
      <p>
        Thinking about OpenAI’s app too? See <a href="/skydive-alternative">Perry and Skydive</a>, or{' '}
        <a href="/setup">set up Perry</a>.
      </p>
      <Sources
        links={[
          ['Freefall on GitHub', 'https://github.com/walidboulanouar/freefall'],
          ['Freefall website', 'https://freefall.run/'],
          ['Perry on GitHub', 'https://github.com/hridaya423/perry'],
        ]}
      />
    </GuidePage>
  );
}
