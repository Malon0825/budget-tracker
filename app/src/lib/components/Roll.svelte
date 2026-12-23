<script lang="ts">
  // Number roll (PLAN §6B.3): an amount Rust formatted changes and each changed digit slides
  // to its new value (700 ms), like an odometer. No arithmetic: it only moves the digits of
  // the text it is given. Digits are keyed by place from the right so units stay units.
  interface Props {
    text: string;
  }
  let { text }: Props = $props();
  const DIGITS = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
  let chars = $derived([...text]);
</script>

<span class="roll"><span class="sr">{text}</span><!--
-->{#each chars as c, i (chars.length - i)}<!--
  -->{#if c >= '0' && c <= '9'}<span class="d" aria-hidden="true"><span class="s" style="transform: translateY({-Number(c) * 1.15}em)">{#each DIGITS as d (d)}<span>{d}</span>{/each}</span></span><!--
  -->{:else}<span aria-hidden="true">{c}</span>{/if}<!--
-->{/each}</span>
