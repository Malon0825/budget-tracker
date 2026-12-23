<script lang="ts">
  // Live voice settings (PLAN §9A.5): the Deepgram key (write-only: stored encrypted on the
  // phone, never shown again), this month's use and the monthly limit.
  import { onMount } from 'svelte';
  import { voiceStatus, voiceSetKey, voiceClearKey, voiceSetCap, type VoiceStatus } from '../ipc';
  import { haptic, type Feel } from '../haptics';

  let v = $state<VoiceStatus | null>(null);
  let key = $state('');
  let cap = $state('');
  let editing = $state(false);
  let armed = $state(false);
  let error = $state('');

  async function load() {
    try { v = await voiceStatus(); cap = v.usage.capInput; } catch (e) { error = String(e); }
  }
  async function run(f: () => Promise<void>, feel: Feel = 'success') {
    error = '';
    try { await f(); haptic(feel); } catch (e) { error = String(e); haptic('error'); }
    await load();
  }
  onMount(() => { load(); });
</script>

<h2 class="lbl">Live voice</h2>
<section class="glass card">
  <div class="muted s">Talking uses Deepgram for speech, on your own key: your voice and the spoken replies go there, your data stays here. When it can’t be used, the phone’s own offline speech takes over{v && !v.offlineSpeech ? ', if the phone has it (this one doesn’t yet)' : ''}.</div>
  {#if v}
    <div class="row">
      <div class="grow">
        <div class="name">Deepgram key</div>
        <div class="muted s">{v.hasKey ? '✓ Saved, encrypted on this phone' : 'Not added yet'}</div>
      </div>
      {#if v.hasKey && !editing}
        <button class="press chip" onclick={() => (editing = true)}>Replace</button>
        <button class="press chip" class:danger={armed} onclick={() => { if (armed) { armed = false; run(voiceClearKey, 'remove'); } else { armed = true; haptic('arm'); } }}>{armed ? 'Tap again' : 'Remove'}</button>
      {/if}
    </div>
    {#if !v.hasKey || editing}
      <div class="line">
        <input type="password" autocomplete="off" aria-label="Deepgram key" placeholder="Paste the key" bind:value={key} />
        <button class="press chip cta" disabled={!key.trim()} onclick={() => run(async () => { await voiceSetKey(key); key = ''; editing = false; })}>Save</button>
      </div>
    {/if}
    <div class="row">
      <div class="grow">
        <div class="name">This month</div>
        <div class="muted s">{v.usage.usedText}</div>
        <div class="s" class:over={v.usage.overCap} class:muted={!v.usage.overCap}>{v.usage.overCap ? '! Limit reached: ' : ''}{v.usage.costText}</div>
      </div>
    </div>
    <div class="line">
      <label class="s">Limit US$<input inputmode="decimal" bind:value={cap} /></label>
      <button class="press chip" disabled={cap === v.usage.capInput} onclick={() => run(() => voiceSetCap(cap))}>Set</button>
    </div>
  {/if}
  {#if error}<div class="err s" role="alert">{error}</div>{/if}
</section>

<style>
  h2 { margin: 10px 4px 0; color: var(--ink-2); }
  .card { border-radius: 18px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .muted { color: var(--ink-3); }
  .s { font-size: 11.5px; }
  .row { display: flex; align-items: center; gap: 8px; padding-top: 10px; border-top: 1px solid rgba(255,255,255,.06); }
  .grow { flex: 1; min-width: 0; }
  .name { font-weight: 700; font-size: 14px; }
  .line { display: flex; align-items: center; gap: 8px; }
  .line label { flex: 1; display: flex; align-items: center; gap: 8px; color: var(--ink-2); }
  input { flex: 1; min-width: 0; height: 40px; border: 0; border-radius: 12px; padding: 0 12px; background: rgba(255,255,255,.06); color: var(--ink); font: inherit; font-size: 14px; }
  .chip { flex: none; min-height: 38px; padding: 0 14px; border-radius: 999px; font-weight: 700; font-size: 12.5px; background: rgba(255,255,255,.08); color: inherit; border: 0; cursor: pointer; }
  .chip:disabled { opacity: .5; }
  .chip.cta { background: var(--action); color: #1a0d05; }
  .chip.danger { background: rgba(255,92,92,.18); color: var(--over); }
  .over, .err { color: var(--over); }
</style>
