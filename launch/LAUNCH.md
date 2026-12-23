# Perry launch kit

Research with sources: `research/research-algorithms.md` and `research/research-distribution.md`.
Demo video for X and LinkedIn: `perry-demo-1080p.mp4` (21 s, 1920x1080).
Benchmark image: `perry-vs-heyclicky.png` (3200x1800, from `perry-vs-heyclicky.source.html`).

## What the evidence says

- **X ranks shares and replies far above likes.** In the 2026 `xai-org/x-algorithm` code, a copy-link share weighs +20, a reply or a DM share +5, a like +0.66. A reply from a mutual follow weighs 20. Write posts that people forward to a friend.
- **Links do not hurt on X.** The code has no link penalty, and X's head of product said "Links are not deboosted" on 2026-04-06.
- **Blocks and mutes cost a lot.** Report is -234, mute -58.8, "not interested" -52. A post that attacks a well-liked founder raises those odds among his followers.
- **Clicky's launch is the model.** Farza posted four plain first-person lines and a 100-second raw recording of a hard app (DaVinci Resolve). It got 3.0M views and 12.7k bookmarks. The repo link came the next day, in a second post.
- **Hacker News wants plain titles.** Show HN posts in the form "Name – what it does" and "open-source alternative to X" reached 230 to 730 points in 2025-26. The best slot in a 188k-post study is Sunday 7pm ET.
- **Compare with numbers, not insults.** HeyClicky is now a closed-source company product. The old open-source Clicky repo stopped getting new work on 2026-04-27. Perry is open source, needs no account, runs on a plan you already pay for, and was about 2x faster in your benchmark. A benchmark table is a comparison people share. "I killed HeyClicky" invites mutes and blocks from Farza's followers, and X weighs a mute at -58.8.

## Before launch

1. **Record a hard-app demo.** This is the biggest lever. "Turn on dark mode" proves the product, but most Mac users know how to do it. Clicky used DaVinci Resolve. The mini has Blender, KiCad, iMovie, Numbers and Xcode. A 40-90 s take of "how do I add a keyframe in Blender" or "how do I make a pivot table in Numbers" is the launch video. Keep the dark-mode clip for the README.
2. **Upload the social preview.** Use `.github/assets/social-preview.png` under Settings → General → Social preview. GitHub has no API for it.
3. **Commit and push the README and the guide fix.** The demo and the fix must be live before any link goes out.
4. **Warm the accounts.** Reddit subs gate on karma. Comment in r/macapps, r/ClaudeAI and r/LocalLLaMA for a week before you post.
5. **Line up repliers, not voters.** Ask friends who follow you to reply with a real question in the first hour on X. Never ask anyone to upvote on HN or Product Hunt. Both sites penalize it.

## Schedule

| When (ET) | Where | Post |
|---|---|---|
| Sun Nov 8, 7pm | Hacker News | Show HN |
| Mon Nov 9, 9am | X, LinkedIn | Launch post |
| Tue Nov 10 | X | How-it-works thread |
| Wed Nov 11 | Reddit | r/macapps App Pile, r/ClaudeAI megathread |
| Thu Nov 12, 3:01am (12:01am PT) | Product Hunt | Launch |
| Fri Nov 13 | Reddit | r/LocalLLaMA or r/ollama, r/AI_Agents |
| Nov 9-16 | Lists and directories | Checklist below |
| Each new demo | X | One app per post, from reply requests |

Do not post the HN link on X or ask people to "go to HN". HN detects vote rings from linked traffic.

---

## X

### Launch post (pick one)

**A. The Clicky format.** Plain, first person, one proof.

> I built Perry. It lives in your Mac's notch.
>
> Ask how to do anything in any app, and it points at the exact button. Or click "Do it for me" and it does the step.
>
> It is free and open source. It runs on the ChatGPT or Claude plan you already pay for.

**B. The share hook.** Written to be forwarded, which is the strongest signal on X.

