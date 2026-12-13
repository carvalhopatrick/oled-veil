<script lang="ts">
  import { api, type AppConfig, type AppPreset, type LiveSnapshot } from '../api/veil';
  import ProcessPickerModal from '../components/ProcessPickerModal.svelte';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    snapshot: LiveSnapshot | null;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, snapshot, onchange, onreset }: Props = $props();

  type RuleTab = 'never_dim_exes' | 'comp_game_exes' | 'normal_game_exes' | 'extra_browser_exes';
  let ruleTab = $state<RuleTab>('never_dim_exes');
  let pickerMode = $state<'rule' | 'preset' | null>(null);
  let editingPresetIdx = $state<number | null>(null);
  let dragIdx = $state<number | null>(null);

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  function addPreset() {
    patch((c) => {
      c.presets.push({
        id: crypto.randomUUID(),
        name: `Preset ${c.presets.length + 1}`,
        enabled: true,
        exes: [],
        foreground_only: false,
        never_dim: false,
        auto_hide_taskbar: false,
        idle_timeout_sec: 0,
        dim_percent: 0,
        desktop_icon_delay_sec: 0,
        hdr_mode: 'unchanged',
      });
      editingPresetIdx = c.presets.length - 1;
    });
  }

  function onDropPreset(targetIdx: number) {
    if (dragIdx === null || dragIdx === targetIdx) return;
    const from = dragIdx;
    dragIdx = null;
    patch((c) => {
      const [moved] = c.presets.splice(from, 1);
      c.presets.splice(targetIdx, 0, moved);
    });
  }

  function handlePickedExe(exe: string) {
    const clean = exe.trim().toLowerCase();
    if (!clean) return;
    if (pickerMode === 'rule') {
      patch((c) => {
        if (!c.rules[ruleTab].includes(clean)) c.rules[ruleTab].push(clean);
      });
    } else if (pickerMode === 'preset' && editingPresetIdx !== null) {
      const idx = editingPresetIdx;
      patch((c) => {
        if (!c.presets[idx].exes.includes(clean)) c.presets[idx].exes.push(clean);
      });
    }
  }

  let editingPreset = $derived<AppPreset | null>(
    editingPresetIdx !== null ? (config.presets[editingPresetIdx] ?? null) : null
  );
</script>

