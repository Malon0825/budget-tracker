<script lang="ts">
  // Live voice (design/Assistant.dc.html, PLAN §9A.5). Kotlin hears and speaks, Rust answers;
  // this screen only shows it: what was heard, the reply, and the draft waiting for a yes.
  // The microphone is on only while this screen is open.
  import { onMount, tick } from 'svelte';
  import { listen } from '@tauri-apps/api/event';
  import { inTauri, voiceStart, voiceStop, voiceMute, type VoiceEvent } from '../ipc';
  import { haptic } from '../haptics';
  import { chat, said, replied, logTapped } from '../chat.svelte';
  import { reducedMotion } from '../motion';
  import Draft from '../components/Draft.svelte';

  interface Props {
    onchat: () => void;
    onsettings: () => void;
    onedit: (phrase: string) => void;
    onchanged: () => void;
  }
  let { onchat, onsettings, onedit, onchanged }: Props = $props();

  let phase = $state<'connecting' | 'listening' | 'hearing' | 'thinking' | 'speaking' | 'muted' | 'ended'>('connecting');
  let muted = $state(false);
  let level = $state(0);
  let partial = $state('');
  let speaking = $state<string[]>([]);
  let ears = $state('');
  let error = $state('');
  let secs = $state(0);
  let step = $state(0);
  // It has said "you can talk now" for this conversation.
  let greeted = false;
  let box: HTMLDivElement;
  // Only what is said in this conversation; the typed chat above it stays in Chat.
  const from = chat.msgs.length;
  const msgs = $derived(chat.msgs.slice(from));

  const LABEL = { connecting: 'Connecting…', listening: 'Listening…', hearing: 'Listening…', thinking: 'Thinking…', speaking: 'Speaking', muted: 'Mic muted', ended: 'Ended' };
  const INK = { connecting: 'rgba(244,244,246,.66)', listening: '#FF9A6B', hearing: '#FF9A6B', thinking: '#B3A4FF', speaking: '#C8F27D', muted: 'rgba(244,244,246,.66)', ended: 'rgba(244,244,246,.66)' };
  const amp = $derived(phase === 'hearing' ? 0.35 + 0.65 * level : phase === 'listening' ? 0.12 + 0.6 * level : phase === 'speaking' ? 0.8 : phase === 'thinking' ? 0.25 : 0.08);
  const wave = $derived(Array.from({ length: 24 }, (_, i) => {
    const v = Math.abs(Math.sin(step * 0.55 + i * 0.7) * Math.cos(step * 0.21 + i * 0.33));
    return Math.max(4, 4 + v * 24 * amp) / 28;
  }));
  const clock = $derived(`${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, '0')}`);

  async function follow() {
    await tick();
    box?.scrollTo({ top: box.scrollHeight, behavior: reducedMotion() ? 'auto' : 'smooth' });
  }

  function on(e: VoiceEvent) {
    switch (e.type) {
      case 'state':
        phase = e.state;
        if (e.state === 'listening') {
          partial = '';
          if (!greeted) { greeted = true; haptic('on'); }
        }
        break;
      case 'level': level = e.level; break;
      case 'partial': partial = e.text; follow(); break;
      case 'me': partial = ''; speaking = []; said(e.text); follow(); break;
      case 'sentence': speaking = [...speaking, e.text]; follow(); break;
      case 'reply': {
        // Cut off while speaking: keep only what was shown.
        const r = e.cut && speaking.length ? { ...e.reply, text: speaking.join(' ') + ' …' } : e.reply;
        speaking = [];
        if (!(e.cut && !e.reply.items.length && !e.reply.answered && r === e.reply)) replied(r);
        if (e.reply.logged) onchanged();
        follow();
        break;
      }
      case 'engine': if (e.ears) ears = e.ears; break;
      case 'error': error = e.message; break;
      // Cut off by itself: say so, the user may not be looking.
      case 'ended': if (phase !== 'ended' && error) haptic('error'); phase = 'ended'; break;
    }
  }

  onMount(() => {
    const still = reducedMotion();
    const anim = still ? 0 : window.setInterval(() => { if (document.visibilityState === 'visible') step += 1; }, 160);
    const t = window.setInterval(() => { if (phase !== 'ended' && phase !== 'connecting') secs += 1; }, 1000);
    if (!inTauri) return () => { clearInterval(anim); clearInterval(t); };
    const un = listen<VoiceEvent>('voice', (e) => on(e.payload));
    let gone = false;
    un.then(() => voiceStart()).then(() => { if (gone) voiceStop().catch(() => {}); }).catch((e) => { error = String(e); phase = 'ended'; haptic('error'); });
    return () => {
      gone = true;
      clearInterval(anim);
      clearInterval(t);
      un.then((f) => f());
      voiceStop().catch(() => {});
    };
  });

  function mute() {
    muted = !muted;
    haptic(muted ? 'off' : 'on');
    voiceMute(muted).catch((e) => (error = String(e)));
  }

  function again() {
    error = '';
    muted = false;
    greeted = false;
    phase = 'connecting';
    secs = 0;
    voiceStart().catch((e) => { error = String(e); phase = 'ended'; haptic('error'); });
  }
