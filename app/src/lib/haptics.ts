// Haptics (PLAN §6B.3). The phone answers when something happened, never because the screen was
// touched: opening, closing, switching tabs, filtering and picking a chip are silent. Call it
// where the result is known (after the save, in the catch), not where the finger lands.
// The patterns themselves are in Haptics.kt.

/**
 * key: a digit went in on the keypad · on, off: a switch changed something ·
 * arm: "tap again" is waiting · success: saved · remove: deleted, undone or hidden ·
 * ready: a long wait ended · warning: this spend takes today over · error: it didn't go
 * through · celebrate: a level reached or a debt closed.
 */
export type Feel = 'key' | 'on' | 'off' | 'arm' | 'success' | 'remove' | 'ready' | 'warning' | 'error' | 'celebrate';

/** Fire and forget; does nothing outside the Android app. */
export function haptic(feel: Feel): void {
  (window as unknown as { AndroidHaptics?: { play(feel: Feel): void } }).AndroidHaptics?.play(feel);
}
