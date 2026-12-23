// Diagnostics log, frontend side (PLAN §9C): console errors, unhandled errors and rejections,
// and failed commands go to Rust through one IPC command. Never throws, never loops.
import { invoke } from '@tauri-apps/api/core';

const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export interface DiagEvent {
  feature: string;
  stage: string;
  status: string;
  message?: string;
  errorKind?: string;
  backtrace?: string;
  durationMs?: number;
  data?: unknown;
  text?: unknown;
}

// At most 30 forwarded errors a minute, so an error in a render loop can't flood the log.
let windowStart = 0;
let sent = 0;

export function logEvent(event: DiagEvent): void {
  if (!inTauri) return;
  const now = Date.now();
  if (now - windowStart > 60_000) {
    windowStart = now;
    sent = 0;
  }
  if (event.status !== 'ok' && ++sent > 30) return;
  try {
    invoke('diag_log', { event }).catch(() => {});
  } catch {
    // ignore
  }
}

function describe(e: unknown): { message: string; kind: string; stack?: string } {
  if (e instanceof Error) return { message: e.message, kind: e.name, stack: e.stack };
  if (typeof e === 'string') return { message: e, kind: 'string' };
  try {
    return { message: JSON.stringify(e), kind: typeof e };
  } catch {
    return { message: String(e), kind: typeof e };
  }
}

/** A command that failed, logged under the feature it belongs to. */
export function logCommandError(cmd: string, e: unknown): void {
  if (cmd.startsWith('diag_')) return;
  const d = describe(e);
  logEvent({ feature: featureOf(cmd), stage: `invoke:${cmd}`, status: 'error', errorKind: 'command', message: d.message });
}

function featureOf(cmd: string): string {
  if (cmd === 'ask') return 'chat';
  if (cmd === 'coach_why') return 'coach';
  if (cmd.includes('capture') || cmd === 'undo_auto') return 'capture';
  if (cmd.includes('model') || cmd === 'pause_download') return 'model_download';
  if (cmd === 'parse_quick_text') return 'typed_parse';
  if (['add_expense', 'add_transfer', 'add_side_income', 'preview_spend', 'quick_add_view'].includes(cmd)) return 'quick_add';
  if (cmd.includes('reminder') || cmd === 'allow_notifications') return 'reminders';
  if (cmd === 'unlock' || cmd === 'lock_status') return 'app_lock';
  return 'ui';
}

let installed = false;

export function installErrorForwarding(): void {
  if (installed || !inTauri) return;
  installed = true;
  window.addEventListener('error', (ev) => {
    const d = describe(ev.error ?? ev.message);
    logEvent({ feature: 'ui', stage: 'window.onerror', status: 'error', errorKind: d.kind, message: `${d.message} (${ev.filename}:${ev.lineno}:${ev.colno})`, backtrace: d.stack });
  });
  window.addEventListener('unhandledrejection', (ev) => {
    const d = describe(ev.reason);
    logEvent({ feature: 'ui', stage: 'unhandledrejection', status: 'error', errorKind: d.kind, message: d.message, backtrace: d.stack });
  });
  const original = console.error.bind(console);
  console.error = (...args: unknown[]) => {
    original(...args);
    const first = args.find((a) => a instanceof Error) ?? args[0];
    const d = describe(first);
    logEvent({ feature: 'ui', stage: 'console.error', status: 'error', errorKind: d.kind, message: args.map((a) => (a instanceof Error ? a.message : typeof a === 'string' ? a : describe(a).message)).join(' ').slice(0, 2000), backtrace: d.stack });
  };
}
