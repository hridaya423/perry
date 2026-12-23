# Perry launch research: platform algorithms and case studies

Date of research: 2026-11-04. Labels: **[V]** verified from code, official docs or a primary record I read this session. **[S]** secondary or third-party data I read. **[F]** folklore, vendor blog or unverified. **[J]** my judgment.

Gaps I could not close are in the last section.

---

## 1. X (Twitter) ranking

### 1.1 What the code says [V]

Source: the xAI repo `xai-org/x-algorithm` (created 2026-01-19, pushed 2026-11-04, about 34k stars per the GitHub API). Pages: [README](https://github.com/xai-org/x-algorithm), [param.rs](https://github.com/xai-org/x-algorithm/blob/main/home-mixer/params/param.rs), [scoring.rs](https://github.com/xai-org/x-algorithm/blob/main/xai-value-model/scoring.rs), [BIDIRECTIONAL_BOOST_CHANGE.md](https://github.com/xai-org/x-algorithm/blob/main/docs/BIDIRECTIONAL_BOOST_CHANGE.md).

The README says the repo's defaults are synced by cron to the primary production values. The "Notable Updates" section dates the August 13, 2026 release as the first to include real weights and filtering code.

**How scoring works.** A transformer model ("Phoenix") predicts the probability that the viewer takes each action on a post. The final score is `Σ weight_i × P(action_i)`. The weights multiply the viewer's own predicted probabilities, not raw counts.

The README says so explicitly and warns against "one report cancels 468 likes" readings. See the README sections "How weights work" and "Scoring and Ranking", and the comment block above `FavoriteWeight` in `param.rs`.

**Current default weights from `param.rs`** (the "Cron-synced production default" claim comes from the README):

| Action | Weight |
|---|---|
| Share via copy link | **+20.0** |
| Reply | +5.0 |
| Quote | +5.0 |
| Share via DM | +5.0 |
| Follow author | +4.0 |
| Share (generic) | +2.0 |
| Repost | +1.0 |
| Like (favorite) | +0.66 |
| Continuous click dwell time | +0.4 |
| Click (into the post/conversation) | +0.3 |
| Open link | +0.2 |
| Dwell (binary) | +0.05 |
| Photo expand | +0.05 |
| Quoted click | +0.05 |
| Video open | +0.02 |
| Continuous dwell time | +0.006 |
| Profile click | 0.0 |
| Video quality view (VQV) | 0.0 |
| Post video weight | 0.0 |
| Not dwelled | -0.02 |
| Block author | -31.2 |
| Not interested | -52.272 |
| Mute author | -58.8 |
| Report | -234.0 |

- **Mutual-follow reply boost.** `BidirectionalFollowReplyWeightBoost` is +15.0. A predicted reply from an author you mutually follow is worth 5 + 15 = 20. Per the [change log doc](https://github.com/xai-org/x-algorithm/blob/main/docs/BIDIRECTIONAL_BOOST_CHANGE.md): A/B test July 10, 2026; rollout at 20 on July 13; cut to 15 on July 24.
- **Announcement.** [Nikita Bier's July 13, 2026 tweet](https://x.com/nikitabier/status/2076747704248758617) (9.95M views per fxtwitter): "boost visibility of your posts to your mutuals".
- **Reply-to-author-reply.** The 2023 weight of 75.0 is gone. There is no "reply engaged by author" action in the 2026 `param.rs`.
- **Bookmarks.** There is no bookmark action anywhere in the 2026 action list or weights. Bookmark advice is folklore [F]. Clicky's launch tweet had 12,652 bookmarks against 15,715 likes (section 5).
- **Profile clicks.** The weight is 0.0. The 2023 "good profile click" weight of 12.0 is not in the 2026 defaults.

**Dwell and attention.** Dwell time, click-dwell time and video continuation seconds are predicted continuous values. Two README updates:
- Oct 8, 2026: "Ranking predicts time spent much better."
- Oct 13, 2026: "Retrieval trained to surface posts people read all the way through."

Weights on these are small per unit, but they are per-second values.

**Video.** `MinVideoDurationMs` = 10,000. Video open weight is 0.02. VQV weight is 0.0. A test fixture in `scoring.rs` treats a video shorter than the minimum as "ineligible" for the VQV term.
- I found no native-video-versus-GIF distinction in the code.
- Any "video gets 2-3x" claim is [F].

**Adjustments after scoring** ([README](https://github.com/xai-org/x-algorithm#scoring-and-ranking)):
- **Author diversity.** Each additional post from the same author in one viewer's batch is multiplied by a decaying factor with a floor. The unit-test values are decay 0.5 and floor 0.25. I did not find the production numbers.
- **Out-of-network discount.** OON posts are multiplied by a factor below 1. The 2023 default was 0.75 ([ScoredTweetsParam.scala](https://github.com/twitter/the-algorithm/blob/main/home-mixer/server/src/main/scala/com/twitter/home_mixer/product/scored_tweets/param/ScoredTweetsParam.scala)). The 2026 test fixture also uses 0.75. In-network replies and reposts get the same discount.
- **New-author boost.** Authors with few impressions are lifted toward a target position.
- **Age filter.** `AgeFilter` removes posts older than 48 hours.
- **OON replies and reposts.** `OONRetweetReplyFilter` drops reposts and replies from accounts the viewer doesn't follow.
- **New accounts.** `NewUserMinEngagementFilter` removes OON posts below an engagement threshold for new accounts. That is relevant if the viewer is new, not the author.

**Out-of-network sources.** Phoenix retrieval, SimClusters, and a shared "popular posts" list that is "initially from the most-followed active accounts" ([README](https://github.com/xai-org/x-algorithm)).

**Negatives and abuse.** Visibility filtering is separate from ranking. `agatha/` labels accounts by blocks and reports relative to favorites. `user-cred-v2/` runs PageRank on follow and engagement edges. The README also says spam rules apply when a post is recommended to non-followers.

**Links [V].**
- No link penalty exists in `scoring.rs` or `param.rs` (searched for link/url). "Open link" is a positive 0.2 weight.
- Product head Nikita Bier, April 6, 2026: ["Links are not deboosted. We fixed that issue last year."](https://x.com/nikitabier/status/2040968250604102105) (confirmed via fxtwitter: 1.68M views).
- A [Free Press Journal](https://www.freepressjournal.in/tech/x-product-head-nikita-bier-confirms-link-penalty-removed-over-a-year-ago-tells-mark-zuckerberg-he-can-post-them-directly) article reports a July 2026 repeat. I did not verify that source's date.
- Real-world data differed in 2025 [F]: a search summary attributed to a Buffer analysis said link posts from non-Premium accounts had median engagement near zero after March 2025. I did not open the Buffer study, so treat it as unverified.
- **Verdict.** A link in the main post is fine per official statements. Evidence for a historical penalty was real; the current claim of removal is from X staff. A [SocialPilot Aug 2026 guide](https://www.socialpilot.co/blog/twitter-algorithm) still says to put links in a reply, with no source [F].

**Premium boost.**
- I found no Premium multiplier in the 2026 scoring code (grep for premium/verified/blue in `param.rs` and `scoring.rs`).
- The README lists "subscription status" only as a hydrated feature and has an `IneligibleSubscriptionFilter` for subscriber-only posts.
- The 2023 `ScoredTweetsParam.scala` has `CreatorInNetworkMultiplier` and `CreatorOutOfNetworkMultiplier` params with default 1.0. I cannot tie these to Premium.
- "4x in-network / 2x OON for Blue" is circulating folklore I could not verify [F].
- **First 30-60 minutes.** There is no early-velocity window in the code [F]. Signals come from each viewer's predicted action probabilities. See the practical inference below.
- **Best length/format, threads vs single posts.** The code has no length term and no thread logic [F]. Author diversity decay (above) means several separate posts from you in the same viewer batch compete with each other. That points to one strong post with the follow-up in replies rather than a many-post thread [J].
- **2023 repo.** [Heavy ranker README](https://github.com/twitter/the-algorithm-ml/blob/main/projects/home/recap/README.md), April 5, 2023 weights: like 0.5, retweet 1.0, reply 13.5, good profile click 12.0, video playback 50% 0.005, reply engaged by author 75.0, good click 11.0, good click v2 10.0, negative feedback -74.0, report -369.0. These are superseded.

### 1.2 What to do on X [J, derived from V]
1. **Design for sends.** Copy-link (+20) and DM-share (+5) outweigh reply (+5), repost (+1) and like (+0.66). Make the demo something a Mac user forwards to a friend ("watch it click through System Settings").
2. **Replies from mutuals count 20.** Tell people you follow back to reply to the launch post in the first hour. Replies must be real replies. Do not ask for likes.
3. **Link in the main post is fine** per Bier. Clicky's open-source tweet put the repo in the main post and got 645k views (section 5). If you want a hedge, put the link in the video and in a self-reply.
4. **Avoid negative-action bait.** Block/mute/not-interested/report weights are large and the target of a callout is the main source of "not interested". A competitor-callout framing raises those probabilities among followers of that competitor [J].
5. **Native video, 30-100s.** Clicky's launch video was 99.84s. The code gives no length reward except the 10s VQV minimum.
6. **One post, then work the replies.** Reply to every reply. In the 2023 code, reply-engaged-by-author was the largest positive (75). It's not in 2026 defaults, but the mutual boost keeps the reasoning (author replies create threads of recognizable people) [J].

---

## 2. LinkedIn feed (2025-2026)

**Official [V]:** [LinkedIn Engineering, "Engineering the next generation of LinkedIn's Feed", March 12, 2026](https://www.linkedin.com/blog/engineering/feed/engineering-the-next-generation-of-linkedins-feed). It says the feed uses "a new advanced ranking system, powered by LLMs and GPUs". It lists "your actions (long dwells, likes, comments, shares)" as inputs. It says nothing about link penalties, carousels or hashtags. An older official post, ["Understanding dwell time to improve LinkedIn feed ranking" (May 12, 2020)](https://www.linkedin.com/blog/engineering/feed/understanding-feed-dwell-time), covers dwell. I did not fetch the 2025 post ["Putting members first"](https://www.linkedin.com/blog/engineering/feed/putting-members-first-testing-and-measuring-how-content-appears-in-your-feed) or Tim Jurka's ["Updates to the LinkedIn feed"](https://www.linkedin.com/pulse/updates-linkedin-feed-focusing-authentic-relevant-tim-jurka-umwnc/).

**Everything below is [F]:** vendor and SEO blogs with conflicting numbers.
- **Dwell time** is the most-cited signal, consistent with the official post above ([SocialPilot](https://www.socialpilot.co/blog/linkedin-algorithm), [Teract](https://www.teract.ai/resources/linkedin-algorithm-2026)).
- **Comments** at "8 to 15 times" a like is an industry estimate, not confirmed ([search summary of Teract/Stackmatix](https://www.stackmatix.com/blog/linkedin-algorithm-how-it-works)).
- **Carousels/documents:** "2-3x dwell time" is repeated across blogs without a LinkedIn source ([Dataslayer](https://www.dataslayer.ai/blog/linkedin-algorithm-february-2026-whats-working-now)).
- **External links:** estimates range from 25% to 68% reach loss ([Hootsuite](https://blog.hootsuite.com/linkedin-algorithm/), [Zoomsphere](https://www.zoomsphere.com/blog/linkedin-algorithm-2026-why-generic-ai-content-kills-your-organic-reach)). One source says links aren't penalized when the post has standalone value. Blogs disagree on whether first-comment links still work.
- **First hour:** "30-60 minutes" is repeated everywhere, with no official source.
- **Automated comments** may be hidden from "Most relevant" (March 2026 claim, unverified).

**Practical read [J].** The post should deliver the value natively: a captioned video or short carousel of the demo, a founder-voice story, and the GitHub link in the first comment (cheap hedge). Do not rely on a single multiplier from the blogs.

---

## 3. Hacker News (Show HN)

### Official rules [V]
Read directly this session:
- [Show HN guidelines](https://news.ycombinator.com/showhn.html): it must be something people "can play with" or "run on their computers". "The project should be non-trivial. Don't post quickly-generated one-offs." "Please make it easy for users to try your thing out, ideally without barriers such as signups or emails." No landing pages. "Please don't ask friends to upvote or comment."
- [Site guidelines](https://news.ycombinator.com/newsguidelines.html): no titles that "stand out" (uppercase, exclamation points, "saying how great an article is"); use the original title unless misleading or linkbait; "Please don't put generated text in HN posts"; "Don't solicit upvotes, comments, or submissions"; "Please don't post insinuations about astroturfing, shilling, brigading".
- [FAQ](https://news.ycombinator.com/newsfaq.html): ranking is "points divided by a power of the time since a story was submitted". "Other factors affecting rank include user flags, anti-abuse software, software which demotes overheated discussions, account or site weighting, and moderator action." On vote requests: "We penalize or ban submissions, accounts, and sites that break this rule." Karma does not boost rank. Reposts: "Please don't delete and repost the same story."

### Flamewar and flagging
- dang has described the "overheated discussion" demotion in several threads: [stories removed from the front page](https://news.ycombinator.com/item?id=39230513), [flamewar detector thread](https://news.ycombinator.com/item?id=39231821), [thread on downranking](https://news.ycombinator.com/item?id=36765841). Takeaways from the snippets I read: the penalty is applied by software when comments grow fast relative to points; moderators review and sometimes turn it off; user flags above a threshold also downrank.
- The "40+ points with more comments than points" rule appears in a [community thread](https://news.ycombinator.com/item?id=42108312) and is not confirmed by dang [S].
- I could not find a primary dang quote saying friend-upvoted Show HNs get demoted. A [blog](https://awesome-directories.com/blog/hacker-news-front-page-guide/) attributes one to him [F]. The FAQ above is the official rule.

### Data on timing [S]
- **[Daniel King, 188,085 Show HN posts, Apr 23, 2026](https://danfking.github.io/blog/2026/04/23/show-hn-by-the-numbers/):**
  - The median Show HN scores 2. 50+ is top 6%. 250+ is top 1%.
  - Best slot for a 50+ outcome (2021 on): Monday 00:00 UTC (Sunday 7pm ET) at 10.8%. Worst: Thursday 06:00 UTC at 2.6%.
  - Highest mean scores cluster 12:00-15:00 UTC (7-10am ET).
  - Volume: about 28,000 Show HNs in 2025, about 200 per day.
  - Each HN point converts to about 1.4 GitHub stars within 48 hours. Half-life of a Show HN is 24 hours. Score-to-stars correlation r = 0.29. Comments don't predict stars.
- **[HN item 44569046, 23k posts, June 2025](https://news.ycombinator.com/item?id=44569046):** midnight-1AM posts got about 2x the comments. Weekends scored higher.
- **[Syften, 216,816 posts](https://syften.com/blog/best-time-to-post-on-hacker-news/):** I could only read the search summary (00:00-01:00 UTC best for replies). The page itself was script-heavy and I didn't extract it.
- **Conflict.** Older guidance says weekday US morning. The 2025-26 data points to Sunday evening ET or the start of the US workday, and it says effect size is modest.
- **Early velocity.** The "first 15-30 minutes decide it" claim is common in guides and I found no primary source [F].

### Title evidence from HN Algolia (queried this session)
Show HN titles that cleared 150+ points since 2025, with plain, specific names:
- ["WhatCable, a tiny menu bar app for inspecting USB-C cables"](https://news.ycombinator.com/item?id=47972511), 566 pts, 2026-05-01.
- ["boringBar – a taskbar-style dock replacement for macOS"](https://news.ycombinator.com/item?id=47742200), 520 pts.
- ["Ghost Pepper – Local hold-to-talk speech-to-text for macOS"](https://news.ycombinator.com/item?id=47666024), 467 pts.
- ["Files.md – Open-source alternative to Obsidian"](https://news.ycombinator.com/item?id=48179677), 730 pts.
- ["Open source alternative to Perplexity Comet"](https://news.ycombinator.com/item?id=44523409), 291 pts.
- ["Free alternative to Wispr Flow, Superwhisper, and Monologue"](https://news.ycombinator.com/item?id=47040375), 277 pts.
- ["OpenWork – An open-source alternative to Claude Cowork"](https://news.ycombinator.com/item?id=46612494), 231 pts.

Pattern: `Show HN: <Name> – <what it does, plain>`, with "open-source alternative to X" a common and accepted form. Top comments on Show HNs are often "how does this compare to X?" (see Ghost Pepper and Comet threads). The author should answer those with specifics.

I found no Show HN titled "I killed X". The Algolia "I killed" results were unrelated stories. HN's guidelines argue against standing-out titles and linkbait. My inference is that such a title would draw flags or snark [J].

### What to do in comments [V + J]
Guidelines: "Be kind. Don't be snarky." "Converse curiously; don't cross-examine." Post one first comment (what it is, why you built it, how it works, limits) and answer every top-level comment fast, factually and without defensiveness. Do not ask for votes anywhere.

### Clicky on HN [V]
No Show HN. A third party submitted ["Hi, This Is Clicky"](https://news.ycombinator.com/item?id=47699838) on 2026-04-09 and got 4 points. So the Clicky launch worked on X (and Product Hunt), not on HN. That leaves the Show HN lane open for Perry [J].

### Barrier for Perry [J, from repo AGENTS.md]
Perry needs macOS 27 and Apple Silicon. HN's "easy to try" rule means a plain download link without signup, plus a demo video. A GIF or no-install web view helps readers on older Macs.

---

## 4. Product Hunt (2026)

**Official [V]:**
- [Homepage ranking help article](https://help.producthunt.com/en/articles/484938-how-is-the-homepage-ranked) (Feb 21, 2025): "dynamically based on total points that come from the upvotes each launch earns". "One upvote does not always equal one point." Factors named: featured status, community engagement, authenticity of incoming votes. "Our team is unable to disclose all factors."
- [How Product Hunt works](https://www.producthunt.com/launch/how-product-hunt-works): the leaderboard changes through the day based on "upvotes, comments, time since submission, and other factors". Do not pay for hunts or traffic.
- [Preparing for launch](https://www.producthunt.com/launch/preparing-for-launch): "a rule of thumb is to schedule your launch for 12:01am PST." The first comment should "Ask for feedback (NOT upvotes)". Schedule up to one month ahead.
- [Before launch](https://www.producthunt.com/launch/before-launch): paying people to hunt goes against guidelines; "giveaways for upvotes" is inauthentic.
- [Featuring guidelines](https://help.producthunt.com/en/articles/9883485-product-hunt-featuring-guidelines) (March 10, 2026): criteria are Useful, Novel, High Craft, Creative. "Engagement Isn't Everything."
- [Randomized Leaderboard Day](https://www.producthunt.com/p/producthunt/introducing-randomized-leaderboard-day-on-product-hunt): a one-day experiment. The year is inferred from the page's age.

**Folklore [F]** ([LaunchList](https://getlaunchlist.com/blog/how-to-launch-on-product-hunt-2026), [Blazon](https://blazonagency.com/post/product-hunt-algorithm-2026-software-launch), [SEOmade](https://seomade.app/blog/is-product-hunt-worth-it-2026)): comment depth outweighs raw upvotes, established-account votes weigh more, steady vote pacing beats a spike, Tuesday-Thursday is best, #1 weekday needs 600-1,500 upvotes, about 10% of launches get featured. None is confirmed by Product Hunt.

**Top Mac/AI launches.** I could not extract rank or upvote data for 2026 launches. The daily leaderboard pages exist (for example [Oct 30, 2026](https://www.producthunt.com/leaderboard/daily/2026/10/30)) but the search gave no counts. Wispr Flow appears on [July 15, 2026](https://www.producthunt.com/leaderboard/daily/2026/7/15). Clicky: "#6 Product of the Day" per secondary sources ([DailyDropout](https://dailydropout.substack.com/p/heyclicky-give-your-cursor-infinite), [Neatprompts](https://www.neatprompts.com/p/heyclicky-15m-views-arguing-against-itself)) [S].

**Practical [J].** Launch at 12:01am PT on a weekday, separate from the Show HN day so the founder can staff both comment threads. Make the first comment the founder story plus a demo GIF. Ask for feedback, not upvotes. Perry fits "Useful" and "Novel".

---

## 5. Case studies

### Clicky / HeyClicky (Farza Majeed) [V unless marked]
Data pulled via fxtwitter JSON and the GitHub page.

**Launch tweet** ([x.com/FarzaTV/status/2041314633978659092](https://x.com/FarzaTV/status/2041314633978659092)), 2026-04-07 00:38 UTC:
> "I built this thing called Clicky. It's an AI teacher that lives as a buddy next to your cursor. It can see your screen, talk to you, and even point at stuff, kinda like having a real teacher next to you. I've been using it the past few days to learn Davinci Resolve, 10/10."

- Media: one mp4, 99.84s, 1660x1080.
- Counts when fetched: 3.00M views, 15,715 likes, 1,164 reposts, 583 quotes, 1,304 replies, **12,652 bookmarks**.
- Format: four short lines, no link in the post, first person, an understated "10/10", a real app (DaVinci Resolve) as the proof task, real screen recording [S for the video content, per Neatprompts].
- The same text is on [LinkedIn](https://www.linkedin.com/posts/farza-majeed-76685612a_i-built-this-thing-called-clicky-its-an-activity-7447137675658244096-Ac9B).

**Day 2** ([open-source tweet](https://x.com/FarzaTV/status/2041691382008705321)), 2026-04-08, about 25 hours later: "Hey, I'm open-sourcing Clicky. Go forth into the wild and build the future of education and the future of AI interfaces, my friends. I'm happy to have given a spark. Enjoy!" with the repo link and no media. 645,655 views, 5,895 likes.

**"New Clicky"** ([tweet](https://x.com/FarzaTV/status/2048203459976188261)), 2026-04-26: "Here's the new Clicky. It's the simplest interface in the world to talk to AI + spawn agents..." with a 3:43 4K video. 1.19M views, 6,138 likes.

**Repo** ([farzaa/clicky](https://github.com/farzaa/clicky)):
- MIT license, 7.9k stars and 1.6k forks when fetched (earlier snapshots: 6.3k and 7.3k).
- April 27 README note: existing code stays open, new work goes private.
- Needs a Cloudflare Worker holding Anthropic, AssemblyAI and ElevenLabs keys. Claude emits `[POINT:x,y:label:screenN]` tags to move the cursor.
- A community fork exists: [jasonkneen/openclicky](https://github.com/jasonkneen/openclicky).

**Secondary claims [S/F]** from [Neatprompts](https://www.neatprompts.com/p/heyclicky-15m-views-arguing-against-itself) (Sep 12, 2026): over 15M views across all posts on Instagram, X and LinkedIn; "see you tomorrow, link below" teasers; self-deprecating posts; a metrics-video post. I did not verify the teasers or the metrics post. [DailyDropout](https://dailydropout.substack.com/p/heyclicky-give-your-cursor-infinite): about 3M views the week of launch, YC Spring 2026, "didn't need a marketing budget; it needed one good tweet". Neatprompts mentions a Windows port in 18 hours and a Scoble endorsement, unverified.

**Patterns extracted [J]:**
- One plain-spoken first-person sentence plus one concrete proof (a hard app people recognize).
- A long-ish raw screen recording (about 100s) where the product does the thing, not a polished promo.
- No link in the first post. The follow-up (open-source, day 2) carried the link.
- Open-sourcing the next day gave a second news cycle. Bookmarks at 80% of likes suggest a "save this tool" reaction.
- Rough conversion: 7.9k stars against about 3.65M views on the two main posts is about 0.2% [J, my arithmetic].

### Other viral open-source Mac / AI items
- **Show HN macOS hits (2026)** listed in section 3. They share plain titles, a single clear function and a free/open angle.
- **Notch apps.** I did not find a viral notch AI screen-agent launch. The category is crowded with coding-agent monitors ([Vibe Island roundup](https://vibeisland.app/best-ai-agent-notch-apps/)); Boring Notch has about 10.9k stars per [GitHub topic page summary](https://github.com/topics/notch). No hook or timing data. [S]
- **Cluely (Apr 2025).** A controversy-driven launch video ("Cheat on Everything") produced attention and funding, and the founder later called the product "in a really raw state" at launch ([Wikipedia](https://en.wikipedia.org/wiki/Cluely), [Morning Brew](https://www.morningbrew.com/stories/2025/04/24/an-ai-app-for-cheating-just-dropped), [tl;dv review](https://tldv.io/blog/cluely-review/)). Outrage got reach. It also set the reputation for years [S].

### Reddit (not asked in detail, included for the launch plan)
r/macapps rules per unofficial mirrors (check the live sidebar): self-promotion limited to once per developer per 30 days; open-source/transparency path needs a 1-year-old repo or 100+ stars to post in the main feed, otherwise use the monthly megathread in the "PCP" format; disclose your relationship; 10 karma needed for self-promo comments ([June 2026 megathread mirror](https://rl.klein.ruhr/r/macapps/comments/1ttp8mu/megathread_the_app_pile_june_2026/os0edy7/?context=3)) [S].

---

## 6. Callout and "alternative" framing

**What the evidence supports:**
- "Open-source/free alternative to X" is a normal, accepted Show HN title form. Many such Show HNs reached 200-1000 points (list in section 3). The accepted ones name a real, specific function and let the product carry the claim.
- Controversy-first launches get reach but cost trust (Cluely, above) [S].
- Backlash cases (PearAI, Corgi) were about license and attribution and about "did you copy it?". Not the framing itself, but they show how a "clone" accusation plays out on HN and X: [YC/PearAI criticism](https://au.finance.yahoo.com/news/y-combinator-being-criticized-backed-001350972.html), [Corgi, TechCrunch Jun 26, 2026](https://techcrunch.com/2026/06/26/corgi-the-buzzy-y-combinator-backed-insurance-tech-startup-says-it-didnt-steal-an-open-source-product/) [S].
- I found no clean study of "I killed X" on X. HN's guidelines argue against it (no standing-out titles, no linkbait). On X, the ranking code's negative weights (-31 to -234) apply to the viewer's predicted block, mute, not-interested and report. A callout aimed at a beloved founder raises those probabilities among his followers [J].
- **Clicky specifically** is a bad target:
  - Farza's own story is the opposite of a villain: self-deprecating, open-sourced in a day, MIT license, and the README tells people to "make it yours, start a company out of it".
  - He is a YC founder with a large, loyal audience (3M+ views on one tweet).
  - Clicky itself is open source, so "open-source Clicky" is not a differentiator. Perry's real differences are in the repo description: it clicks for you ("Do it for me"), needs no account, runs on the user's existing ChatGPT, Claude Code plan, API key or local models, and does not need the Cloudflare Worker and three vendor keys that Clicky's repo asks for.

**Recommendation [J]:**
1. Don't name Clicky in the headline of any post. Don't use "I killed X" anywhere.
2. Lead with what Perry does, show it on a recognizable hard app. Credit the idea: "Clicky showed that an AI that points is the right interface. Perry also clicks." Credit lands as classy and defuses the comparison before someone else makes it.
3. Put the honest comparison in the README and in the HN first comment, as a table of facts: license, setup, plans supported, what "Do it for me" does. Answer "how is this different from Clicky?" calmly when it comes.
4. If Farza engages, don't pile on. A quote-post from him is worth more than any callout.
5. "Free / no account / your own plan" is the safe version of the "X but free" hook, because it states a property of Perry, not an attack.

---

## Launch plan implied by the evidence [J]
- **Day 0 (X + LinkedIn):** one 40-100s unedited screen recording of Perry on a hard, recognizable app. Plain first-person text. No competitor name. Repo link in a self-reply and in the video end card. Ask mutuals for real replies.
- **Day 1 (Show HN):** `Show HN: Perry – <plain what it does>`. A first comment that explains how and why, limits and the licensing. Downloadable without signup. Pick Sunday about 7pm ET or a weekday 7-10am ET. Do not ask for votes.
- **Day 2-3 (X follow-up):** "Perry is on HN / here's how it works" with a fresh angle and the link in the main post.
- **Separate weekday (Product Hunt):** 12:01am PT, founder story as the first comment, ask for feedback.
- **Reddit:** use the megathread format unless the account and repo qualify.

---

## What I could not verify
- Production values for the author-diversity decay/floor and the OON discount in 2026 (test fixtures and 2023 default only).
- Any Premium multiplier in the 2026 code (none found by grep; the 2023 creator multiplier meaning is unclear).
- LinkedIn link, carousel and hashtag effects (only third-party claims; Tim Jurka's post and the Nov 2025 engineering post were not read).
- Product Hunt 2026 rank/vote counts and Clicky's exact PH position (secondary only).
- Syften's full 216,816-post study (search summary only).
- A primary dang quote on demoting friend-upvoted Show HNs, and dang's stance on "killed"-style titles.
- The content of Clicky's launch video beyond metadata (taken from Neatprompts), the teaser/metrics tweets, and the Windows port claims.
- Any viral open-source Mac notch/screen-agent launch with hook text and numbers (none found).
