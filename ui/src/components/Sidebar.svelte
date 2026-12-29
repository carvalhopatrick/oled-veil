<script lang="ts">
  import type { LiveSnapshot } from '../api/veil';

  export type NavSection =
    | 'monitors'
    | 'auto_dim'
    | 'browser'
    | 'taskbar_desktop'
    | 'zones'
    | 'image_adjustments'
    | 'oled_care'
    | 'presets_rules'
    | 'hotkeys_system'
    | 'about_updates';

  interface Props {
    active: NavSection;
    snapshot: LiveSnapshot | null;
    hasUpdate?: boolean;
    onselect: (section: NavSection) => void;
  }
  let { active, snapshot, hasUpdate = false, onselect }: Props = $props();

  const items: { id: NavSection; label: string; badge?: string }[] = [
    { id: 'monitors', label: 'Monitors | Status' },
    { id: 'auto_dim', label: 'Auto-Dim' },
    { id: 'browser', label: 'Browser' },
    { id: 'taskbar_desktop', label: 'Taskbar | Desktop' },
    { id: 'zones', label: 'Custom Zones' },
    { id: 'image_adjustments', label: 'Image Adjustments' },
    { id: 'oled_care', label: 'Panel Care' },
    { id: 'presets_rules', label: 'Presets | Rules' },
    { id: 'hotkeys_system', label: 'Hotkeys | System' },
    { id: 'about_updates', label: 'About | Updates' },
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
  <div class="mb-3 border-b border-white/7 px-3 pt-1.5 pb-4">
    <div class="font-brand text-lg font-semibold uppercase tracking-[0.22em] whitespace-nowrap select-none">
      <span class="text-zinc-100">OLED</span>
      <span class="veil-r">V</span><span class="veil-g">E</span><span class="veil-b">I</span><span class="veil-r">L</span>
          <!-- switched OLED / VEIL rgb glow effects -->
            <!-- <span class="veil-r">O</span><span class="veil-g">L</span><span class="veil-b">E</span><span class="veil-r">D</span> -->
            <!-- <span class="text-zinc-100">VEIL</span> -->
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
        {#if item.id === 'about_updates' && hasUpdate}
          <span
            class="h-2 w-2 shrink-0 rounded-full bg-orange-400 shadow-[0_0_8px_rgba(251,146,60,0.8)]"
            title="New version available"
            aria-label="New version available"
          ></span>
        {/if}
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

<style>
  .veil-r {
    color: #ff4757;
    text-shadow: 0 0 10px rgba(255, 71, 87, 0.65);
  }
  .veil-g {
    color: #45eb8b;
    text-shadow: 0 0 10px rgba(69, 235, 139, 0.65);
  }
  .veil-b {
    color: #3b9eff;
    text-shadow: 0 0 10px rgba(59, 158, 255, 0.65);
  }
</style>
