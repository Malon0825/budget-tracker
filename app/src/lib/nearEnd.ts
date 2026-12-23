// Long lists build a screenful at first and the rest as the thumb gets close to the end:
// building hundreds of rows at once freezes the page's entrance.
import type { Attachment } from 'svelte/attachments';

/** Attach to an empty element after the list, inside {#key} on the count, so it asks again. */
export const nearEnd = (more: () => void): Attachment<HTMLElement> => (node) => {
  const seen = new IntersectionObserver((e) => { if (e.some((x) => x.isIntersecting)) more(); }, {
    root: node.closest('.scroll'),
    rootMargin: '0px 0px 1200px 0px',
  });
  seen.observe(node);
  return () => seen.disconnect();
};
