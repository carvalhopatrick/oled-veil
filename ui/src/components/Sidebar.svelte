<script lang="ts">
  import type { LiveSnapshot } from '../api/veil';

  export type NavSection =
    | 'monitors'
    | 'auto_dim'
    | 'browser_taskbar'
    | 'zones'
    | 'oled_care'
    | 'presets_rules'
    | 'hotkeys_system';

  interface Props {
    active: NavSection;
    snapshot: LiveSnapshot | null;
    onselect: (section: NavSection) => void;
  }
  let { active, snapshot, onselect }: Props = $props();

  const items: { id: NavSection; label: string; badge?: string }[] = [
    { id: 'monitors', label: 'Monitors & Status' },
    { id: 'auto_dim', label: 'Auto-Dim' },
    { id: 'browser_taskbar', label: 'Browser & Taskbar' },
    { id: 'zones', label: 'Custom Zones' },
    { id: 'oled_care', label: 'OLED Care' },
    { id: 'presets_rules', label: 'Presets & Rules' },
    { id: 'hotkeys_system', label: 'Hotkeys & System' },
  ];

  let statusPill = $derived.by(() => {
    if (!snapshot) return { text: 'Connecting…', cls: 'bg-zinc-500/20 text-zinc-400' };
    if (snapshot.paused) return { text: 'Paused', cls: 'bg-red-500/20 text-red-300' };
    if (snapshot.manual_blackout) return { text: 'Blackout', cls: 'bg-[#14B8A6]/20 text-[#2DD4BF]' };
    if (snapshot.manual_dim) return { text: 'Manual Dim', cls: 'bg-[#14B8A6]/20 text-[#2DD4BF]' };
    const protCount = snapshot.monitors.filter((m) => m.protected && m.connected).length;
    return {
      text: `Protecting ${protCount}`,
      cls: 'bg-emerald-500/20 text-emerald-300',
    };
  });
</script>

<aside class="flex w-56 shrink-0 flex-col border-r border-white/7 bg-[#101217] p-3">
  <div class="mb-5 flex items-center gap-2.5 px-2 pt-1">
    <div class="flex h-7 w-7 items-center justify-center rounded-lg bg-[#14B8A6]/15 ring-1 ring-[#14B8A6]/40">
      <div class="h-3 w-3 rounded-full bg-[#14B8A6] shadow-[0_0_10px_#14B8A6]"></div>
    </div>
    <div>
      <div class="text-sm font-semibold tracking-tight text-zinc-100">OLED Veil</div>
      <div class="text-[10px] uppercase tracking-wider text-zinc-500">Burn-In Guard</div>
    </div>
  </div>

  <nav class="flex flex-1 flex-col gap-1">
    {#each items as item}
      {@const isActive = active === item.id}
      <button
        type="button"
        onclick={() => onselect(item.id)}
        class="flex w-full items-center justify-between rounded-lg px-3 py-2 text-left text-sm transition {isActive
          ? 'bg-[#14B8A6]/15 font-medium text-[#2DD4BF] ring-1 ring-[#14B8A6]/30'
          : 'text-zinc-400 hover:bg-white/5 hover:text-zinc-200'}"
      >
        <span>{item.label}</span>
      </button>
    {/each}
  </nav>

  <div class="mt-auto border-t border-white/7 pt-3">
    <div class="flex items-center justify-between px-2">
      <span class="text-xs text-zinc-500">Engine</span>
      <span class="rounded-full px-2 py-0.5 text-[11px] font-medium {statusPill.cls}">
        {statusPill.text}
      </span>
    </div>
  </div>
</aside>
