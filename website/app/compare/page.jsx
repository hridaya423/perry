import { GuidePage, Sources, guideMetadata } from '../guide-page';
import { guide } from '../guides';
import { LICENSE } from '../release';
import Picker from './picker';
import './picker.css';
const path = 'compare';
export const metadata = guideMetadata(path);

const apps = ['Perry', 'Skydive', 'HeyClicky', 'Freefall'];
const rows = [
  [
    'Price',
    'Free',
    'From $100 a month, with ChatGPT Pro',
    'Free with a daily limit, then $20 or $100 a month',
    'Free',
  ],
  [
    'AI',
    'Claude, ChatGPT, Google, Copilot and other plans, API keys, local models',
    'OpenAI’s models',
    'Included. It picks from OpenAI, Anthropic and Google.',
    'ChatGPT plan, API keys, local models',
  ],
  ['Mac', 'macOS 14, Apple silicon', 'macOS 26', 'macOS 14.2', 'macOS 14, Apple silicon'],
  ['Windows', 'No', 'Yes', 'Yes', 'Early preview'],
  ['Points at the screen', 'Yes, and can take over at any step', 'Yes', 'Yes', 'Yes, in Guide mode'],
  ['Source code', `Open, ${LICENSE.name}`, 'Closed', 'Closed', 'Open, MIT'],
];

export default function Page() {
  return (
    <GuidePage path={path} hero={<Picker heading={guide(path).heading} />}>
      <h2>All four, side by side</h2>
      <table className="four">
        <thead>
          <tr>
            <td />
            {apps.map((app) => (
              <th key={app} scope="col">
                {app}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map(([label, ...cells]) => (
            <tr key={label}>
              <th scope="row">{label}</th>
              {cells.map((cell, i) => (
                <td key={apps[i]} data-app={apps[i]}>
                  {cell}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      <p>
        Read more about Perry and <a href="/skydive-alternative">Skydive</a>,{' '}
        <a href="/heyclicky-alternative">HeyClicky</a> or <a href="/freefall-alternative">Freefall</a>. For
        speed, see <a href="/#compare">who finished first</a>. Perry hasn’t been timed in those tests yet.
      </p>
      <Sources
        links={[
          ['OpenAI, Meet Skydive', 'https://openai.com/index/meet-skydive/'],
          [
            'OpenAI Help Center, Using Skydive on Mac and Windows',
            'https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows',
          ],
          ['DataCamp, What is OpenAI Skydive? (prices)', 'https://www.datacamp.com/blog/openai-skydive'],
          ['HeyClicky, plans and requirements', 'https://www.heyclicky.com/for-mac'],
          ['Freefall on GitHub', 'https://github.com/walidboulanouar/freefall'],
        ]}
      />
    </GuidePage>
  );
}