<div class="space-y-4">
  <SectionHeader
    title="Presets & Rules"
    subtitle="Priority-ordered per-app presets (including HDR switching) and global process classification lists."
    {onreset}
  />

  <!-- Per-App Presets -->
  <div class="space-y-3 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex items-center justify-between">
      <div>
        <h2 class="text-sm font-medium text-zinc-200">Per-App Presets</h2>
        <p class="text-xs text-zinc-500">Top matching enabled preset wins (drag rows to reorder priority)</p>
      </div>
      <button
        type="button"
        onclick={addPreset}
        class="rounded-lg bg-[#14B8A6] px-3 py-1.5 text-xs font-semibold text-black hover:bg-[#2DD4BF]"
      >
        + New Preset
      </button>
    </div>

    {#if config.presets.length === 0}
      <p class="py-4 text-center text-xs text-zinc-500">No presets configured.</p>
    {:else}
      <div class="space-y-2">
        {#each config.presets as p, idx}
          {@const isPinned = snapshot?.pinned_preset_id === p.id}
          <div
            draggable="true"
            ondragstart={() => (dragIdx = idx)}
            ondragover={(e) => e.preventDefault()}
            ondrop={() => onDropPreset(idx)}
            role="listitem"
            class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-white/7 bg-black/25 px-3 py-2.5"
          >
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2">
                <span class="cursor-grab text-xs text-zinc-500">⋮⋮</span>
                <span class="text-sm font-medium text-zinc-100">{p.name}</span>
                {#if snapshot?.active_preset_id === p.id}
                  <span class="rounded-full bg-[#14B8A6]/20 px-2 py-0.5 text-[10px] text-[#2DD4BF]">
                    Active
                  </span>
                {/if}
              </div>
              <div class="mt-1 flex flex-wrap gap-1">
                {#each p.exes as exe}
                  <span class="rounded bg-white/5 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
                    {exe}
                  </span>
                {/each}
                {#if p.hdr_mode !== 'unchanged'}
                  <span class="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-300">
                    HDR: {p.hdr_mode.toUpperCase()}
                  </span>
                {/if}
              </div>
            </div>

            <div class="flex items-center gap-2">
              <button
                type="button"
                onclick={() => api.pinPreset(isPinned ? null : p.id)}
                class="rounded border px-2 py-1 text-xs {isPinned
                  ? 'border-[#14B8A6] bg-[#14B8A6]/20 text-[#2DD4BF]'
                  : 'border-white/10 bg-white/5 text-zinc-400 hover:text-zinc-200'}"
              >
                {isPinned ? 'Pinned' : 'Pin'}
              </button>
              <button
                type="button"
                onclick={() => (editingPresetIdx = idx)}
                class="rounded border border-white/10 bg-white/5 px-2 py-1 text-xs text-zinc-200 hover:bg-white/10"
              >
                Edit
              </button>
              <Toggle
                checked={p.enabled}
                onchange={(v) => patch((c) => (c.presets[idx].enabled = v))}
              />
              <button
                type="button"
                onclick={() =>
                  patch((c) => {
                    c.presets.splice(idx, 1);
                    if (editingPresetIdx === idx) editingPresetIdx = null;
                  })}
                class="px-1 text-xs text-zinc-500 hover:text-red-400"
              >
                ×
              </button>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </div>

  <!-- App Classification Lists -->
  <div class="space-y-3 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="inline-flex flex-wrap rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5 text-xs">
        <button
          type="button"
          onclick={() => (ruleTab = 'never_dim_exes')}
          class="rounded-md px-2.5 py-1 {ruleTab === 'never_dim_exes'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Never-Dim Apps
        </button>
        <button
          type="button"
          onclick={() => (ruleTab = 'comp_game_exes')}
          class="rounded-md px-2.5 py-1 {ruleTab === 'comp_game_exes'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Competitive Games
        </button>
        <button
          type="button"
          onclick={() => (ruleTab = 'normal_game_exes')}
          class="rounded-md px-2.5 py-1 {ruleTab === 'normal_game_exes'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Normal Games
        </button>
        <button
          type="button"
          onclick={() => (ruleTab = 'extra_browser_exes')}
          class="rounded-md px-2.5 py-1 {ruleTab === 'extra_browser_exes'
            ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
            : 'text-zinc-400'}"
        >
          Extra Browsers
        </button>
      </div>

      <button
        type="button"
        onclick={() => (pickerMode = 'rule')}
        class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-[#2DD4BF] hover:bg-white/10"
      >
        + Pick Running App
      </button>
    </div>

    <div class="space-y-1 rounded-lg border border-white/7 bg-black/20 px-3 py-2 text-xs leading-relaxed text-zinc-400">
      <p>
        <span class="font-medium text-zinc-300">Game detection:</span>
        Fullscreen and borderless-fullscreen apps (excluding browsers, known media players, and Windows shell windows) are automatically detected as <span class="text-zinc-200">Normal Games</span>.
      </p>
      <p>
        <span class="text-zinc-200">Competitive Games</span> (and non-fullscreen windowed games) must be added manually.
      </p>
    </div>

    <div class="flex flex-wrap gap-2">
      {#each config.rules[ruleTab] as exe}
        <span class="inline-flex items-center gap-1.5 rounded-full border border-white/10 bg-black/30 px-2.5 py-1 font-mono text-xs text-zinc-200">
          {exe}
          <button
            type="button"
            onclick={() =>
              patch((c) => {
                c.rules[ruleTab] = c.rules[ruleTab].filter((x) => x !== exe);
              })}
            class="text-zinc-500 hover:text-red-400"
          >
            ×
          </button>
        </span>
      {/each}
      {#if config.rules[ruleTab].length === 0}
        <span class="text-xs text-zinc-500">No applications added to this list yet.</span>
      {/if}
    </div>
  </div>
</div>

<!-- Preset Editor Modal -->
{#if editingPreset && editingPresetIdx !== null}
  {@const idx = editingPresetIdx}
  <div class="fixed inset-0 z-40 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
    <div class="w-full max-w-lg space-y-4 rounded-xl border border-white/10 bg-[#151820] p-5 shadow-2xl">
      <div class="flex items-center justify-between border-b border-white/7 pb-3">
        <h3 class="text-sm font-semibold text-zinc-100">Edit Preset</h3>
        <button
          type="button"
          onclick={() => (editingPresetIdx = null)}
          class="text-zinc-400 hover:text-zinc-200"
        >
          ×
        </button>
      </div>

      <label class="block space-y-1 text-xs text-zinc-400">
        <span>Preset Name</span>
        <input
          type="text"
          value={editingPreset.name}
          oninput={(e) =>
            patch((c) => (c.presets[idx].name = (e.currentTarget as HTMLInputElement).value))}
          class="w-full rounded border border-white/10 bg-[#0B0C0F] px-3 py-1.5 text-sm text-zinc-100"
        />
      </label>

      <div class="space-y-2">
        <div class="flex items-center justify-between text-xs text-zinc-400">
          <span>Target Applications</span>
          <button
            type="button"
            onclick={() => (pickerMode = 'preset')}
            class="text-[#2DD4BF] hover:underline"
          >
            + Pick Running App
          </button>
        </div>
        <div class="flex flex-wrap gap-1.5">
          {#each editingPreset.exes as exe}
            <span class="inline-flex items-center gap-1 rounded bg-black/30 px-2 py-0.5 font-mono text-xs text-zinc-200">
              {exe}
              <button
                type="button"
                onclick={() =>
                  patch((c) => {
                    c.presets[idx].exes = c.presets[idx].exes.filter((x) => x !== exe);
                  })}
                class="text-zinc-500 hover:text-red-400"
              >
                ×
              </button>
            </span>
          {/each}
        </div>
      </div>

      <div class="grid grid-cols-2 gap-3 text-xs">
        <label class="space-y-1 text-zinc-400">
          <span>Timeout Override (s, 0=inherit)</span>
          <input
            type="number"
            min="0"
            value={editingPreset.idle_timeout_sec}
            oninput={(e) =>
              patch(
                (c) =>
                  (c.presets[idx].idle_timeout_sec = Number(
                    (e.currentTarget as HTMLInputElement).value
                  ))
              )}
            class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1.5 text-zinc-100"
          />
        </label>
        <label class="space-y-1 text-zinc-400">
          <span>Dim % Override (0=inherit)</span>
          <input
            type="number"
            min="0"
            max="100"
            value={editingPreset.dim_percent}
            oninput={(e) =>
              patch(
                (c) =>
                  (c.presets[idx].dim_percent = Number(
                    (e.currentTarget as HTMLInputElement).value
                  ))
              )}
            class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1.5 text-zinc-100"
          />
        </label>
        <label class="space-y-1 text-zinc-400">
          <span>Desktop Icon Delay (s, 0=inherit)</span>
          <input
            type="number"
            min="0"
            value={editingPreset.desktop_icon_delay_sec}
            oninput={(e) =>
              patch(
                (c) =>
                  (c.presets[idx].desktop_icon_delay_sec = Number(
                    (e.currentTarget as HTMLInputElement).value
                  ))
              )}
            class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1.5 text-zinc-100"
          />
        </label>
        <label class="space-y-1 text-zinc-400">
          <span>HDR Mode</span>
          <select
            value={editingPreset.hdr_mode}
            onchange={(e) =>
              patch(
                (c) =>
                  (c.presets[idx].hdr_mode = (e.currentTarget as HTMLSelectElement)
                    .value as AppPreset['hdr_mode'])
              )}
            class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1.5 text-zinc-100"
          >
            <option value="unchanged">Unchanged</option>
            <option value="on">Force On</option>
            <option value="off">Force Off</option>
          </select>
        </label>
      </div>

      <div class="space-y-2 border-t border-white/7 pt-3 text-sm">
        <div class="flex items-center justify-between">
          <span class="text-zinc-200">Only match when foreground</span>
          <Toggle
            checked={editingPreset.foreground_only}
            onchange={(v) => patch((c) => (c.presets[idx].foreground_only = v))}
          />
        </div>
        <div class="flex items-center justify-between">
          <span class="text-zinc-200">Never dim</span>
          <Toggle
            checked={editingPreset.never_dim}
            onchange={(v) => patch((c) => (c.presets[idx].never_dim = v))}
          />
        </div>
        <div class="flex items-center justify-between">
          <span class="text-zinc-200">Auto-hide Windows taskbar</span>
          <Toggle
            checked={editingPreset.auto_hide_taskbar}
            onchange={(v) => patch((c) => (c.presets[idx].auto_hide_taskbar = v))}
          />
        </div>
      </div>

      <div class="flex justify-end border-t border-white/7 pt-3">
        <button
          type="button"
          onclick={() => (editingPresetIdx = null)}
          class="rounded-lg bg-[#14B8A6] px-4 py-1.5 text-xs font-semibold text-black hover:bg-[#2DD4BF]"
        >
          Done
        </button>
      </div>
    </div>
  </div>
{/if}

<ProcessPickerModal
  open={pickerMode !== null}
  onpick={handlePickedExe}
  onclose={() => (pickerMode = null)}
/>