> Send this to the person who always asks you how to do things on their Mac.
>
> Perry lives in the notch. Ask it anything, and it points at the button. Free and open source.

**C. The question hook.** Replies count 5x a like, and the answers give you the next demos.

> My Mac now answers "where is that setting?" by pointing at it.
>
> Perry is free and open source. Which app should I make it teach next?

**D. The benchmark.** Use only with the method published (see "Benchmark" below).

> I benchmarked Perry against HeyClicky on 6 everyday Mac tasks.
>
> Perry was about 2x faster on the median task, and up to 3x. It finished a web form that HeyClicky handed off to a background job.
>
> Perry is free and open source. It runs on the ChatGPT or Claude plan you already pay for.

Attach the video natively. Do not use a GIF. For D, attach the table as an image after the video.

### Self-reply (post right after)

> Download (signed and notarized, macOS 14+, Apple Silicon): https://github.com/hridaya423/perry
>
> No account. Bring ChatGPT, Claude Code, any API key, or a local model.

### How-it-works thread (day 2)

> How Perry points at the right button:
>
> 1/ Perry reads the app's accessibility tree, the same data VoiceOver uses. It does not guess from pixels alone.
>
> 2/ Your model picks the next control from that tree. Perry draws on the screen at the control's real position.
>
> 3/ When you click, Perry reads the screen again and moves to the next step. If you click "Do it for me", it presses the control through the accessibility API.
>
> 4/ Perry asks once before any action you cannot undo. It never reads banking, password manager or checkout windows.
>
> 5/ It acts through cua-driver by trycua, which is open source too.
>
> Code: https://github.com/hridaya423/perry

### When someone asks "how is this different from HeyClicky?"

> HeyClicky made pointing at the screen popular. Perry is open source, has no account, and runs on a ChatGPT or Claude plan you already have. In my tests it was about 2x faster on the median task. The numbers and method are in the repo.

Keep it to that. If Farza replies, thank him. A quote-post from him is worth more than any callout.

---

## LinkedIn

> Most "how do I do X in this app" questions end in a search, a 10-minute video, and a hunt for a menu that moved.
>
> I built Perry to skip that. It is a free, open-source Mac app that lives in the notch. You ask how to do something, and Perry points at the exact control on your screen. Click it, and Perry points at the next one. Or click "Do it for me", and Perry does the step.
>
> A few choices I made on purpose:
>
> → No account and no subscription. Perry runs on the ChatGPT or Claude plan you already pay for, any API key, or a local model.
> → No server and no telemetry. Requests go only to the model you choose.
> → Perry never reads banking, password manager or checkout windows, and it asks before any action you cannot undo.
>
> The video is a real screen recording. Which app should it teach next?
>
> https://github.com/hridaya423/perry

Upload the MP4 natively.

---

## Hacker News

**Title** (73 characters):

> Show HN: Perry – Open-source macOS app that points at the button you need

Why this title: the Show HN posts that cleared 450+ points in 2026 name the thing and the platform in plain words ("Ghost Pepper – Local hold-to-talk speech-to-text for macOS"). HN guidelines penalize titles that stand out or sell. Keep "2x faster" and HeyClicky out of the title. Put them in the first comment, with the method.

**URL:** https://github.com/hridaya423/perry

**First comment** (post it right after you submit; about 260 words):

