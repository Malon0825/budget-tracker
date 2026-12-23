// Colour tokens for the status language (PLAN §6A.1). Display only: the status itself
// is decided in Rust and arrives with its icon and word.
import type { StatusKey } from './ipc';

export const STATUS_COLOR: Record<StatusKey, string> = {
  win: '#C8F27D',
  ok: '#34D399',
  watch: '#FFC046',
  over: '#FF5C5C',
  act: '#FF3B3B',
  set: '#7AA2FF',
  learn: 'rgba(244,244,246,.35)',
};

export const STATUS_INK: Record<StatusKey, string> = {
  win: '#1B2608',
  ok: '#05271B',
  watch: '#2E1F00',
  over: '#2E0505',
  act: '#2E0505',
  set: '#0A1430',
  learn: '#F4F4F6',
};

/** Hero gradient per status (design/Main.dc.html). */
export const HERO_BG: Record<StatusKey, [string, string]> = {
  ok: ['linear-gradient(140deg,#0A7F58 0%,#0B6476 55%,#22408F 100%)', 'rgba(11,127,88,.35)'],
  win: ['linear-gradient(140deg,#0A7F58 0%,#0B6476 55%,#22408F 100%)', 'rgba(11,127,88,.35)'],
  watch: ['linear-gradient(140deg,#9A5800 0%,#7A3C08 55%,#3A1F10 100%)', 'rgba(154,88,0,.38)'],
  over: ['linear-gradient(140deg,#B8303A 0%,#8A1E3A 55%,#3B1230 100%)', 'rgba(184,48,58,.4)'],
  act: ['linear-gradient(140deg,#B8303A 0%,#8A1E3A 55%,#3B1230 100%)', 'rgba(184,48,58,.4)'],
  set: ['linear-gradient(140deg,#2A3C7A 0%,#22408F 55%,#1B2550 100%)', 'rgba(34,64,143,.35)'],
  learn: ['linear-gradient(140deg,#2a2a33 0%,#1d1d25 55%,#22224a 100%)', 'rgba(0,0,0,.35)'],
};

/** Basis points → CSS percentage. */
export const pct = (bp: number): string => `${(bp / 100).toFixed(1)}%`;
