const updated = '2026-12-24';
export const guides = [
  {
    path: 'compare',
    trail: 'Compare',
    title: 'Perry vs Skydive, HeyClicky and Freefall | Perry',
    heading: 'Which Mac assistant fits your setup?',
    description:
      'Compare Perry, OpenAI Skydive, HeyClicky and Freefall by Mac compatibility, AI plans, local models and price.',
    updated,
  },
  {
    path: 'skydive-alternative',
    trail: 'Skydive alternative',
    under: 'compare',
    title: 'Free OpenAI Skydive alternative for Mac | Perry',
    heading: 'A free alternative to OpenAI Skydive',
    description:
      'Perry vs OpenAI Skydive on price, macOS version, countries, models and privacy, and when Skydive is the better choice.',
    updated,
  },
  {
    path: 'heyclicky-alternative',
    trail: 'HeyClicky alternative',
    under: 'compare',
    title: 'Free, open-source HeyClicky alternative | Perry',
    heading: 'An open-source alternative to HeyClicky',
    description:
      'Perry vs HeyClicky for Mac. Both point at what to click. Compare price, limits, models, privacy and supported computers.',
    updated,
  },
  {
    path: 'freefall-alternative',
    trail: 'Freefall alternative',
    under: 'compare',
    title: 'Freefall alternative for Mac with Claude or Google | Perry',
    heading: 'Perry or Freefall?',
    description:
      'Two free, open-source apps that control a Mac by voice. Compare installation, AI plans, guidance, privacy and platforms.',
    updated,
  },
  {
    path: 'setup',
    trail: 'Setup',
    title: 'How to control your Mac by voice with AI | Perry',
    heading: 'Control your Mac by voice',
    description:
      'Install Perry, connect Claude, ChatGPT, Google, Copilot, an API key or Ollama, and give your first command. Free, macOS 14+.',
    updated,
  },
  {
    path: 'uses',
    trail: 'Uses',
    title: 'What Perry can do on your Mac, and what it can’t | Perry',
    heading: 'When to use Perry',
    description:
      'Learn an app by being shown where to click, hand over a task, or save a routine. Plus the jobs another tool does better.',
    updated,
  },
  {
    path: 'privacy',
    trail: 'Privacy',
    title: 'What Perry can see on your Mac and where it goes | Perry',
    heading: 'What Perry sees',
    description:
      'What Perry reads, what leaves your Mac, which windows it stays out of, and how to keep everything on your own computer.',
    updated,
  },
];
export const guide = (path) => guides.find((entry) => entry.path === path);
