// Navigation motion (PLAN §6B.2, §6B.5). Every move animates whole, finished pages with
// transform and opacity only, so the compositor runs it even while the main thread is busy.
// No View Transitions: they freeze the page for a full-screen snapshot, animate the size of the
// morphing box (layout on every frame) and repaint live content inside the snapshot.
import { tick } from 'svelte';
import { warm, type Warm } from './warm';

const EMPH = 'cubic-bezier(.2,0,0,1)';
const E_OUT = 'cubic-bezier(.3,0,.8,.15)';

export const reducedMotion = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;

const canAnimate = () => !reducedMotion() && document.visibilityState === 'visible';

// The element the finger last pressed: the card a container transform grows from.
let pressed: HTMLElement | null = null;
if (typeof window !== 'undefined') {
  window.addEventListener('pointerdown', (e) => {
    pressed = (e.target as HTMLElement | null)?.closest('button, [role="button"], a') as HTMLElement | null;
  }, { capture: true, passive: true });
}

/** Pages under the shell, bottom to top. One on its way out no longer counts. */
function pages(): HTMLElement[] {
  return [...document.querySelectorAll<HTMLElement>('.app > main:not([data-leaving]), .app > .page-sheet:not([data-leaving])')];
}

function topLayer(): HTMLElement | null {
  const p = pages().at(-1);
  return p && !p.classList.contains('page-tab') ? p : null;
}

const settled = (a: (Animation | undefined)[]) => Promise.all(a.map((x) => x?.finished.catch(() => {})));

// Taps on the dock can come faster than a page change: only the last one lands.
let turn = 0;

/** Tab ↔ tab: fade through. The old page fades while the new one's data loads; its cards then rise. */
export async function fadeThrough(screen: Warm, update: () => void) {
  const mine = ++turn;
  const out = pages().at(-1);
  const data = warm(screen);
  let fade: Animation | undefined;
  if (out && canAnimate()) {
    out.style.pointerEvents = 'none';
    fade = out.animate({ opacity: 0 }, { duration: 90, easing: E_OUT, fill: 'forwards' });
  }
  await Promise.all([data, settled([fade])]);
  if (mine !== turn) return;
  update();
  await tick();
  // Still here when only the layers above it changed.
  if (out?.isConnected) out.style.pointerEvents = '';
  fade?.cancel();
}

/** Peer screens (Loans ↔ Cards): shared axis X, sliding 30 px in the direction of the switch. */
export async function sharedAxis(forward: boolean, screen: Warm, update: () => void) {
  const mine = ++turn;
  const page = pages().at(-1);
  const data = warm(screen);
  // Everything under the header, which holds the switch and stays put.
  const body = () => [...(page?.querySelectorAll<HTMLElement>('.scroll > :not(header)') ?? [])];
  const d = forward ? 30 : -30;
  const out = canAnimate() ? body().map((e) => e.animate({ opacity: 0, transform: `translateX(${-d}px)` }, { duration: 90, easing: E_OUT, fill: 'forwards' })) : [];
  await Promise.all([data, settled(out)]);
  if (mine !== turn) return;
  page?.classList.add('still');
  update();
  await tick();
  out.forEach((a) => a.cancel());
  if (canAnimate()) body().forEach((e) => e.animate([{ opacity: 0, transform: `translateX(${d}px)` }, {}], { duration: 300, easing: EMPH }));
}

// Where each open page grew from, so it can shrink back there.
const origin = new WeakMap<HTMLElement, string>();
let opening = false;

/** Card → its detail: the pressed card grows into the new page, whose content cross-fades in. */
export async function containerOpen(screen: Warm, update: () => void) {
  if (opening) return;
  opening = true;
  const from = pressed?.isConnected ? pressed : null;
  try {
    const complete = await warm(screen);
    const r = from?.getBoundingClientRect();
    const paint = from && getComputedStyle(from);
    update();
    await tick();
    const page = topLayer();
    if (!page || !canAnimate()) return;
    // The page moves as one piece; its cards don't make a second entrance.
    if (complete) page.classList.add('still');
    page.style.transformOrigin = r ? `${r.x + r.width / 2}px ${r.y + r.height / 2}px` : '50% 50%';
    origin.set(page, page.style.transformOrigin);
    page.animate([{ opacity: 0, transform: 'scale(.9)' }, { opacity: 1, offset: 0.45 }, {}], { duration: 420, easing: EMPH });
    if (r && paint) {
      // The card itself: a plain box in its colour, growing under the arriving page.
      const W = window.innerWidth, H = window.innerHeight;
      const box = document.createElement('div');
      box.className = 'grow-box';
      const solid = paint.backgroundColor.startsWith('rgb(');
      box.style.cssText = `z-index:${getComputedStyle(page).zIndex};background:${solid ? paint.backgroundColor : '#17171D'};border-radius:${paint.borderRadius.includes('%') ? '29px' : paint.borderRadius}`;
      page.before(box);
      const grow = box.animate(
        [{ transform: `translate(${r.x}px,${r.y}px) scale(${r.width / W},${r.height / H})`, opacity: 1 }, { opacity: 1, offset: 0.3 }, { transform: 'none', opacity: 0 }],
        { duration: 420, easing: EMPH, fill: 'forwards' },
      );
      settled([grow]).then(() => box.remove());
    }
  } finally {
    opening = false;
  }
}

