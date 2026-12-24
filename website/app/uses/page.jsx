import { GuidePage, guideMetadata } from '../guide-page';
const path = 'uses';
export const metadata = guideMetadata(path);

export default function Page() {
  return (
    <GuidePage
      path={path}
      lede="Use Perry when you know what you want on your Mac but not where to click, or when you’d rather not do the clicking yourself."
    >
      <h2>Learning an app</h2>
      <p>
        Ask “How do I cut this clip?” with DaVinci Resolve open, and Perry points at the control in your own
        project. It waits for you to click, then shows the next one. You learn by doing the thing you needed done,
        without pausing a tutorial.
      </p>
      <h2>Helping someone who’s stuck</h2>
      <p>
        If a parent or friend often asks where a setting is, Perry can point at the button on their screen. You’ll
        want to connect the AI for them first. <a href="/setup">Setup</a> covers the choices.
      </p>
      <h2>Handing over a task</h2>
      <p>
        Say what you want and Perry clicks and types through it, listing each action as it goes. “Send this
        email” sends it. If a step would send, delete or buy something you didn’t ask for, Perry stops and shows you
        first. You can pause it, take over halfway or stop it.
      </p>
      <h2>Repeating a task</h2>
      <p>
        Show Perry a job once and save it as a routine. When you run it again, Perry checks the app before each
        step. You can also schedule a helper, for example to summarize your newsletters each morning.
      </p>
      <h2>Using your Mac with less typing and clicking</h2>
      <p>
        You can hold two keys and talk, or turn on “hey Perry” and keep your hands off the keyboard. If you depend on
        voice to use your Mac, keep Apple’s Voice Control set up as well. It works offline, clicks exactly what you
        name and is built into macOS. Perry is a beta.
      </p>
      <h2>When to use something else</h2>
      <ul>
        <li>
          <b>Banking and passwords.</b> Close sensitive windows first. Perry never types into password
          boxes, and its <a href="/privacy">window checks</a> can miss unusual titles or other languages.
        </li>
        <li>
          <b>Jobs that must be right every time.</b> Use Shortcuts or a script. AI can misread a screen.
        </li>
        <li>
          <b>Windows, Linux or an Intel Mac.</b> There’s no Perry download for them.
        </li>
        <li>
          <b>Long jobs while your Mac is off.</b> Perry works on your computer, so it has to be awake.
        </li>
      </ul>
      <p>
        Not sure Perry is the one? <a href="/compare">Compare it with Skydive, HeyClicky and Freefall</a>.
      </p>
    </GuidePage>
  );
}