> I built Perry because I wanted help that points at the button instead of describing where it is.
>
> Perry is a macOS app that lives in the notch. You ask how to do something in the app you have open, and it draws on the screen to point at the control. When you click it, Perry points at the next one. You can also click "Do it for me" on any step.
>
> How it works: Perry reads the window's accessibility tree, which is the same data VoiceOver uses. A model picks the next control from that tree, and Perry draws at the control's bounds. After each click, it reads the window again to check where you are. Clicks go through trycua’s open-source cua-driver.
>
> One bug I liked: guides failed after 5 seconds if you asked from Perry's own panel. Perry was the frontmost app, so the window list kept changing. Perry now gives focus back to the target app before it reads the window.
>
> Privacy: the accessibility tree and a screenshot go to the model you choose. Perry has no account, server or telemetry, and it skips banking, password manager and checkout windows. It works with a ChatGPT plan, a Claude Code login, an API key, or a local server such as Ollama.
>
> I timed it against HeyClicky on five tasks: 50.1 s total for Perry and 103.1 s for HeyClicky. The tasks and method are in the repo: https://github.com/hridaya423/perry
>
> Limits: it needs Apple Silicon, macOS 14 or later, and the Accessibility and Screen Recording permissions. Apps that draw their own canvas with no accessibility data are hard for it.
>
> It is written in Swift and licensed Apache-2.0. The DMG is signed and needs no signup. I would like to hear where it points at the wrong thing.

Post Sunday at 7pm ET. Answer every top-level comment in the first two hours. Be factual and never defensive. Expect "how is this different from HeyClicky?" and answer with the open-source, no-account and plan facts, not the speed.

---

## Product Hunt

- **Name:** Perry
- **Tagline** (60 max): `Ask how to do anything on your Mac. Perry points at it.`
- **Topics:** Mac, Artificial Intelligence, Open Source, Productivity
- **Description** (260 max):

> Perry lives in your Mac's notch. Ask how to do something in any app, and Perry points at each control on your screen. Or let it do the step for you. Free and open source, no account. Runs on your ChatGPT or Claude plan, an API key, or a local model.

- **Gallery:** the 1080p video first, then the four README screenshots (guide, task, ask, routines).
- **Maker comment:**

> Hi Product Hunt. I built Perry because every "how do I do X in this app" question sends me to a search and a long video.
>
> Perry reads what is on your screen, then points at the exact button. It waits for you to click, then points at the next one. If you would rather not, click "Do it for me".
>
> It has no account and no subscription. You pick the model in Settings: your ChatGPT plan, Claude Code, an API key, or a local model. I would love feedback on which apps it gets wrong.

Ask for feedback, never for upvotes.

---

## Reddit

Disclose that you are the developer every time. Do not paste the same text twice. Space the posts days apart. Check each sub's rules page in a browser first.

### r/macapps: monthly "App Pile" megathread

The main feed needs a repo older than one year or 100+ stars. Post in the megathread until then.

> **Perry** (free, open source, Apache-2.0). I am the developer.
>
> A notch app that teaches you any Mac app. Ask how to do something, and Perry points at each control on your screen. You can also let it do the step.
>
> - Pricing: free. No account. Uses your ChatGPT or Claude plan, an API key, or a local model.
> - Requirements: macOS 14+, Apple Silicon.
> - Privacy: no server, no telemetry. It never reads banking, password manager or checkout windows.
> - Download: signed and notarized DMG at https://github.com/hridaya423/perry/releases/latest

### r/ClaudeAI: "Built with Claude" megathread (feed post at 50+ karma)

> I built Perry, a free Mac app that runs on your Claude Code login. You ask how to do something in any app, and it points at the button on your screen, or clicks it.
>
> Perry runs `claude -p` with your existing sign-in, so there is no API key and no extra bill. Perry exposes its screen tools to Claude through a local MCP server, and every action goes through the same approval rules as the other brains.
>
> Demo and code: https://github.com/hridaya423/perry

### r/LocalLLaMA or r/ollama

Test a full guide with a local model before you post this. The README only says local servers work, and this session did not test guide quality on one.

> Perry is a free, open-source Mac app that points at the button you need in any app. It also runs on a local OpenAI-compatible server such as Ollama, so the screen data never leaves your Mac. [Add the model you tested and how well it guided.]
>
> https://github.com/hridaya423/perry

### r/AI_Agents, r/SideProject, r/MacOSApps

Lead with the build story. Example opening:

