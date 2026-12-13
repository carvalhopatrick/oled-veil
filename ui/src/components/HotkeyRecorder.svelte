<script lang="ts">
  interface Props {
    value: string;
    onchange: (chord: string) => void;
  }
  let { value, onchange }: Props = $props();
  let recording = $state(false);

  function formatKey(e: KeyboardEvent): string | null {
    const k = e.key;
    if (['Control', 'Alt', 'Shift', 'Meta'].includes(k)) return null;
    const parts: string[] = [];
    if (e.ctrlKey) parts.push('Ctrl');
    if (e.altKey) parts.push('Alt');
    if (e.shiftKey) parts.push('Shift');
    if (e.metaKey) parts.push('Win');
    if (parts.length === 0 && !/^F\d{1,2}$/i.test(k)) return null;

    let keyName = k.length === 1 ? k.toUpperCase() : k;
    if (k === ' ') keyName = 'Space';
    if (k === 'Escape') return null;
    parts.push(keyName);
    return parts.join('+');
  }

  function onKeyDown(e: KeyboardEvent) {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape') {
      recording = false;
      return;
    }
    const chord = formatKey(e);
    if (chord) {
      onchange(chord);
      recording = false;
    }
  }
</script>

<div class="flex items-center gap-1.5">
  <button
    type="button"
    onclick={() => (recording = !recording)}
    onkeydown={onKeyDown}
    onblur={() => (recording = false)}
    class="min-w-40 rounded-md border px-2.5 py-1.5 text-left font-mono text-xs transition {recording
      ? 'border-[#14B8A6] bg-[#14B8A6]/15 text-[#2DD4BF]'
      : 'border-white/10 bg-[#0B0C0F] text-zinc-200 hover:border-white/20'}"
  >
    {#if recording}
      Press key chord…
    {:else if value}
      {value}
    {:else}
      <span class="text-zinc-500">Unbound</span>
    {/if}
  </button>
  {#if value}
    <button
      type="button"
      onclick={() => onchange('')}
      class="rounded-md border border-white/10 bg-white/5 px-2 py-1 text-xs text-zinc-400 hover:border-red-500/40 hover:text-red-300"
      title="Clear hotkey"
    >
      ×
    </button>
  {/if}
</div>
