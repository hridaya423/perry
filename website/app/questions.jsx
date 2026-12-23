'use client';
import { useRef } from 'react';

export default function Questions({ faq }) {
  const panel = useRef(null);
  return (
    <>
      <button
        type="button"
        className="faq-link"
        onClick={() => panel.current.showModal()}
        aria-haspopup="dialog"
      >
        FAQ
      </button>
      <dialog
        aria-labelledby="faq-title"
        ref={panel}
        onClick={(e) => {
          if (e.target === panel.current) {
            const rect = panel.current.getBoundingClientRect();
            if (
              e.clientX < rect.left ||
              e.clientX > rect.right ||
              e.clientY < rect.top ||
              e.clientY > rect.bottom
            )
              panel.current.close();
          }
        }}
      >
        <form method="dialog">
          <h2 id="faq-title">FAQ</h2>
          <button aria-label="Close FAQ">×</button>
        </form>
        {faq.map(({ q, a }) => (
          <div className="faq__item" key={q}>
            <h3>{q}</h3>
            <p>{a}</p>
          </div>
        ))}
      </dialog>
    </>
  );
}