> Since August, I have built a computer-use agent that teaches instead of only doing. It points at each control and waits for you to click. Here is what I learned about reading the macOS accessibility tree.

---

## Lists and directories

| Where | How | Note |
|---|---|---|
| [awesome-mac](https://github.com/jaywcjlove/awesome-mac) (118k stars) | PR to the AI Tools section | Sync README, -zh, -ja, -ko entries |
| [open-source-mac-os-apps](https://github.com/serhii-londar/open-source-mac-os-apps) (51k) | Edit `applications.json`, one PR | Description ends with a period |
| [awesome-computer-use](https://github.com/ranpox/awesome-computer-use) | PR | Already lists a macOS accessibility agent |
| [awesome-ai-agents (e2b)](https://github.com/e2b-dev/awesome-ai-agents) | PR or form | Open-source section |
| [awesome-local-llm](https://github.com/rafska/awesome-local-llm), [Awesome-Ollama](https://github.com/EndoTheDev/Awesome-Ollama) | PR | After you test a local model |
| [awesome-swiftui](https://github.com/vlondon/awesome-swiftui) | PR | Open Source Apps section |
| [AlternativeTo](https://alternativeto.net) | Suggest application | Free, or $5 priority review |
| [MacUpdate](https://www.macupdate.com/help/submit-app) | Submit app | Free, human review |
| [SaaSHub](https://www.saashub.com/services/submit) | Submit | Free |
| [OpenAlternative](https://openalternative.co/submit) | Submit | Free |
| [Peerlist Launchpad](https://peerlist.io/launchpad) | Launch on a Monday | Free |
| [Changelog News](https://changelog.com/news/submit) | Submit, explain why it is news | Free |
| [iOS Dev Weekly](https://iosdevweekly.com) | Submit the how-it-works write-up | Free |
| [daily.dev](https://daily.dev/submit-a-story/) | Submit the write-up | Free |
| 9to5Mac (tips+contact@9to5mac.com), [MacStories](https://www.macstories.net/contact/) | Short pitch with the video | Only after traction |

**Do not post to:** r/opensource (bans AI projects since 2026-10-24), awesome-macOS by iCHAIT (bans LLM and agent apps), r/productivity (bans self-promotion), r/apple, Futurepedia ($497).

**Later, when stars allow:** Homebrew cask (225 stars), r/macapps main feed (100 stars).

**Non-English:** V2EX 分享创造, sspai 少数派, GeekNews "Show GN", and Zenn are good fits. Each one rejects machine-translated or generated posts, so write those yourself.

## Benchmark

Publish the method before any post uses the numbers. HN and X replies will ask, and a missing method turns a win into a fight. State:

- the Mac model and macOS version,
- the model each app used,
- the exact task text,
- runs per task, and whether a time is the median or a single run,
- what "false success" means.

| Task | Perry | HeyClicky | Ratio |
|---|---|---|---|
| Rename | 8.1 s | 24.6 s | 3.0x |
| Folder | 18–32 s | 28.7 s | 0.9–1.6x |
| PDF facts | 6.1 s | 8.5 s | 1.4x |
| Web table | 4.1 s | 8.5 s | 2.1x |
| Web form | 18.1 s | handed off to a background job | Perry only |
| TextEdit | 12–14 s | 32.8 s | 2.3–2.7x |

Median 2.1x, geometric mean 1.9x, total 56 s against 103 s. Say "about 2x faster on the median task, up to 3x". Do not say "consistently 2x". The folder and PDF tasks break it.

## Rules for launch week

- Reply to every reply on X in the first two hours.
- One new app demo per day on X, picked from the replies.
- Never ask for votes on HN, Product Hunt or Reddit.
- Never put "killed" or an insult in a headline. Name HeyClicky only next to the benchmark.
- Track stars per channel with `gh api repos/hridaya423/perry --jq .stargazers_count` before and after each post.
