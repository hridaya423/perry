<span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>

<style>
  .dots { display: inline-flex; gap: 4px; }
  i {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--accent);
    opacity: 0.35;
    animation: dot 0.833s linear infinite;
  }
  i:nth-child(2) { animation-delay: 0.146s; }
  i:nth-child(3) { animation-delay: 0.292s; }
  @keyframes dot {
    0% { opacity: 0.35; }
    25% { opacity: 1; }
    50% { opacity: 0.35; }
    100% { opacity: 0.35; }
  }
  @media (prefers-reduced-motion: reduce) {
    i { animation: none; opacity: 0.9; }
  }
</style>
