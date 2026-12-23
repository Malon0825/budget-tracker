// Views fetched just before a screen opens, so it mounts complete and the transition moves a
// finished page. Without this the page slides in empty and its cards pop in afterwards.
import { todayView, quickAddView, transactionsView, inboxView, captureStatus, goalsView, settingsView, motoView, diagView, backupStatus, reportsView, annualView, payoffView, homeView, insightsView, loansView, cardsView } from './ipc';

// A value waits only for the mount right behind it; anything older is fetched again.
const FRESH_MS = 1500;
const ready = new Map<string, { at: number; value: unknown }>();
const flying = new Map<string, Promise<unknown>>();

function prepare(key: string, get: () => Promise<unknown>): Promise<void> {
  const p = get();
  flying.set(key, p);
  return p
    .then((value) => { ready.set(key, { at: performance.now(), value }); })
    .catch(() => {}) // the screen asks again itself and shows the error
    .finally(() => { if (flying.get(key) === p) flying.delete(key); });
}

/** The prepared view, once, or null when the screen has to load it itself. */
export function take<T>(key: string): T | null {
  const hit = ready.get(key);
  ready.delete(key);
  return hit && performance.now() - hit.at < FRESH_MS ? (hit.value as T) : null;
}

/** Load a view, joining a fetch that is still on its way. */
export function load<T>(key: string, get: () => Promise<T>): Promise<T> {
  return (flying.get(key) as Promise<T> | undefined) ?? get();
}

const quick = () => prepare('quick', quickAddView);
const VIEWS = {
  home: () => [prepare('home', homeView)],
  insights: () => [prepare('insights', () => insightsView('month'))],
  loans: () => [prepare('loans', loansView), prepare('payoff', () => payoffView('2000'))],
  cards: () => [prepare('cards', cardsView)],
  assistant: () => [],
  today: () => [prepare('today', () => todayView(null)), quick()],
  transactions: () => [prepare('transactions', () => transactionsView(null, null, null)), quick()],
  inbox: () => [prepare('inbox', inboxView), prepare('capture', captureStatus), quick()],
  goals: () => [prepare('goals', goalsView)],
  settings: () => [prepare('settings', settingsView), prepare('moto', motoView)],
  diagnostics: () => [prepare('diagnostics', () => diagView({ limit: 300 }))],
  files: () => [prepare('backup', backupStatus)],
  reports: () => [prepare('reports', reportsView), prepare('annual', () => annualView(null)), prepare('payoff1000', () => payoffView('1,000'))],
  quickadd: () => [quick()],
  none: () => [],
} satisfies Record<string, () => Promise<void>[]>;

export type Warm = keyof typeof VIEWS;

/** Fetch what a screen shows first. Resolves true when it all arrived within `ms`. */
export function warm(screen: Warm, ms = 250): Promise<boolean> {
  const all = Promise.all(VIEWS[screen]()).then(() => true);
  return Promise.race([all, new Promise<boolean>((r) => setTimeout(() => r(false), ms))]);
}
