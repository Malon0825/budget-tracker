<script lang="ts">
  // App lock (PLAN §9 Users row): biometric with the device PIN as fallback.
  // Shown at launch and after the app was in the background for a while.
  import { onMount } from 'svelte';
  import { unlock } from '../ipc';
  import appIcon from '../../assets/app-icon.webp';

  interface Props {
    onunlocked: () => void;
  }
  let { onunlocked }: Props = $props();

  let busy = $state(false);
  let message = $state('');

  async function tryUnlock() {
    if (busy) return;
    busy = true;
    message = '';
    try {
      const r = await unlock();
      if (r.ok) {
        (document.activeElement as HTMLElement | null)?.blur();
        onunlocked();
      } else message = 'Not unlocked. Tap Unlock to try again.';
    } catch {
      message = 'Unlock is unavailable right now.';
    } finally {
      busy = false;
    }
  }

  // Prompt once on show (onMount, so it doesn't re-run when `busy` changes).
  onMount(() => {
    void tryUnlock();
  });
</script>

<div class="lock" role="dialog" aria-modal="true" aria-label="Budget is locked">
  <img class="mark" src={appIcon} alt="" width="96" height="96" />
  <h1>Budget is locked</h1>
  <p class="sub">Your data stays encrypted on this phone.</p>
  {#if message}<p class="msg" role="status">{message}</p>{/if}
  <button class="press unlock" onclick={tryUnlock} disabled={busy}>
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><rect x="5" y="11" width="14" height="10" rx="2"></rect><path d="M8 11V8a4 4 0 0 1 8 0v3"></path></svg>
    Unlock
  </button>
</div>

<style>
  .lock {
    position: absolute;
    inset: 0;
    z-index: 50;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    padding: calc(var(--sat) + 24px) 32px calc(var(--sab) + 32px);
    background: radial-gradient(60% 40% at 50% 35%, rgba(109, 76, 255, 0.22), transparent 70%), var(--bg);
    text-align: center;
  }
  .mark { width: 96px; height: 96px; margin-bottom: 14px; filter: drop-shadow(0 12px 28px rgba(255, 106, 43, 0.28)); }
  h1 { margin: 0; font-size: 24px; font-weight: 800; letter-spacing: -0.03em; }
  .sub { margin: 0; font-size: 14px; color: var(--ink-2); }
  .msg { margin: 6px 0 0; font-size: 13px; color: var(--ink-2); }
  .unlock {
    margin-top: 22px; height: 52px; padding: 0 26px; border: 0; border-radius: 999px;
    display: flex; align-items: center; gap: 8px; font-size: 15px; font-weight: 800;
    background: var(--action); color: #fff; cursor: pointer;
    box-shadow: 0 10px 24px rgba(255, 106, 43, 0.45);
  }
  .unlock:disabled { opacity: 0.6; }
</style>
