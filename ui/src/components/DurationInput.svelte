<script lang="ts">
  interface Props {
    label: string;
    seconds: number;
    onchange: (seconds: number) => void;
  }
  let { label, seconds, onchange }: Props = $props();

  function update(raw: number) {
    const s = Math.max(0, Math.min(86400, Math.floor(raw || 0)));
    onchange(s);
  }
</script>

<div class="flex items-center justify-between gap-3 rounded-lg border border-white/7 bg-black/25 px-3 py-2.5">
  <div class="min-w-0">
    <div class="text-xs font-medium text-zinc-200">{label}</div>
    {#if seconds === 0}
      <div class="text-[11px] text-zinc-500">Disabled</div>
    {/if}
  </div>
  <div class="flex w-28 shrink-0 items-center gap-1 rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1">
    <input
      type="number"
      min="0"
      max="86400"
      value={seconds}
      oninput={(e) => update(Number((e.currentTarget as HTMLInputElement).value))}
      class="w-full bg-transparent text-right text-sm tabular-nums text-zinc-100 focus:outline-none"
    />
    <span class="text-xs text-zinc-500">s</span>
  </div>
</div>