</script>

<main class="live" aria-label="Live voice">
  <div class="light glow-soft drift" aria-hidden="true"></div>
  <header>
    <button class="glass press round" aria-label="Back" onclick={onchat}><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg></button>
    <div class="glass seg" role="tablist" aria-label="Mode">
      <button role="tab" aria-selected="false" onclick={onchat}>Chat</button>
      <button role="tab" aria-selected="true" class="on"><span class="pip"></span>Live</button>
    </div>
    <button class="glass press round" aria-label="Voice settings" onclick={onsettings}><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0"></path><circle cx="16" cy="6" r="2"></circle><circle cx="10" cy="12" r="2"></circle><circle cx="18" cy="18" r="2"></circle></svg></button>
  </header>

  <div class="top">
    <div class="ball" aria-hidden="true" style="transform: scale({(1 + amp * 0.06).toFixed(3)})">
      <div class="halo"></div>
      <div class="core"></div>
    </div>
    <div class="status" style="color:{INK[phase]}" aria-live="polite"><span style="background:{INK[phase]}"></span>{LABEL[phase]}</div>
    <div class="wave" aria-hidden="true">
      {#each wave as w, i (i)}<span style="transform: scaleY({w.toFixed(3)}); background:{phase === 'speaking' ? '#C8F27D' : '#FF8A55'}"></span>{/each}
    </div>
  </div>

  <div class="log" bind:this={box} aria-live="polite">
    {#if msgs.length === 0 && !partial && !error}
      <p class="hint">Just talk, in English or Taglish. Try “Magkano nagastos ko sa gas this month?” or “Nag-gas ako 300.”</p>
    {/if}
    {#each msgs as m, i (i)}
      {#if m.from === 'me'}
        <div class="me">{m.text}</div>
      {:else}
        <div class="glass coach">
          <div>{m.text}</div>
          {#if m.items?.length}
            <Draft msg={m} onlog={async () => { if (await logTapped(m)) onchanged(); follow(); }} onedit={() => m.draft && onedit(m.draft)} />
          {/if}
        </div>
      {/if}
    {/each}
    {#if speaking.length}<div class="glass coach">{speaking.join(' ')}</div>{/if}
    {#if partial}<div class="me now">{partial}</div>{/if}
    {#if error}<p class="err" role="alert"><span aria-hidden="true">!</span>{error}</p>{/if}
  </div>

  <div class="glass bar">
    <button class="press big" class:muted aria-label={muted ? 'Unmute microphone' : 'Mute microphone'} aria-pressed={muted} disabled={phase === 'ended'} onclick={mute}><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><rect x="9" y="3" width="6" height="11" rx="3"></rect><path d="M5 11a7 7 0 0 0 14 0M12 18v3"></path>{#if muted}<path d="M4 4l16 16"></path>{/if}</svg></button>
    <div class="mid">
      {#if phase === 'ended'}
        <button class="press again" onclick={again}>Talk again</button>
      {:else}
        <div class="eng">{ears === 'android' ? 'On-device speech' : 'Deepgram'} · on-device brain</div>
        <div class="num clock">{clock}</div>
      {/if}
    </div>
    <button class="press big end" aria-label="End conversation" onclick={onchat}><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18"></path></svg></button>
  </div>
</main>

<style>
  .live { position: absolute; inset: 0; z-index: 20; background: var(--bg); overflow: hidden; animation: in .3s var(--e-in) backwards; }
  @keyframes in { from { opacity: 0; } }
  .light { position: absolute; width: 380px; height: 380px; left: calc(50% - 190px); top: 40px; --g: #E5402F; opacity: .28; }
  header { position: absolute; left: calc(var(--sal) + var(--gut)); right: calc(var(--sar) + var(--gut)); top: calc(var(--sat) + 8px); display: flex; align-items: center; justify-content: space-between; z-index: 2; }
  .round { width: 44px; height: 44px; border: 0; border-radius: 50%; display: grid; place-items: center; color: var(--ink); cursor: pointer; }
  .seg { border-radius: 999px; padding: 4px; display: flex; gap: 4px; }
  .seg button { height: 36px; padding: 0 16px; border: 0; border-radius: 999px; background: transparent; color: rgba(244,244,246,.72); font: inherit; font-weight: 700; font-size: 13px; display: flex; align-items: center; gap: 6px; cursor: pointer; }
  .seg .on { background: var(--action); color: #fff; }
  .pip { width: 7px; height: 7px; border-radius: 50%; background: #fff; }
  .top { position: absolute; left: 0; right: 0; top: calc(var(--sat) + 68px); display: flex; flex-direction: column; align-items: center; gap: 10px; }
  .ball { position: relative; width: 132px; height: 132px; transition: transform .35s cubic-bezier(.3,1.3,.5,1); }
  /* The blur sits inside the turning layer, so it is drawn once and only rotated. */
  .halo { position: absolute; inset: 0; opacity: .75; animation: spin 14s linear infinite; }
  .halo::before { content: ''; position: absolute; inset: 0; border-radius: 50%; background: conic-gradient(from 0deg, #FF6A2B, #FF4D8D, #8B7BFF, #2DD4BF, #C8F27D, #FF6A2B); filter: blur(14px); }
  .core { position: absolute; inset: 8px; border-radius: 50%; background: radial-gradient(circle at 32% 28%, #fff 0%, #FFD2B8 12%, #FF6A2B 38%, #D42A63 62%, #4B2BC9 100%); box-shadow: inset -10px -14px 30px rgba(20,0,40,.55), inset 8px 10px 22px rgba(255,255,255,.35); }
  .status { display: flex; align-items: center; gap: 8px; font-size: 13px; font-weight: 700; }
  .status span { width: 8px; height: 8px; border-radius: 50%; }
  .wave { display: flex; align-items: center; gap: 3px; height: 28px; }
  .wave span { width: 3px; height: 28px; border-radius: 3px; transition: transform .18s ease; }
  .log { position: absolute; left: calc(var(--gut) - 18px); right: calc(var(--gut) - 18px); top: calc(var(--sat) + 286px); bottom: calc(max(16px, var(--sab) + 8px) + 98px); overflow-y: auto; padding: 0 18px 8px; display: flex; flex-direction: column; gap: 12px; }
  .log > * { flex-shrink: 0; }
  .hint { margin: 0; text-align: center; font-size: 14px; line-height: 1.5; color: var(--ink-2); padding: 0 12px; }
  .me { align-self: flex-end; max-width: 80%; padding: 11px 14px; border-radius: 20px 20px 6px 20px; background: rgba(255,106,43,.16); box-shadow: inset 0 0 0 1px rgba(255,106,43,.3); font-size: 14px; line-height: 1.45; }
  .me.now { opacity: .7; }
  .coach { align-self: flex-start; max-width: 88%; padding: 14px; border-radius: 20px 20px 20px 6px; font-size: 14px; line-height: 1.5; }
  .err { margin: 0; display: flex; gap: 8px; font-size: 13px; line-height: 1.45; color: var(--watch); }
  .err span { flex: none; width: 18px; height: 18px; border-radius: 50%; display: grid; place-items: center; font-weight: 900; font-size: 11px; background: var(--watch); color: var(--watch-ink); }
  .bar { position: absolute; left: calc(var(--sal) + var(--gut) - 6px); right: calc(var(--sar) + var(--gut) - 6px); bottom: max(16px, calc(var(--sab) + 8px)); height: 84px; border-radius: 28px; display: flex; align-items: center; justify-content: space-between; padding: 0 18px; background: rgba(22,22,28,.72); }
  .big { width: 52px; height: 52px; border: 0; border-radius: 50%; display: grid; place-items: center; background: rgba(255,255,255,.1); color: var(--ink); cursor: pointer; }
  .big.muted { background: #FF4D5E; color: #fff; }
  .big:disabled { opacity: .4; }
  .end { background: #FF4D5E; color: #fff; box-shadow: 0 8px 20px rgba(255,77,94,.4); }
  .mid { text-align: center; }
  .eng { font-size: 12px; color: rgba(244,244,246,.66); }
  .clock { font-size: 15px; font-weight: 700; }
  .again { height: 44px; padding: 0 20px; border: 0; border-radius: 999px; background: var(--action); color: #fff; font: inherit; font-weight: 800; font-size: 14px; cursor: pointer; }
  @media (max-height: 660px) { .ball { width: 92px; height: 92px; } .log { top: calc(var(--sat) + 236px); } }
  @media (max-height: 480px) { .ball { width: 48px; height: 48px; } .top { top: calc(var(--sat) + 58px); gap: 6px; } .wave { display: none; } .log { top: calc(var(--sat) + 142px); } }
  @media (prefers-reduced-motion: reduce) { .live, .halo { animation: none; } .ball, .wave span { transition: none; } }
</style>
