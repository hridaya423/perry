# Perry distribution research (2026-11-04)

Scope: where to post Perry (free, AGPL-3.0, macOS 14+, Apple Silicon, notch app, works with ChatGPT/Claude Code plans, API keys, Ollama). No repo files were edited.

## Read this first: caveats and gates

**Evidence quality.**
- Reddit blocked every direct fetch (curl, old.reddit, .json, the fetch proxy, most Redlib mirrors). Subreddit rules below come from search snippets, mod-post mirrors, and rule-tracking sites (Thread Otter, Reddifier). Several of those are auto-generated, so treat them as leads. **Open each sub's rules page in a browser before posting.** Entries marked "(unverified)" have no primary or mirrored mod text.
- Subscriber counts come from GummySearch snapshots (undated, probably 2025) unless noted. Two look suspect (r/LocalLLaMA and r/selfhosted both show 866k). Use them only for ranking.
- Directory pricing and dofollow status come mostly from SEO-vendor blogs. Where I loaded the submission page myself, I say so. Dofollow claims are unverified unless stated.

**Perry's own state affects eligibility** (checked with `gh api repos/hridaya423/perry` on 2026-11-04):
- The repo shows **1 star, 0 forks, 0 watchers, created 2026-11-03**, AGPL-3.0.
- Several venues gate on repo age or stars:
  - r/opensource: 1 year of maintenance and multiple contributors.
  - r/selfhosted: project at least 3 months old.
  - r/macapps main feed: a repo over 1 year old or 100+ stars.
  - Homebrew cask self-submission: 225 stars, 90 forks, or 90 watchers.
- A newly created repo will fail these gates even if the commit history is older.
- Perry is AI-centric. Two lists explicitly exclude that category (see below).

