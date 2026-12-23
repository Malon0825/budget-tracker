// Edge to edge (PLAN §6C). The Android shell (MainActivity.kt) exposes the system-bar
// insets as `window.AndroidInsets.get()` and pushes changes as an `insets` event.
// We copy them into --safe-area-inset-* so CSS can use them before env() (WebView < 140 bug).

export interface Insets {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

declare global {
  interface Window {
    AndroidInsets?: { get(): string };
  }
  interface WindowEventMap {
    insets: CustomEvent<Insets>;
  }
}

export function applyInsets(i: Insets): void {
  const s = document.documentElement.style;
  s.setProperty('--safe-area-inset-top', `${i.top}px`);
  s.setProperty('--safe-area-inset-right', `${i.right}px`);
  s.setProperty('--safe-area-inset-bottom', `${i.bottom}px`);
  s.setProperty('--safe-area-inset-left', `${i.left}px`);
}

function pull(): void {
  const bridge = window.AndroidInsets;
  if (!bridge) return;
  try {
    applyInsets(JSON.parse(bridge.get()) as Insets);
  } catch {
    // Malformed or not ready yet: the push event fills it in.
  }
}

/**
 * The keyboard. The shell ends the WebView above it (MainActivity.kt), so the page gets shorter; in
 * a plain browser only the visual viewport may shrink. Either way the bars give their room away.
 */
let full = { w: 0, h: 0 };
function checkKeyboard(): void {
  const w = window.innerWidth, h = window.innerHeight, vv = window.visualViewport;
  if (w !== full.w || h > full.h) full = { w, h };
  const el = document.activeElement as HTMLInputElement | null;
  const typing = !!el && (el.tagName === 'TEXTAREA' || el.isContentEditable || (el.tagName === 'INPUT' && el.type !== 'checkbox'));
  const shrunk = full.h - h;
  const covered = vv && Math.abs(vv.scale - 1) < 0.01 ? h - vv.height : 0;
  const hidden = typing ? Math.max(0, Math.round(covered)) : 0;
  const up = (typing && shrunk > 140) || hidden > 140;
  const root = document.documentElement;
  const over = up ? `${hidden}px` : '0px';
  if (root.classList.contains('kb') === up && root.style.getPropertyValue('--kbh') === over) return;
  root.style.setProperty('--kbh', over);
  root.classList.toggle('kb', up);
  if (up && typing) requestAnimationFrame(() => el.scrollIntoView({ block: 'nearest' }));
}

function watchKeyboard(): void {
  full = { w: window.innerWidth, h: window.innerHeight };
  window.addEventListener('resize', checkKeyboard);
  window.visualViewport?.addEventListener('resize', checkKeyboard);
  // Moving to another field while the keyboard stays: bring that one into view too.
  document.addEventListener('focusin', (e) => {
    checkKeyboard();
    if (document.documentElement.classList.contains('kb')) requestAnimationFrame(() => (e.target as HTMLElement).scrollIntoView?.({ block: 'nearest' }));
  });
}

export function startInsets(): void {
  watchKeyboard();
  window.addEventListener('insets', (e) => applyInsets(e.detail));
  pull();
  // The first layout pass can finish after the page script runs; pull once more after load.
  window.addEventListener('load', pull, { once: true });
}
