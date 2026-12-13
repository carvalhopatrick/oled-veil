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

<div class="flex flex-col gap-1.5 rounded-lg border border-white/7 bg-black/25 p-3">
  <div class="flex items-center justify-between">
    <span class="text-xs font-medium text-zinc-300">{label}</span>
    {#if seconds === 0}
      <span class="text-[11px] text-zinc-500">Disabled</span>
    {/if}
  </div>
  <div class="flex items-center gap-1 rounded border border-white/10 bg-[#0B0C0F] px-2 py-1">
    <input
      type="number"
      min="0"
      max="86400"
      value={seconds}
      oninput={(e) => update(Number((e.currentTarget as HTMLInputElement).value))}
      class="w-full bg-transparent text-sm text-zinc-100 focus:outline-none"
    />
    <span class="text-xs text-zinc-500">s</span>
  </div>
</div>