**Hard blockers found:**
- **r/opensource**: since 2026-10-24 it bars projects that use AI, are made by AI, or are intended for AI. Promoted projects must be maintained for at least 1 year, have multiple contributors, have an existing community, and use an OSI license ([ppc.land](https://ppc.land/r-opensource-bans-ai-built-projects-for-its-98-000-weekly-visitors/), [Tom's Hardware](https://tomshardware.com/tech-industry/artificial-intelligence/reddits-r-opensource-bans-ai-made-and-ai-focused-projects-also-bans-non-english-speakers-sweeping-new-rules-spark-backlash-over-linux-kernel-contributions-and-solo-developers)). **Do not post.**
- **awesome-macOS (iCHAIT)**: its contributing file says "No AI prompt wrappers or software whose main purpose is interfacing with generative tools like LLMs, chatbots, code generation APIs and similar, including agents" and "No Electron" ([contributing.md](https://raw.githubusercontent.com/iCHAIT/awesome-macOS/HEAD/.github/contributing.md)). Perry is an LLM-driven agent, so a PR would be closed. **Skip.**
- **r/productivity**: self-promotion banned (Thread Otter summary, unverified).
- **Homebrew cask**: not yet eligible (see Directories).

**HN warning.** The official Show HN page now says: "The project should be non-trivial. Don't post quickly-generated one-offs... Explain how and why." ([showhn.html](https://news.ycombinator.com/showhn.html)). Lead with the engineering story: how Perry reads the accessibility tree, how it points at controls, how it clicks.

**General.** Never ask for upvotes (HN and Product Hunt both punish it). Disclose that you are the author. Do not paste identical text across subs.

---

## 1. Subreddits

Fit: 1 = poor, 5 = ideal. "Ban" flags outright or effective bans. Video column is "unverified" when I could not confirm; most subs allow native video or a link to one, but check the sub's media rule.

| Subreddit | Subscribers (approx; source) | Self-promo rule (link) | Flair / weekly thread | Demo video? | Fit | Ban? |
|---|---|---|---|---|---|---|
| r/macapps | ~188k (Sentinel, 2025-11) to ~260k (GummySearch) | Tiered "Trust vs Transparency" system. Main-feed devs need a trust or transparency path (e.g. GitHub repo over 1 year old or 100+ stars). Everyone else is limited to the monthly "App Pile" megathread. Once per developer per 30 days (counted from last app post, even if removed). 10 combined karma to post. 10 sub karma before promoting in comments. Disclose relationship. Sources: [Reddifier](https://reddifier.com/free-subreddit-analysis-tool/r/macapps), [Thread Otter](https://www.threadotter.com/subreddit-rules/macapps), [App Pile megathread July 2026](https://rl.klein.ruhr/r/macapps/comments/1uknpm8/megathread_the_app_pile_july_2026/oxns50g). Rules: https://www.reddit.com/r/macapps/about/rules | Open-source apps prefix title `[OS]`. Flair hierarchy Lifetime > Subscription > Free. PCP template for main-feed promo. Monthly "App Pile" megathread for others. | Unverified. Showcase posts with screenshots are the norm. | **5** | No, but gated. Perry (1 star, new repo) probably goes in the App Pile first. |
| r/MacOS | ~655k (GummySearch) | Thread Otter: "promotion allowed only with moderator permission"; commercial or repeated promo should modmail first (unverified, auto-classified). https://www.reddit.com/r/MacOS/about/rules | Unknown | Unverified; screenshots or demo links are typical for "I made..." posts | 4 | Not banned; modmail first |
| r/mac | ~3.1M (GummySearch) | No clear rule found ([Thread Otter](https://www.threadotter.com/subreddit-rules/mac)). Assume no promo until the mods say yes. | Unknown | Unverified | 2 | Treat as no |
| r/apple | ~6.5M | Not profiled anywhere I could reach (unverified). Historically strict. | Unknown | Unverified | 1 | Treat as no |
| r/MacOSApps | ~29k (GummySearch) | Promo allowed with developer disclosure; many top posts say "I'm the developer" and include download, verification and pricing (Thread Otter, unverified). https://www.reddit.com/r/MacOSApps/about/rules | Unknown | Unverified | 4 | No |
| r/ClaudeAI | ~1.2-1.3M ([Hive Index](https://thehiveindex.com/communities/r-claudeai/), GummySearch) | Project showcases must follow Rule 7. Feed showcase needs OP total karma at least 50; newer users are sent to the pinned "Built with Claude" Project Showcase Megathread (posted 2026-04-15) ([mod comment](https://redlib.groet-infra.nl/r/ClaudeAI/comments/1sly3jm/built_with_claude_project_showcase_megathread/okwm51z/?context=3)). Rule 7 text not retrieved. https://www.reddit.com/r/ClaudeAI/about/rules | Showcase flair / megathread | Unverified | 4 (Perry uses Claude Code plans) | No |
| r/ClaudeCode | ~482k | Not profiled (unverified). Expect a showcase flair plus karma gate like r/ClaudeAI. | Unknown | Unverified | 4 | Unknown |
| r/LocalLLaMA | ~866k (suspect; same as r/selfhosted in the snapshot) | Rules overhauled early May 2026; mods said Rule 4 (self-promotion) was the biggest abuse area and automod now removes more. Older wiki: min 10 karma to comment, 5 sub karma to post, 1/10 self-promo guideline, affiliation must be disclosed, LLM-translated posts need disclosure. Sources: [r.datuan.dev mirror of wiki](https://r.datuan.dev/r/LocalLLaMA/wiki/index), [Sentinel snapshot](https://reddit.sentinel-team.org/posts/1t1a3j7/snapshots/2026-05-09T00%3A46%3A53.937033Z). A user asked if open-source projects are OK there; answer not retrieved. https://www.reddit.com/r/LocalLLaMA/about/rules | Unknown | Unverified | 4 (Ollama and local models angle; keep it about the local path) | Risky: AI-written slop is a live complaint |
| r/ollama | ~143k | Not profiled (unverified). | Unknown | Unverified | 4 | Unknown |
| r/LocalLLM | ~260k | No clear rule ([Thread Otter](https://www.threadotter.com/subreddit-rules/LocalLLM)); links permitted | Unknown | Unverified | 3 | No |
| r/ChatGPT | ~11.7M | Thread Otter: promo only with mod permission or designated threads (unverified). https://www.reddit.com/r/ChatGPT/about/rules | Unknown | Unverified | 2 | Treat as no without modmail |
| r/ChatGPTPro | ~623k | No clear rule (Thread Otter) | Unknown | Unverified | 2 | Unknown |
| r/ChatGPTCoding | ~409k | Weekly Self Promotion Thread for product links; promo posts elsewhere may be removed ([Thread Otter](https://www.threadotter.com/subreddit-rules/chatgptcoding), [example thread](https://redlib.hackliberty.org/r/ChatGPTCoding/comments/1fjhnw1/selfpromotion_thread_8/mpkondh/?context=3)) | Weekly self-promo thread | Unverified | 3 | Use the thread only |
| r/OpenAI | ~2.9M | Mod permission or designated threads (Thread Otter, unverified) | Unknown | Unverified | 2 | Treat as no |
| r/Anthropic | ~238k | No explicit rules found; contact mods first (Thread Otter) | Unknown | Unverified | 2 | Unknown |
| r/artificial | ~1.4M | Self-promo is Rule 2; contact mods for permission (Thread Otter) | Unknown | Unverified | 2 | Needs mod OK |
| r/ArtificialInteligence | ~2.0M | "Verified Founder" style flairs need modmail verification (company email, LinkedIn, GitHub) before pitching ([Thread Otter](https://www.threadotter.com/subreddit-rules/ArtificialInteligence)) | Verified flair | Unverified | 2 | Needs verification |
| r/AI_Agents | ~476k | Not profiled (unverified). Large and active in agent showcases. | Unknown | Unverified | 4 | Unknown |
| r/LLMDevs | ~179k | Mods tightened Rule 5 in 2025: say how your project differs; disclose affiliation ([Thread Otter](https://www.threadotter.com/subreddit-rules/LLMDevs)) | Unknown | Unverified | 3 | No, but strict |
| r/mcp | ~127k | Unclear; modmail first. Only relevant if Perry exposes MCP (unknown). | Unknown | Unverified | 1 | Unknown |
| r/vibecoding | ~392k | Rules unclear; ask mods (Thread Otter). Perry is not mainly a vibe-coding tool. | Unknown | Unverified | 2 | Unknown |
| r/opensource | ~399k | **New rules 2026-10-24: bars AI-using, AI-made or AI-intended projects. Promoted projects need 1+ year maintained, multiple contributors (reported as 3+), existing community, OSI license, English only.** [runtimewire](https://runtimewire.com/article/r-opensource-bars-ai-projects-and-requires-a-year-of-maintenance-for-promotion), [winbuzzer](https://winbuzzer.com/2026/10/27/reddits-open-source-forum-bans-ai-assisted-projects-xcxwbn/) | n/a | n/a | 1 | **Yes, effectively banned for Perry** |
| r/selfhosted | ~866k (suspect) | March 2026: "New Project Friday" stays; projects at least 3 months old. April 2026: weekly "New Project Megathread" on Fridays; author must state AI involvement; self-promo rules still apply ([rules update](https://redlib.groet-infra.nl/r/selfhosted/comments/1rmt39o/rules_update_new_project_friday_here_to_stay/), [Q2 megathread](https://redlib.groet-infra.nl/r/selfhosted/comments/1sf9t5k/new_project_megathread_week_of_07_apr_2026/)). Rules: https://redlib.groet-infra.nl/r/selfhosted/wiki/rules | Weekly Friday megathread | Unverified | 1 (Perry is a desktop app, not self-hosted) | Wrong topic; also fails the 3-month age gate |
| r/coolgithubprojects | ~134k | GitHub-hosted only; reposts OK after 6+ months; language flair auto-assigned (Thread Otter, auto-classified) | Auto language flair | Unverified | 3 | No |
| r/SideProject | ~891k | No clear written rule found; weekly "share your project" threads reportedly welcome promo, and you should engage with others ([Hive Index](https://thehiveindex.com/communities/side-project/), [IH thread](https://www.indiehackers.com/post/what-subreddits-have-you-found-that-actually-allow-and-encourage-self-promotion-864d4da1cd)). Not to be confused with r/sideprojects. | Unknown | Unverified | 4 | No |
| r/startups | ~2.1M | Promo and project links only in designated "Share Your Startup" or weekly threads, or with mod approval (Thread Otter, July 2026). One source claims a 500+ karma minimum (unverified). | Weekly thread | Unverified | 2 | Effectively no outside the thread |
| r/SaaS | ~840k | Put the main ideas in the body; external link only at the end; over-promotional posts are removed ([Thread Otter](https://www.threadotter.com/subreddit-rules/SaaS)) | Unknown | Unverified | 2 (Perry is free OSS, not SaaS) | No |
| r/indiehackers | ~200k | "Use SHOW IH flair for self-promo (one-time allowed)"; blatant ads or repeat promo removed (Thread Otter) | `SHOW IH` flair | Unverified | 3 | No |
| r/alphaandbetausers | ~52k | Rules unclear; built for tester recruitment (Thread Otter) | Unknown | Unverified | 3 | No |
| r/roastmystartup | ~37k | Disclose you're the founder; ad-style posts get called out (Thread Otter) | Unknown | Unverified | 2 | No |
| r/swift | ~143k | Listed as "Self-promotion restricted" with an original-source requirement ([ThreadFox](https://threadfox.vip/rules?page=10)) | Unknown | Unverified | 3 (frame as a Swift technical post) | Restricted |
| r/SwiftUI | not retrieved | No clear rule (Thread Otter). Perry is a SwiftUI/AppKit app, so a technical write-up fits. | Unknown | Unverified | 3 | Unknown |
| r/iOSProgramming | ~209k | Self-promo reportedly limited to Saturday posts, one app per year ([okara.ai list](https://okara.ai/blog/subreddits-that-allow-self-promotion)); also an "App Saturday" pattern | Saturday thread | Unverified | 2 (iOS-focused) | Restricted |
| r/macOSBeta, r/AppleSilicon | not retrieved | Not researched | n/a | n/a | 1 | n/a |
| r/accessibility | ~22k | No clear rule (Thread Otter). Perry's accessibility-API angle helps, but this is a human-accessibility community; a pitch can read as off-topic. | Unknown | Unverified | 2 | Unknown |
| r/productivity | ~4.3M | Self-promotion and AI-generated content banned; links prohibited ([Thread Otter](https://www.threadotter.com/subreddit-rules/productivity)) | n/a | n/a | 1 | **Yes, bans self-promotion** |
| r/software | ~383k | No clear rule (Thread Otter); links allowed | Unknown | Unverified | 2 | No |
| r/InternetIsBeautiful | ~16.6M | Self-promo allowed (Thread Otter) but the sub is for web sites, not Mac apps | n/a | n/a | 1 | Off-topic |
| r/AppHookup | ~210k | Developer posts only with explicit mod approval; it is for deals (Thread Otter) | n/a | n/a | 1 | Not for free OSS |
| r/buildinpublic, r/programming, r/webdev | 129k / 6.9M / 3.3M | Not verified. r/programming and r/webdev are not for app promo. | n/a | n/a | 1 | Skip |

Reddit tactics (consistent across sources): comment genuinely in each sub for a couple of weeks before posting, keep karma above each sub's floor, disclose authorship, and never cross-post identical text. Space posts days apart.

---

## 2. Directories and launch sites

| Site | Submission URL | Cost | Approval time | Dofollow? | Fit / notes |
|---|---|---|---|---|---|
| **Hacker News (Show HN)** | https://news.ycombinator.com/submit (title must start "Show HN:") | Free | Instant. Appears on /shownew. | Unverified | 5. Must be non-trivial, something people can try, and you must be around to answer ([rules](https://news.ycombinator.com/showhn.html)). No upvote asking. Perry's DMG needs no signup, which helps. |
| **Product Hunt** | https://www.producthunt.com (new post from your account; site blocks scripted fetch) | Free | Goes live 12:01 AM PT; schedule up to a month ahead | PH link is generally followed (unverified) | 4. Personal account only; build the profile early; vote-integrity enforcement is strict ([submission-reviews](https://submission-reviews.com/guides/launch-on-product-hunt), [100tasks](https://www.100tasks.com/blog/product-hunt-launch-checklist)). Limits: 60-char tagline, 500-char description. |
| **Lobsters** | https://lobste.rs (invite-only) | Free | n/a | Unverified | 2. Invite tree; users are "new" for 70 days and cannot submit unseen domains. Has `mac`, `show`, `ai`, `swift` tags. Needs an inviter, so only if you know a member ([about](https://lobste.rs/about)). |
| **Indie Hackers** | https://www.indiehackers.com/products/new (blocks bots) | Free | Immediate | Unverified | 3. Product page plus a community post; community prefers helping over promo ([IH thread](https://www.indiehackers.com/post/how-to-promote-a-product-on-indie-hackers-b1fe5d063a)). |
| **AlternativeTo** | https://alternativeto.net (account, then "Suggest new application"; [FAQ](https://alternativeto.net/faq)) | Free; optional $5 priority review (about 1-2 business days) | Free queue length unclear; one source says months | Unverified | 4. List as an alternative to Apple Intelligence/Siri, Claude "computer use" apps, Guidde, WalkMe, Scribe. Strong AI-citation target per Launch Almanac. |
| **OpenAlternative** | https://openalternative.co/submit (magic-link login) | Free (per [IdeaProof](https://ideaproof.io/launch-directories/open-alternative)) | Unknown | Reported dofollow, DR 51 (unverified) | 3. Needs: open source, actively maintained, English, clear proprietary alternative. One critic says the site is ad- and partner-funded. |
| **opensourcealternative.to** | https://opensourcealternative.to/submit (loaded) | Free waitlist (6+ months) or **$29** for 48-hour review | 48 h paid; 6+ months free | Unverified | 2. Its guidelines require "self-hosted" projects, which Perry is not. |
| **DevHunt** | https://devhunt.org (GitHub login, then Submit) | Free listing; paid launch week (sources conflict: $19 to $49) | Unknown | Reported dofollow | 2-3. Dev tools only (APIs, CLIs, SDKs, IDEs, developer agents). Perry's user is not primarily a developer. ([guide](https://aiidelist.com/product-launch-sites/devhunt)) |
| **Uneed** | https://www.uneed.best/submit-a-tool (loaded) | Free queue ("can be weeks"); $29.99 to skip | Weeks | Reported dofollow, DR 74-77 | 3. Account needed after the page scan. Wants a badge back for some links. |
| **Peerlist Launchpad** | https://peerlist.io/launchpad (blocks bots) | Free | Launches open every Monday | Conflicting (nofollow/ugc vs dofollow top 5) | 3. Developer and designer audience. |
| **MicroLaunch** | https://microlaunch.net (account, "New Launch") | Free tier; premium from about $39 | Month-long cycle | Reported dofollow, DR ~59 | 3. |
| **Fazier** | https://fazier.com/submit (loaded) | Free (reviewed within 30 days, backlink badge required); paid $29-$49+ | Up to 30 days | Dofollow for top-3 daily on paid tiers | 2-3. |
| **BetaList** | https://betalist.com/submissions/new (loaded) | **Page now says "pick a plan"; nothing is published until you pay** | Older guides cite a 4-6 week free queue (now apparently gone) | Unverified | 2. Prefers pre-launch startups. |
| **SaaSHub** | https://www.saashub.com/services/submit (loaded) | Free | Unknown | Unverified | 3. Alternatives pages, AI citations. |
| **There's An AI For That** | https://theresanaiforthat.com/get-featured/ (loaded) | Reported **$49** listing, **$437** with newsletter spot; a free monthly route via X is rumored | 1-2 days (paid) | Followed link reported (unverified) | 3. Large AI audience; confirm live pricing first. |
| **Toolify** | https://www.toolify.ai/submit | Reported **$99** one-time, no free route | Within about 48 h | Unverified | 2. |
| **Futurepedia** | https://www.futurepedia.io (submit page 404s in my check) | Reported **$497** enhanced listing; no free form (Oct 2026 review) | n/a | Unverified | 1. Skip. |
| **Tell Us Your App** | https://tellusyour.app ("Submit app"; macOS filter; 53,850 apps; 16 languages) | Unknown | Unknown | Unverified | 3. Indie app catalog; includes giveaways and launch guides. |
| **MacUpdate** | https://www.macupdate.com/help/submit-app ; [listing guidelines](https://macupdate.freshdesk.com/support/solutions/articles/5000548248-listing-guidelines) | Free | Human review; can reject listings | Unverified | 4. Needs download link (DMG fine), product page, version matching the app's internal version. Large legacy Mac audience. |
| **Setapp** | https://docs.setapp.com/docs/preparing-your-application-for-setapp | Revenue-share model; signed agreement | Application review | n/a | 1. Needs Developer ID + notarization (Perry has both), KYC and a signed agreement. A free AGPL app is a poor fit. |
| **Homebrew cask** | PR to `homebrew-cask` ([Acceptable Casks](https://docs.brew.sh/Acceptable-Casks)) | Free | PR review | n/a | 4 later. Self-submission by the repo owner needs at least 90 forks, 90 watchers or 225 stars. Perry has 1 star, so not yet. Meanwhile consider your own tap (`brew tap`), which has no notability bar (general Homebrew behavior; not re-verified here). |
| **Launching Next / TinyLaunch / Tiny Startups / Smol Launch / Huzzler / 10words / Startup Fame / PeerPush** | e.g. https://www.launchingnext.com/submit/ , https://www.tinylaunch.com/ , https://www.tinystartups.com/ | Free (per [Launch Almanac](https://launchalmanac.com/launch-directories-2026), verified by them Aug 2026) | Varies | Several need a badge on your site for dofollow | 2. Low-audience backlink sites; batch them after the main launches. |
| **Dev.to / Hashnode / Medium** | n/a (write-up platforms) | Free | Instant | Unverified | 3. A technical write-up ("how Perry points at controls") feeds HN, daily.dev and newsletters. Not re-verified here. |
| **daily.dev** | https://daily.dev/submit-a-story/ | Free | Unknown | Unverified | 3. Developer feed; post the write-up, not the landing page. |

---

## 3. GitHub awesome-lists

Star counts from `gh api` on 2026-11-04. "Last push" is the repo's most recent push.

| List | Repo | Stars | Contribution rule | Fit |
|---|---|---|---|---|
| awesome-mac | https://github.com/jaywcjlove/awesome-mac | 117,749 | PR per app, title-case, alphabetical within category, search for duplicates; entries synced across `README.md`, `-zh`, `-ja`, `-ko`; AI-assisted PRs allowed ([CONTRIBUTING](https://raw.githubusercontent.com/jaywcjlove/awesome-mac/master/docs/CONTRIBUTING.md)). The README has an "AI Tools" section with AI/agent apps (Enconvo etc.). Use the OSS and freeware icons. | **5. Best durable list.** |
| open-source-mac-os-apps | https://github.com/serhii-londar/open-source-mac-os-apps | 51,215 | Edit `applications.json`, not the README; one PR per app; description ends with a period; deleted if it stops building or is unmaintained ([CONTRIBUTING](https://raw.githubusercontent.com/serhii-londar/open-source-mac-os-apps/HEAD/CONTRIBUTING.md)) | **4** |
| awesome-macOS (iCHAIT) | https://github.com/iCHAIT/awesome-macOS | 19,437 | **Bans LLM/agent interface apps and Electron** ([contributing.md](https://raw.githubusercontent.com/iCHAIT/awesome-macOS/HEAD/.github/contributing.md)) | **1: do not submit** |
| awesome-ai-agents (e2b) | https://github.com/e2b-dev/awesome-ai-agents | 30,796 (last push 2026-08-21) | PR or Google form; alphabetical, correct category ([README](https://github.com/e2b-dev/awesome-ai-agents)) | 3. Has an "Open-source projects" section. |
| awesome-ai-agents (slavakurilyak) | https://github.com/slavakurilyak/awesome-ai-agents | 2,882 | Prefers a submission issue. Needs a public repo with a substantive non-bot commit in the last 6 months; no star minimum ([CONTRIBUTING](https://raw.githubusercontent.com/slavakurilyak/awesome-ai-agents/HEAD/CONTRIBUTING.md)) | 3. Perry qualifies on the rules as written. |
| awesome-agents (kyrolabs) | https://github.com/kyrolabs/awesome-agents | 2,991 | Not read | 2 |
| awesome-computer-use (ranpox) | https://github.com/ranpox/awesome-computer-use | 587 (last push 2026-04-15) | "We welcome contributions" (PR). Already lists a macOS accessibility-API agent (Fazm), so Perry is on-topic. | **4** |
| awesome-computer-use (philfung) | https://github.com/philfung/awesome-computer-use | 24 | Self-described opinionated, quality over quantity | 2 |
| awesome-computer-use (12britz) | https://github.com/12britz/awesome-computer-use | 18 | Lists 139 open-source "AI operates your desktop" projects | 2 |
| acu (trycua) | https://github.com/trycua/acu | 1,809 (last push 2025-09-26) | Stale; skip unless it revives | 1 |
| Awesome-GUI-Agents (ZJU-REAL) | https://github.com/ZJU-REAL/Awesome-GUI-Agents | 467 | Research and paper oriented | 1 |
| GUI-Agents-Paper-List (OSU-NLP) | https://github.com/OSU-NLP-Group/GUI-Agents-Paper-List | 923 | Papers only | 1 |
| awesome-local-llm (rafska) | https://github.com/rafska/awesome-local-llm | 3,031 | Lists local-LLM front ends | 3 |
| awesome-local-llms (vince-lam) | https://github.com/vince-lam/awesome-local-llms | 811 | Rules not read | 2 |
| Awesome-Ollama | https://github.com/EndoTheDev/Awesome-Ollama | 494 | Rules not read | 3 |
| awesome-swiftui (vlondon) | https://github.com/vlondon/awesome-swiftui | 1,961 | Has an "Open Source Apps" section | 3 |
| awesome-swiftui (onmyway133) | https://github.com/onmyway133/awesome-swiftui | 1,080 | Rules not read | 2 |
| awesome-swift | https://github.com/matteocrippa/awesome-swift | 26,361 | Library list; it links out to open-source-mac-os-apps for apps, so submit there instead | 2 |
| awesome-claude-code | https://github.com/hesreallyhim/awesome-claude-code | 57,259 | Rules not read. Perry only uses Claude Code plans as a provider, so the fit is tangential. | 2 |
| awesome-privacy | https://github.com/Lissy93/awesome-privacy | 10,047 | Rules not read; "no account, local models" angle | 2 |
| awesome-mcp-servers | https://github.com/punkpeye/awesome-mcp-servers | 97,308 | Only for MCP servers. Skip unless Perry ships one. | 1 |
| awesome-selfhosted | https://github.com/awesome-selfhosted/awesome-selfhosted | 333,752 | Self-hosted server software only | 1 |
| awesome-accessibility | https://github.com/lukeslp/awesome-accessibility | 95 | Tiny | 1 |

### Newsletters and media

| Outlet | Submission path | Cost | Fit / notes |
|---|---|---|---|
| **Changelog News** | https://changelog.com/news/submit (sign in; fields: URL, title, "what's interesting") | Free | 4. "Submitting your own work is also encouraged." No how-tos or commercial products; "do your best to convince us why something is newsworthy" ([form](https://changelog.com/news/submit)). Perry is free OSS, so it qualifies. |
| **Console.dev** | Email hello@console.dev ([about](https://console.dev/about)); also a free "Beta Console" list | Free (no paid reviews) | 2. Criteria ask whether the primary user is a developer and whether it fits the dev cycle ([selection criteria](https://console.dev/selection-criteria)). Perry is general-user, so a long shot. |
| **iOS Dev Weekly** | "Submit a Link" at https://iosdevweekly.com (acquired by droidcon May 2026; [about](https://iosdevweekly.com/about)) | Free | 3. Swift/Apple developer audience. Submit a technical write-up rather than the product page. |
| **Open Source Updates for Swift Projects** | https://ossp-updates.beehiiv.com/ (listed in awesome-swift) | Free | 3. Bi-weekly; submission route not checked. |
| **The Rundown AI** | https://www.therundown.ai/submit (newsletter feature option; Supertools directory recommendations via support@therundown.ai) | Newsletter feature is likely paid (unverified); directory recommendation by email is free | 3. |
| **TLDR (AI / Dev / main)** | No editorial form found; only https://advertise.tldr.tech/ (about $2.7k-$18k) | Paid ads | 2. Organic route: be on HN or GitHub trending (not verified). |
| **Hacker Newsletter** | No submission; curated from HN | n/a | 3 indirectly. Reaching HN is the entry. |
| **Ben's Bites** | Third-party guides claim a form on bensbites.com; unverified | Unknown | 2. |
| **MacStories** | https://www.macstories.net/contact/ ; no tips process found | Free | 3. Long shot; pitch only with a polished demo. |
| **9to5Mac** | tips+contact@9to5mac.com ([contact](https://9to5mac.com/contact/)) | Free | 2. |
| **MacTrast** | Public tip form | Free | 2. |
| **TAAFT newsletter** | Via get-featured page (paid) | $437 reported | 2. |

---

## 4. Non-English communities

| Community | Audience | How to post appropriately | Fit |
|---|---|---|---|
| **V2EX, 分享创造 node** ([go/create](https://www.v2ex.com/go/create)) | Large Chinese developer forum. The node says "欢迎你在这里发布自己的最新作品" and has 38,603 topics. Recent posts are indie apps (Mac/iOS) in Chinese, some giving away redeem codes. | Write in Chinese yourself, no machine translation. Use the 分享创造 node, not a general one. Explain the build story and what is hard. V2EX sells promoted slots to PRO members, so keep the post a project share, not an ad. I did not find the node's written rules; read the pinned help doc first. | 4 |
| **少数派 (sspai), Matrix** ([sspai.com](https://sspai.com)) | Chinese productivity and app audience; Mac heavy. | Matrix welcomes developer self-recommendation articles (「开发者说」), and an 独立开发者扶持计划 reviews each submitted app. Eligibility is bootstrapped solo devs or teams under 20 with no outside funding. Editors test the product, and it needs a clear use case and polished UI ([sspai post](https://sspai.com/post/40262), [series](https://sspai.com/series/147/list)). Details found are dated; confirm current rules. | 4 |
| **Zhihu** | Large Chinese Q&A and article site | Not researched; no verified source found. | ? |
| **Zenn** ([guidelines](https://zenn.dev/guideline)) | Japanese engineers | Guideline: avoid posts whose main purpose is advertising a product; advertising belongs in a fixed message at the end of an article. Write a technical article (e.g. how an AI agent drives the macOS accessibility tree), based on real experience, in Japanese. Generative-AI spam is discouraged. | 3 |
| **Qiita** | Japanese engineers | Official guideline URL I tried returned 404. Qiita sells paid placements to companies ([search results](https://www.a-tm.co.jp/news/50933/)). Treat like Zenn: technical article first, link to the project second. | 3 |
| **Habr** ([rules](https://habr.com/ru/docs/help/rules/)) | Russian-language developers; English edition at habr.com/en | Moderation rejects advertising, press releases and text already published elsewhere; low text uniqueness (under 75%) is often sent back; new authors start in a sandbox with anonymous review ([memo](https://habr.com/ru/sandbox/edit/137162/)). So publish an original technical article on Habr first, not a repost. A corporate blog is a paid tool. | 2-3 |
| **GeekNews (news.hada.io)** | Korean developers | Pick "Show" type; "Show GN:" is auto-prefixed. Most Show posts are GitHub open-source projects. New accounts have a posting wait. Spam/promo domains can be restricted ([guidelines](https://news.hada.io/guidelines), [Show intro](https://news.hada.io/blog/show)). | 4 |
| **Tell Us Your App** | Multilingual indie catalog (16 languages) | Listing site rather than a forum; see Directories. | 3 |

General rule for all of them: write each post natively and differently, say you are the author, and lead with a technical story instead of a feature pitch.

---

## 5. Suggested order (not Perry-verified, based on gates above)

1. Prepare a write-up and a 30-60 s demo video first. Everything else links to them.
2. Post in venues with no age gate: Show HN, Product Hunt (personal account), AlternativeTo, MacUpdate, awesome-mac, open-source-mac-os-apps, awesome-computer-use.
3. Post in r/macapps (App Pile), r/ClaudeAI megathread, r/ClaudeCode and r/LocalLLaMA/r/ollama on different days.
4. Postpone gated venues until stars and repo age grow: Homebrew cask (225 stars), r/macapps main feed (100 stars or 1 year), r/selfhosted (3 months, wrong topic anyway).
5. Skip: r/opensource, awesome-macOS, r/productivity, r/apple, Futurepedia.
