// The conversation, shared by the typed chat and live voice (PLAN §9A.5: one assistant, two
// ways to talk to it). Lives only in memory; Rust logs each turn.
import { logDraft, type DraftItem, type AskReply } from './ipc';
import { haptic } from './haptics';

export type Msg = {
  from: 'me' | 'coach';
  text: string;
  draft?: string | null;
  items?: DraftItem[];
  /** The draft was saved, or turned down. */
  done?: 'logged' | 'dropped';
};

export const chat = $state<{ msgs: Msg[] }>({ msgs: [] });

export function said(text: string) {
  chat.msgs.push({ from: 'me', text });
}

/** Adds a reply, and settles the draft it answered. */
export function replied(r: AskReply) {
  if (r.answered) {
    const m = [...chat.msgs].reverse().find((x) => x.draft === r.answered && !x.done);
    if (m) m.done = r.logged ? 'logged' : 'dropped';
    if (r.logged) haptic('success');
  }
  chat.msgs.push({ from: 'coach', text: r.text, draft: r.draft, items: r.items });
}

/** Log tapped under a draft. */
export async function logTapped(m: Msg): Promise<boolean> {
  if (!m.draft || m.done) return false;
  try {
    const n = await logDraft(m.draft);
    m.done = 'logged';
    haptic('success');
    chat.msgs.push({ from: 'coach', text: n > 1 ? 'Logged all of them. Home is up to date.' : 'Logged. Home is up to date.' });
    return true;
  } catch (e) {
    haptic('error');
    chat.msgs.push({ from: 'coach', text: `Couldn't log that: ${String(e)}` });
    return false;
  }
}