/** Back: the page shrinks toward the card it came from. The page behind answers at once. */
export async function containerClose(update: () => void) {
  const page = topLayer();
  if (!page || !canAnimate()) return update();
  uncover();
  page.dataset.leaving = '';
  page.style.pointerEvents = 'none';
  page.style.transformOrigin = origin.get(page) ?? '50% 50%';
  await settled([page.animate({ opacity: 0, transform: 'scale(.88)' }, { duration: 200, easing: E_OUT, fill: 'forwards' })]);
  update();
}

// Pages fully hidden by the one on top don't draw, so their idle loops cost nothing.
let coverTimer = 0;

function cover() {
  const p = pages();
  p.forEach((e, i) => e.classList.toggle('covered', i < p.length - 1));
}

/** Show the page right behind the top one again, before the top one moves away. */
function uncover() {
  clearTimeout(coverTimer);
  pages().at(-2)?.classList.remove('covered');
}

/** Follow the pages as they come and go; hide the covered ones once an entrance is over. */
export function watchPages(app: HTMLElement): () => void {
  const later = () => {
    clearTimeout(coverTimer);
    pages().at(-1)?.classList.remove('covered');
    coverTimer = window.setTimeout(cover, 700);
  };
  const seen = new MutationObserver(later);
  seen.observe(app, { childList: true });
  later();
  return () => { seen.disconnect(); clearTimeout(coverTimer); };
}

/** Idle loops pause while the app is in the background (§6B.4 rule 5). */
export function pauseWhenHidden(): () => void {
  const set = () => document.documentElement.classList.toggle('paused', document.visibilityState !== 'visible');
  document.addEventListener('visibilitychange', set);
  set();
  return () => document.removeEventListener('visibilitychange', set);
}

type BackPhase = { phase: 'start' | 'progress' | 'cancel' | 'commit'; progress: number };
type BackBridge = { setEnabled(on: boolean): void };

/** Tells Android whether back stays inside the app (a screen, sheet or tab to leave). */
export function setBackEnabled(on: boolean) {
  (window as unknown as { AndroidBack?: BackBridge }).AndroidBack?.setEnabled(on);
}

/**
 * Predictive back (§6B.2): while the thumb drags, the top page shrinks toward 90% with
 * rounded corners; releasing runs `commit`, cancelling springs it back. `movable` is false
 * while something other than the top page would close.
 */
export function predictiveBack(movable: () => boolean, commit: () => void): () => void {
  let held: HTMLElement | null = null;
  const onEvent = (e: Event) => {
    const { phase, progress } = (e as CustomEvent<BackPhase>).detail;
    const reduce = reducedMotion();
    if (phase === 'start' || phase === 'progress') {
      if (!held) {
        held = reduce || !movable() ? null : topLayer();
        if (!held) return;
        uncover();
        // Set once: the corners are the same all the way, so each step only moves the layer.
        held.style.transition = 'none';
        held.style.transformOrigin = '50% 60%';
        held.style.borderRadius = '28px';
        held.style.overflow = 'hidden';
      }
      held.style.transform = `scale(${1 - 0.1 * Math.min(Math.max(progress, 0), 1)})`;
      return;
    }
    const page = held ?? (reduce || !movable() ? null : topLayer());
    held = null;
    if (phase === 'cancel') {
      if (!page) return;
      page.style.transition = 'transform .45s var(--spring)';
      page.style.transform = '';
      setTimeout(() => {
        if (held === page) return; // already being dragged again
        page.style.transition = page.style.borderRadius = page.style.overflow = '';
        cover();
      }, 460);
    } else if (page) {
      // Finish the shrink while it fades, then close.
      uncover();
      page.dataset.leaving = '';
      page.style.pointerEvents = 'none';
      page.style.transition = 'transform .16s var(--e-out), opacity .16s var(--e-out)';
      page.style.transform = 'scale(.86)';
      page.style.opacity = '0';
      setTimeout(async () => {
        commit();
        await tick();
        // Something else closed instead: the page must not stay invisible.
        if (page.isConnected) {
          delete page.dataset.leaving;
          page.style.cssText = '';
        }
      }, 150);
    } else {
      commit();
    }
  };
  window.addEventListener('predictiveback', onEvent);
  return () => window.removeEventListener('predictiveback', onEvent);
}
