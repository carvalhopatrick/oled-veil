<script lang="ts">
  import { untrack } from 'svelte';
  import {
    api,
    type AppConfig,
    type ImageAdjustmentProfile,
    type ImageProfileMode,
    type LiveSnapshot,
    type MidtoneBoost,
    type MonitorColorInfo,
  } from '../api/veil';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Toggle from '../components/Toggle.svelte';
  import { sampleCurvePoints } from '../utils/toneCurve';

  interface Props {
    config: AppConfig;
    snapshot: LiveSnapshot | null;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, snapshot, onchange, onreset }: Props = $props();

  let connectedMonitors = $derived((snapshot?.monitors ?? []).filter((m) => m.connected));

  let selectedMonitorId = $state('');
  let mode = $state<ImageProfileMode>('sdr');
  let selectedProfileId = $state<string>('');
  let draft = $state<ImageAdjustmentProfile>({
    id: '',
    name: 'Custom',
    mode: 'sdr',
    hdr_s_curve: false,
    midtone_boost: 'off',
    shadow_lift: 0,
    min_nits_override: null,
    max_nits_override: null,
  });

  let colorInfo = $state<MonitorColorInfo | null>(null);
  let busy = $state(false);
  let feedback = $state<{ kind: 'ok' | 'err'; text: string } | null>(null);
  let showTooltip = $state(false);

  let inlinePrompt = $state<'save_as' | 'rename' | 'delete' | null>(null);
  let promptName = $state('');

  // Auto-select primary (or first) connected monitor once snapshot arrives
  $effect(() => {
    const mons = connectedMonitors;
    if (mons.length === 0) return;
    const currentStillExists = mons.some((m) => m.id === selectedMonitorId);
    if (!currentStillExists) {
      const preferred = mons.find((m) => m.is_primary) ?? mons[0];
      selectedMonitorId = preferred.id;
      mode = preferred.hdr_enabled ? 'hdr' : 'sdr';
      untrack(() => syncDraftFromAppliedOrFirst(preferred.id, mode));
    }
  });

  let selectedMonitor = $derived(
    connectedMonitors.find((m) => m.id === selectedMonitorId) ?? null,
  );

  let monitorImageSettings = $derived(
    selectedMonitorId ? config.image_adjustments.per_monitor[selectedMonitorId] : undefined,
  );

  let modeProfiles = $derived(
    config.image_adjustments.profiles.filter((p) => p.mode === mode),
  );

  let savedSelectedProfile = $derived(
    modeProfiles.find((p) => p.id === selectedProfileId) ?? null,
  );

  let isDirty = $derived.by(() => {
    if (!savedSelectedProfile) {
      return (
        draft.hdr_s_curve ||
        draft.midtone_boost !== 'off' ||
        draft.shadow_lift !== 0 ||
        draft.min_nits_override !== null ||
        draft.max_nits_override !== null
      );
    }
    return (
      draft.hdr_s_curve !== savedSelectedProfile.hdr_s_curve ||
      draft.midtone_boost !== savedSelectedProfile.midtone_boost ||
      draft.shadow_lift !== savedSelectedProfile.shadow_lift ||
      draft.min_nits_override !== savedSelectedProfile.min_nits_override ||
      draft.max_nits_override !== savedSelectedProfile.max_nits_override
    );
  });

  // Probe Windows color info whenever selected monitor or its HDR state changes
  $effect(() => {
    const id = selectedMonitorId;
    const _hdr = selectedMonitor?.hdr_enabled;
    if (!id) {
      colorInfo = null;
      return;
    }
    let cancelled = false;
    const probe = () => {
      api
        .getMonitorColorInfo(id)
        .then((info) => {
          if (!cancelled && selectedMonitorId === id) colorInfo = info;
        })
        .catch(() => {});
    };
    probe();
    const timer = setTimeout(probe, 300);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  });

  function syncDraftFromAppliedOrFirst(monId: string, targetMode: ImageProfileMode) {
    const monCfg = config.image_adjustments.per_monitor[monId];
    const appliedId =
      targetMode === 'hdr' ? monCfg?.applied_hdr_profile_id : monCfg?.applied_sdr_profile_id;
    const list = config.image_adjustments.profiles.filter((p) => p.mode === targetMode);
    const found = (appliedId ? list.find((p) => p.id === appliedId) : undefined) ?? list[0] ?? null;

    if (found) {
      selectedProfileId = found.id;
      draft = { ...found };
    } else {
      selectedProfileId = '';
      draft = {
        id: '',
        name: 'Custom',
        mode: targetMode,
        hdr_s_curve: false,
        midtone_boost: 'off',
        shadow_lift: 0,
        min_nits_override: null,
        max_nits_override: null,
      };
    }
    inlinePrompt = null;
  }

  function handleMonitorChange(newId: string) {
    selectedMonitorId = newId;
    feedback = null;
    const mon = connectedMonitors.find((m) => m.id === newId);
    const targetMode: ImageProfileMode = mon?.hdr_enabled ? 'hdr' : 'sdr';
    mode = targetMode;
    syncDraftFromAppliedOrFirst(newId, targetMode);
  }

  function handleModeSwitch(nextMode: ImageProfileMode) {
    if (mode === nextMode) return;
    mode = nextMode;
    feedback = null;
    syncDraftFromAppliedOrFirst(selectedMonitorId, nextMode);
  }

  function handleProfileSelect(id: string) {
    selectedProfileId = id;
    inlinePrompt = null;
    const found = modeProfiles.find((p) => p.id === id);
    if (found) {
      draft = { ...found };
    }
  }

  function toggleShowInTray(show: boolean) {
    if (!selectedMonitorId) return;
    const next = structuredClone($state.snapshot(config));
    const existing = next.image_adjustments.per_monitor[selectedMonitorId] ?? {
      show_in_tray: false,
      applied_sdr_profile_id: null,
      applied_hdr_profile_id: null,
      applied_sdr_active: false,
      applied_hdr_active: false,
    };
    existing.show_in_tray = show;
    next.image_adjustments.per_monitor[selectedMonitorId] = existing;
    onchange(next);
  }

  function saveCurrentProfile() {
    if (!savedSelectedProfile) {
      promptName = '';
      inlinePrompt = 'save_as';
      return;
    }
    const next = structuredClone($state.snapshot(config));
    const idx = next.image_adjustments.profiles.findIndex((p) => p.id === savedSelectedProfile.id);
    if (idx >= 0) {
      next.image_adjustments.profiles[idx] = {
        ...draft,
        id: savedSelectedProfile.id,
        name: savedSelectedProfile.name,
        mode,
      };
      onchange(next);
      feedback = { kind: 'ok', text: `Saved "${savedSelectedProfile.name}".` };
      const usedByPreset = next.presets.some(
        (p) =>
          p.sdr_image_profile_id === savedSelectedProfile.id ||
          p.hdr_image_profile_id === savedSelectedProfile.id,
      );
      if (usedByPreset) {
        setTimeout(() => api.preparePresetIccProfiles().catch(() => {}), 150);
      }
    }
  }

  function confirmSaveAs() {
    const name = promptName.trim();
    if (!name) return;
    const id = crypto.randomUUID ? crypto.randomUUID() : `prof-${Date.now()}`;
    const newProfile: ImageAdjustmentProfile = {
      ...$state.snapshot(draft),
      id,
      name,
      mode,
      hdr_s_curve: mode === 'hdr' ? draft.hdr_s_curve : false,
      min_nits_override: mode === 'hdr' ? draft.min_nits_override : null,
      max_nits_override: mode === 'hdr' ? draft.max_nits_override : null,
    };
    const next = structuredClone($state.snapshot(config));
    next.image_adjustments.profiles.push(newProfile);
    onchange(next);
    selectedProfileId = id;
    draft = { ...newProfile };
    inlinePrompt = null;
    feedback = { kind: 'ok', text: `Created profile "${name}".` };
  }

  function confirmRename() {
    const name = promptName.trim();
    if (!name || !savedSelectedProfile) return;
    const next = structuredClone($state.snapshot(config));
    const target = next.image_adjustments.profiles.find((p) => p.id === savedSelectedProfile.id);
    if (target) {
      target.name = name;
      draft.name = name;
      onchange(next);
      feedback = { kind: 'ok', text: `Renamed profile to "${name}".` };
    }
    inlinePrompt = null;
  }

  function confirmDelete() {
    if (!savedSelectedProfile) return;
    const deletedId = savedSelectedProfile.id;
    const deletedName = savedSelectedProfile.name;
    const next = structuredClone($state.snapshot(config));
    next.image_adjustments.profiles = next.image_adjustments.profiles.filter(
      (p) => p.id !== deletedId,
    );
    for (const monCfg of Object.values(next.image_adjustments.per_monitor)) {
      if (monCfg.applied_sdr_profile_id === deletedId) monCfg.applied_sdr_profile_id = null;
      if (monCfg.applied_hdr_profile_id === deletedId) monCfg.applied_hdr_profile_id = null;
    }
    for (const preset of next.presets) {
      if (preset.sdr_image_profile_id === deletedId) preset.sdr_image_profile_id = null;
      if (preset.hdr_image_profile_id === deletedId) preset.hdr_image_profile_id = null;
    }
    onchange(next);
    inlinePrompt = null;
    selectedProfileId = '';
    feedback = { kind: 'ok', text: `Deleted profile "${deletedName}".` };
  }

  function buildDraftPayload(): ImageAdjustmentProfile {
    return {
      ...$state.snapshot(draft),
      id: savedSelectedProfile?.id || 'custom',
      name: savedSelectedProfile?.name || 'Custom',
      mode,
      hdr_s_curve: mode === 'hdr' ? draft.hdr_s_curve : false,
      min_nits_override: mode === 'hdr' ? draft.min_nits_override : null,
      max_nits_override: mode === 'hdr' ? draft.max_nits_override : null,
    };
  }

  async function handleApply() {
    if (!selectedMonitorId || busy) return;
    busy = true;
    feedback = null;
    try {
      const payload = buildDraftPayload();
      const savedId = !isDirty && savedSelectedProfile ? savedSelectedProfile.id : null;
      colorInfo = await api.applyImageProfile(selectedMonitorId, payload, savedId);
      feedback = {
        kind: 'ok',
        text: `Applied ${mode.toUpperCase()} ICC profile to ${selectedMonitor?.friendly_name ?? 'display'}.`,
      };
    } catch (err) {
      feedback = { kind: 'err', text: String(err) };
    } finally {
      busy = false;
    }
  }

  async function handleExport() {
    if (!selectedMonitorId || busy) return;
    busy = true;
    feedback = null;
    try {
      const savedPath = await api.exportImageProfile(selectedMonitorId, buildDraftPayload());
      if (savedPath) {
        feedback = {
          kind: 'ok',
          text: `Exported ICC profile to ${savedPath}`,
        };
      }
    } catch (err) {
      feedback = { kind: 'err', text: String(err) };
    } finally {
      busy = false;
    }
  }

  async function handleRestore() {
    if (!selectedMonitorId || busy) return;
    busy = true;
    feedback = null;
    try {
      colorInfo = await api.restoreImageProfile(selectedMonitorId, mode);
      feedback = {
        kind: 'ok',
        text: `Restored original Windows ${mode.toUpperCase()} profile for ${selectedMonitor?.friendly_name ?? 'display'}.`,
      };
    } catch (err) {
      feedback = { kind: 'err', text: String(err) };
    } finally {
      busy = false;
    }
  }

  // Live SVG curve preview geometry
  const SVG_PAD = 18;
  const SVG_SIZE = 220;
  const PLOT_SIZE = SVG_SIZE - SVG_PAD * 2;

  let curvePoints = $derived(
    sampleCurvePoints(
      {
        mode,
        hdrSCurve: mode === 'hdr' ? draft.hdr_s_curve : false,
        midtoneBoost: draft.midtone_boost,
        shadowLift: draft.shadow_lift,
      },
      65,
    ),
  );

  let curvePath = $derived.by(() => {
    return curvePoints
      .map((pt, i) => {
        const px = SVG_PAD + pt.x * PLOT_SIZE;
        const py = SVG_PAD + (1 - pt.y) * PLOT_SIZE;
        return `${i === 0 ? 'M' : 'L'}${px.toFixed(2)},${py.toFixed(2)}`;
      })
      .join(' ');
  });

  let curveAreaPath = $derived.by(() => {
    if (!curvePath) return '';
    const xEnd = (SVG_PAD + PLOT_SIZE).toFixed(2);
    const yBot = (SVG_PAD + PLOT_SIZE).toFixed(2);
    const xStart = SVG_PAD.toFixed(2);
    return `${curvePath} L${xEnd},${yBot} L${xStart},${yBot} Z`;
  });

  let peakDeltaPct = $derived.by(() => {
    let maxSigned = 0;
    for (const pt of curvePoints) {
      const d = pt.y - pt.x;
      if (Math.abs(d) > Math.abs(maxSigned)) maxSigned = d;
    }
    const pct = maxSigned * 100;
    if (Math.abs(pct) < 0.05) return '0.0%';
    return `${pct > 0 ? '+' : ''}${pct.toFixed(1)}%`;
  });

  let shadowGammaText = $derived((2.2 - 0.1 * draft.shadow_lift).toFixed(2));

  let activeSlotProfileName = $derived.by(() => {
    if (!colorInfo) return 'Checking…';
    const name = mode === 'hdr' ? colorInfo.current_hdr_profile : colorInfo.current_sdr_profile;
    return name || 'Windows Default (None)';
  });

  let isOledVeilActiveForSlot = $derived(
    mode === 'hdr'
      ? Boolean(colorInfo?.oled_veil_hdr_active || monitorImageSettings?.applied_hdr_active)
      : Boolean(colorInfo?.oled_veil_sdr_active || monitorImageSettings?.applied_sdr_active),
  );
</script>

<div class="space-y-4">
  <SectionHeader
    title="Image Adjustments"
    subtitle="Generate and apply per-monitor SDR & HDR Windows ICC tone-curve profiles."
    {onreset}
  />

  <!-- Info / Backup Tooltip Callout -->
  <div class="relative flex items-start justify-between gap-3 rounded-xl border border-[#14B8A6]/25 bg-[#14B8A6]/8 px-4 py-3">
    <div class="flex items-start gap-2.5 text-xs text-zinc-300">
      <button
        type="button"
        onmouseenter={() => (showTooltip = true)}
        onmouseleave={() => (showTooltip = false)}
        onclick={() => (showTooltip = !showTooltip)}
        class="mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center rounded-full border border-[#2DD4BF]/50 text-[10px] font-bold text-[#2DD4BF]"
        aria-label="How Image Adjustments work"
      >
        i
      </button>
      <p>
        Adjustments are applied by generating and assigning a Windows ICC color profile for the
        selected monitor. <span class="text-zinc-100 font-medium">Make sure any existing custom ICC profile is backed up</span> before applying.
      </p>
    </div>
    {#if showTooltip}
      <div class="absolute top-full left-4 z-20 mt-1.5 max-w-md rounded-lg border border-white/15 bg-[#1A1E28] p-3 text-xs text-zinc-300 shadow-xl">
        OLED Veil records your monitor's previous default Windows profile before overwriting it so
        you can revert anytime with <strong>Restore Original</strong>. Installing profiles into
        Windows may prompt once for administrator permission (UAC).
      </div>
    {/if}
  </div>

  {#if connectedMonitors.length === 0}
    <div class="rounded-xl border border-white/7 bg-[#151820] p-6 text-center text-xs text-zinc-500">
      No connected displays detected.
    </div>
  {:else}
    <!-- Target Display & Tray Card -->
    <div class="rounded-xl border border-white/7 bg-[#151820] p-4 space-y-3">
      <div class="flex flex-col gap-3 @md:flex-row @md:items-center @md:justify-between">
        <div class="flex-1 min-w-0">
          <label for="img-monitor-select" class="mb-1 block text-xs font-medium text-zinc-400">
            Target Monitor
          </label>
          <select
            id="img-monitor-select"
            value={selectedMonitorId}
            onchange={(e) => handleMonitorChange((e.currentTarget as HTMLSelectElement).value)}
            class="w-full max-w-sm rounded-lg border border-white/10 bg-[#0B0C0F] px-3 py-2 text-sm text-zinc-100 outline-none focus:border-[#14B8A6]"
          >
            {#each connectedMonitors as m}
              <option value={m.id}>
                {m.friendly_name} ({m.hdr_enabled ? 'HDR' : 'SDR'})
              </option>
            {/each}
          </select>
        </div>

        <div class="flex items-center gap-3 pt-1 @md:pt-4">
          <Toggle
            checked={monitorImageSettings?.show_in_tray ?? false}
            onchange={toggleShowInTray}
          />
          <div>
            <div class="text-xs font-medium text-zinc-200">Show quick switcher in system tray</div>
            <div class="text-[11px] text-zinc-500">Switch {selectedMonitor?.friendly_name ?? 'monitor'} profiles from tray</div>
          </div>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-x-4 gap-y-1.5 border-t border-white/7 pt-2.5 text-xs text-zinc-400">
        <span>
          Active {mode.toUpperCase()} Profile:
          <span class="font-mono text-zinc-200">{activeSlotProfileName}</span>
        </span>
        {#if isOledVeilActiveForSlot}
          <span class="rounded bg-[#14B8A6]/15 px-1.5 py-0.5 text-[10px] font-medium text-[#2DD4BF]">
            OLED Veil Active
          </span>
        {/if}
        {#if mode === 'hdr' && colorInfo}
          <span class="text-zinc-500">
            Detected Luminance: <span class="text-zinc-300">{colorInfo.detected_min_nits.toFixed(4)} – {Math.round(colorInfo.detected_max_nits)} nits</span>
          </span>
        {/if}
      </div>
    </div>

    <!-- Mode & Profile Selector Card -->
    <div class="rounded-xl border border-white/7 bg-[#151820] p-4 space-y-3">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <!-- SDR / HDR Toggle -->
        <div class="flex items-center gap-3">
          <div class="inline-flex rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5">
            <button
              type="button"
              onclick={() => handleModeSwitch('sdr')}
              class="rounded-md px-3.5 py-1.5 text-xs font-semibold transition {mode === 'sdr'
                ? 'bg-[#14B8A6]/20 text-[#2DD4BF] ring-1 ring-[#14B8A6]/40'
                : 'text-zinc-400 hover:text-zinc-200'}"
            >
              SDR
            </button>
            <button
              type="button"
              onclick={() => handleModeSwitch('hdr')}
              class="rounded-md px-3.5 py-1.5 text-xs font-semibold transition {mode === 'hdr'
                ? 'bg-amber-500/20 text-amber-300 ring-1 ring-amber-500/40'
                : 'text-zinc-400 hover:text-zinc-200'}"
            >
              HDR
            </button>
          </div>

          {#if selectedMonitor && ((mode === 'hdr' && !selectedMonitor.hdr_enabled) || (mode === 'sdr' && selectedMonitor.hdr_enabled))}
            <span class="text-[11px] text-amber-300/80">
              Monitor is currently in {selectedMonitor.hdr_enabled ? 'HDR' : 'SDR'} — editing {mode.toUpperCase()} slot
            </span>
          {/if}
        </div>

        {#if isDirty}
          <span class="rounded-full bg-amber-500/15 px-2.5 py-0.5 text-[11px] font-medium text-amber-300">
            Unsaved changes
          </span>
        {/if}
      </div>

      <!-- Profile Selector + Actions -->
      <div class="flex flex-wrap items-center justify-between gap-2.5">
        <div class="flex flex-wrap items-center gap-2 flex-1 min-w-0">
          <select
            value={selectedProfileId}
            onchange={(e) => handleProfileSelect((e.currentTarget as HTMLSelectElement).value)}
            class="min-w-44 flex-1 max-w-60 rounded-lg border border-white/10 bg-[#0B0C0F] px-3 py-1.5 text-sm text-zinc-100 outline-none focus:border-[#14B8A6]"
          >
            <option value="">(Custom / Unsaved)</option>
            {#each modeProfiles as p}
              <option value={p.id}>{p.name}</option>
            {/each}
          </select>

          <div class="inline-flex items-center gap-0.5 rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5">
            <!-- Save -->
            <button
              type="button"
              disabled={busy}
              onclick={saveCurrentProfile}
              data-tip={savedSelectedProfile ? 'Save changes to selected profile' : 'Save as new profile'}
              aria-label="Save profile"
              class="fast-tip flex h-7 w-7 items-center justify-center rounded-md transition disabled:cursor-not-allowed disabled:opacity-40 {isDirty
                ? 'bg-[#14B8A6]/15 text-[#2DD4BF] hover:bg-[#14B8A6]/25'
                : 'text-zinc-400 hover:bg-white/10 hover:text-zinc-100'}"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z" />
                <polyline points="17 21 17 13 7 13 7 21" />
                <polyline points="7 3 7 8 15 8" />
              </svg>
            </button>

            <!-- Save As -->
            <button
              type="button"
              disabled={busy}
              onclick={() => {
                promptName = savedSelectedProfile ? `${savedSelectedProfile.name} Copy` : '';
                inlinePrompt = 'save_as';
              }}
              data-tip="Save as new profile"
              aria-label="Save as new profile"
              class="fast-tip flex h-7 w-7 items-center justify-center rounded-md text-zinc-400 transition hover:bg-white/10 hover:text-zinc-100 disabled:cursor-not-allowed disabled:opacity-40"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <rect x="9" y="9" width="13" height="13" rx="2" ry="2" />
                <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
              </svg>
            </button>

            <!-- Rename -->
            <button
              type="button"
              disabled={busy || !savedSelectedProfile}
              onclick={() => {
                promptName = savedSelectedProfile?.name ?? '';
                inlinePrompt = 'rename';
              }}
              data-tip="Rename selected profile"
              aria-label="Rename profile"
              class="fast-tip flex h-7 w-7 items-center justify-center rounded-md text-zinc-400 transition hover:bg-white/10 hover:text-zinc-100 disabled:cursor-not-allowed disabled:opacity-35"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <path d="M12 20h9" />
                <path d="M16.5 3.5a2.121 2.121 0 0 1 3 3L7 19l-4 1 1-4L16.5 3.5z" />
              </svg>
            </button>

            <!-- Export ICC -->
            <button
              type="button"
              disabled={busy}
              onclick={handleExport}
              data-tip="Export ICC/ICM file"
              aria-label="Export ICC profile"
              class="fast-tip flex h-7 w-7 items-center justify-center rounded-md text-zinc-400 transition hover:bg-white/10 hover:text-zinc-100 disabled:cursor-not-allowed disabled:opacity-40"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
                <polyline points="7 10 12 15 17 10" />
                <line x1="12" y1="15" x2="12" y2="3" />
              </svg>
            </button>

            <div class="mx-0.5 h-4 w-px bg-white/10"></div>

            <!-- Delete -->
            <button
              type="button"
              disabled={busy || !savedSelectedProfile}
              onclick={() => (inlinePrompt = 'delete')}
              data-tip="Delete selected profile"
              aria-label="Delete profile"
              class="fast-tip flex h-7 w-7 items-center justify-center rounded-md text-zinc-400 transition hover:bg-red-500/15 hover:text-red-300 disabled:cursor-not-allowed disabled:opacity-35"
            >
              <svg class="h-3.5 w-3.5" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                <polyline points="3 6 5 6 21 6" />
                <path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" />
              </svg>
            </button>
          </div>
        </div>

        <div class="flex items-center gap-2 shrink-0 ml-auto">
          <button
            type="button"
            disabled={busy}
            onclick={handleRestore}
            class="fast-tip fast-tip-end rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-300 transition hover:bg-white/10 disabled:opacity-40"
            data-tip="Restore previous Windows ICC profile"
          >
            Restore Original
          </button>

          <button
            type="button"
            disabled={busy}
            onclick={handleApply}
            class="rounded-lg bg-[#14B8A6] px-3.5 py-1.5 text-xs font-semibold text-[#0B0C0F] transition hover:bg-[#2DD4BF] disabled:cursor-not-allowed disabled:opacity-50"
          >
            {busy ? 'Applying…' : 'Apply'}
          </button>
        </div>
      </div>

      {#if inlinePrompt === 'save_as' || inlinePrompt === 'rename'}
        <div class="flex flex-wrap items-center gap-2 rounded-lg border border-white/10 bg-[#0B0C0F] p-2.5">
          <input
            type="text"
            bind:value={promptName}
            placeholder={inlinePrompt === 'save_as' ? 'New profile name…' : 'Rename profile…'}
            onkeydown={(e) => {
              if (e.key === 'Enter') {
                inlinePrompt === 'save_as' ? confirmSaveAs() : confirmRename();
              } else if (e.key === 'Escape') {
                inlinePrompt = null;
              }
            }}
            class="flex-1 min-w-44 rounded-md border border-white/10 bg-[#151820] px-2.5 py-1 text-xs text-zinc-100 outline-none focus:border-[#14B8A6]"
          />
          <button
            type="button"
            onclick={() => (inlinePrompt === 'save_as' ? confirmSaveAs() : confirmRename())}
            class="rounded-md bg-[#14B8A6] px-3 py-1 text-xs font-semibold text-[#0B0C0F] hover:bg-[#2DD4BF]"
          >
            Confirm
          </button>
          <button
            type="button"
            onclick={() => (inlinePrompt = null)}
            class="rounded-md bg-white/5 px-2.5 py-1 text-xs text-zinc-300 hover:bg-white/10"
          >
            Cancel
          </button>
        </div>
      {:else if inlinePrompt === 'delete' && savedSelectedProfile}
        <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-200">
          <span>Delete saved profile <strong>{savedSelectedProfile.name}</strong>?</span>
          <div class="flex items-center gap-2">
            <button
              type="button"
              onclick={confirmDelete}
              class="rounded-md bg-red-500/30 px-2.5 py-1 font-medium text-red-100 hover:bg-red-500/40"
            >
              Confirm Delete
            </button>
            <button
              type="button"
              onclick={() => (inlinePrompt = null)}
              class="rounded-md bg-white/5 px-2.5 py-1 text-zinc-300 hover:bg-white/10"
            >
              Cancel
            </button>
          </div>
        </div>
      {/if}

      {#if feedback}
        <div
          class="rounded-lg border px-3 py-2 text-xs {feedback.kind === 'ok'
            ? 'border-emerald-500/30 bg-emerald-500/10 text-emerald-200'
            : 'border-red-500/30 bg-red-500/10 text-red-200'}"
        >
          {feedback.text}
        </div>
      {/if}
    </div>

    <!-- Adjustments + Live SVG Tone-Curve Preview -->
    <div class="grid gap-4 @lg:grid-cols-[1fr_270px]">
      <!-- Controls Column -->
      <div class="rounded-xl border border-white/7 bg-[#151820] p-4 space-y-5">
        <!-- HDR S-Curve -->
        <div class="flex items-center justify-between gap-4 {mode === 'sdr' ? 'opacity-45' : ''}">
          <div>
            <div class="flex items-center gap-2">
              <span class="text-sm font-medium text-zinc-200">HDR S-Curve</span>
              {#if mode === 'sdr'}
                <span class="rounded bg-white/10 px-1.5 py-0.5 text-[10px] text-zinc-400">
                  HDR only
                </span>
              {/if}
            </div>
            <p class="text-xs text-zinc-500">
              Deepens near-black shadows slightly and boosts upper midtones, adding more punch to the image.
            </p>
          </div>
          <Toggle
            checked={mode === 'hdr' && draft.hdr_s_curve}
            disabled={mode === 'sdr'}
            onchange={(v) => (draft.hdr_s_curve = v)}
          />
        </div>

        <div class="border-t border-white/7 pt-4">
          <div class="mb-2 flex items-center justify-between">
            <div>
              <div class="text-sm font-medium text-zinc-200">Midtone Boost</div>
              <p class="text-xs text-zinc-500">
                Lifts shadow/midtone luminance.
              </p>
            </div>
          </div>
          <div class="inline-flex rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5">
            {#each (['off', 'low', 'high'] as MidtoneBoost[]) as opt}
              <button
                type="button"
                onclick={() => (draft.midtone_boost = opt)}
                class="rounded-md px-4 py-1.5 text-xs font-medium capitalize transition {draft.midtone_boost ===
                opt
                  ? 'bg-[#14B8A6]/20 text-[#2DD4BF] ring-1 ring-[#14B8A6]/40'
                  : 'text-zinc-400 hover:text-zinc-200'}"
              >
                {opt}
              </button>
            {/each}
          </div>
        </div>

        <div class="border-t border-white/7 pt-4 space-y-2">
          <div class="flex items-center justify-between gap-3">
            <div>
              <div class="text-sm font-medium text-zinc-200">Shadow Lift</div>
              <p class="text-xs text-zinc-500">
                Adjusts lower-half gamma (&lt;50% signal) while preserving true black.
              </p>
            </div>
            <span class="min-w-14 shrink-0 rounded bg-white/5 px-2 py-0.5 text-center font-mono text-xs tabular-nums text-[#2DD4BF]">
              {draft.shadow_lift > 0 ? `+${draft.shadow_lift}` : draft.shadow_lift}
            </span>
          </div>
          <input
            type="range"
            min={-5}
            max={5}
            step={1}
            value={draft.shadow_lift}
            oninput={(e) => (draft.shadow_lift = Number((e.currentTarget as HTMLInputElement).value))}
            class="h-1.5 w-full cursor-pointer appearance-none rounded-lg bg-white/10"
          />
          <div class="flex justify-between text-[10px] text-zinc-500">
            <span>-5 (Darker)</span>
            <span>0 (Neutral)</span>
            <span>+5 (Lifted)</span>
          </div>
        </div>

        {#if mode === 'hdr'}
          <div class="border-t border-white/7 pt-4 space-y-2">
            <div class="flex items-center justify-between">
              <div>
                <div class="text-sm font-medium text-zinc-200">HDR Luminance Metadata</div>
                <p class="text-xs text-zinc-500">
                  Leave blank to auto-detect from Windows / EDID.
                </p>
              </div>
              {#if draft.min_nits_override !== null || draft.max_nits_override !== null}
                <button
                  type="button"
                  onclick={() => {
                    draft.min_nits_override = null;
                    draft.max_nits_override = null;
                  }}
                  class="text-xs text-zinc-400 hover:text-zinc-200"
                >
                  Clear
                </button>
              {/if}
            </div>
            <div class="grid grid-cols-2 gap-3 max-w-xs">
              <div>
                <label for="hdr-min-nits" class="mb-1 block text-[11px] text-zinc-400">
                  Min Nits
                </label>
                <input
                  id="hdr-min-nits"
                  type="number"
                  step="0.0001"
                  min="0"
                  max="10"
                  placeholder={colorInfo ? colorInfo.detected_min_nits.toFixed(4) : '0.0005'}
                  value={draft.min_nits_override ?? ''}
                  oninput={(e) => {
                    const raw = (e.currentTarget as HTMLInputElement).value.trim();
                    draft.min_nits_override = raw === '' ? null : Number(raw);
                  }}
                  class="w-full rounded-md border border-white/10 bg-[#0B0C0F] px-2.5 py-1.5 text-xs font-mono text-zinc-100 outline-none focus:border-[#14B8A6]"
                />
              </div>
              <div>
                <label for="hdr-max-nits" class="mb-1 block text-[11px] text-zinc-400">
                  Max Nits
                </label>
                <input
                  id="hdr-max-nits"
                  type="number"
                  step="1"
                  min="50"
                  max="10000"
                  placeholder={colorInfo ? String(Math.round(colorInfo.detected_max_nits)) : '1000'}
                  value={draft.max_nits_override ?? ''}
                  oninput={(e) => {
                    const raw = (e.currentTarget as HTMLInputElement).value.trim();
                    draft.max_nits_override = raw === '' ? null : Number(raw);
                  }}
                  class="w-full rounded-md border border-white/10 bg-[#0B0C0F] px-2.5 py-1.5 text-xs font-mono text-zinc-100 outline-none focus:border-[#14B8A6]"
                />
              </div>
            </div>
          </div>
        {/if}
      </div>

      <!-- Live SVG Tone-Curve Preview Column -->
      <div class="rounded-xl border border-white/7 bg-[#151820] p-4 flex flex-col justify-between">
        <div>
          <div class="mb-2 flex items-center justify-between">
            <span class="text-xs font-medium text-zinc-300">Tone Curve Preview</span>
            <span class="rounded bg-white/5 px-1.5 py-0.5 text-[10px] font-mono text-zinc-400">
              {mode.toUpperCase()}
            </span>
          </div>

          <svg
            viewBox="0 0 {SVG_SIZE} {SVG_SIZE}"
            class="w-full rounded-lg border border-white/7 bg-[#0B0C0F]"
          >
            <defs>
              <linearGradient id="curveFill" x1="0" y1="0" x2="0" y2="1">
                <stop
                  offset="0%"
                  stop-color={mode === 'hdr' ? '#F59E0B' : '#2DD4BF'}
                  stop-opacity="0.22"
                />
                <stop
                  offset="100%"
                  stop-color={mode === 'hdr' ? '#F59E0B' : '#2DD4BF'}
                  stop-opacity="0.0"
                />
              </linearGradient>
            </defs>

            <!-- Grid lines -->
            {#each [0, 0.25, 0.5, 0.75, 1] as t}
              {@const pos = SVG_PAD + t * PLOT_SIZE}
              <line
                x1={SVG_PAD}
                y1={pos}
                x2={SVG_PAD + PLOT_SIZE}
                y2={pos}
                stroke="rgba(255,255,255,0.06)"
                stroke-width="1"
              />
              <line
                x1={pos}
                y1={SVG_PAD}
                x2={pos}
                y2={SVG_PAD + PLOT_SIZE}
                stroke="rgba(255,255,255,0.06)"
                stroke-width="1"
              />
            {/each}

            <!-- 50% Shadow Lift ceiling marker -->
            <line
              x1={SVG_PAD + 0.5 * PLOT_SIZE}
              y1={SVG_PAD}
              x2={SVG_PAD + 0.5 * PLOT_SIZE}
              y2={SVG_PAD + PLOT_SIZE}
              stroke="rgba(255,255,255,0.16)"
              stroke-width="1"
              stroke-dasharray="3 3"
            />

            <!-- Identity diagonal -->
            <line
              x1={SVG_PAD}
              y1={SVG_PAD + PLOT_SIZE}
              x2={SVG_PAD + PLOT_SIZE}
              y2={SVG_PAD}
              stroke="rgba(255,255,255,0.2)"
              stroke-width="1"
              stroke-dasharray="4 4"
            />

            <!-- Curve fill + stroke -->
            <path d={curveAreaPath} fill="url(#curveFill)" />
            <path
              d={curvePath}
              fill="none"
              stroke={mode === 'hdr' ? '#F59E0B' : '#2DD4BF'}
              stroke-width="2.2"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </div>

        <div class="mt-3 grid grid-cols-2 gap-2 border-t border-white/7 pt-2.5 text-[11px]">
          <div>
            <div class="text-zinc-500">Peak Delta</div>
            <div class="font-mono font-medium text-zinc-200">{peakDeltaPct}</div>
          </div>
          <div>
            <div class="text-zinc-500">Shadow Gamma</div>
            <div class="font-mono font-medium text-zinc-200">{shadowGammaText}</div>
          </div>
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  .fast-tip {
    position: relative;
  }

  .fast-tip::after {
    content: attr(data-tip);
    position: absolute;
    bottom: calc(100% + 6px);
    left: 50%;
    transform: translateX(-50%) translateY(2px);
    background: #1a1e28;
    color: #e4e4e7;
    border: 1px solid rgba(255, 255, 255, 0.14);
    font-size: 11px;
    font-weight: 500;
    line-height: 1.2;
    padding: 4px 8px;
    border-radius: 6px;
    white-space: nowrap;
    pointer-events: none;
    visibility: hidden;
    opacity: 0;
    z-index: 30;
    box-shadow: 0 6px 16px rgba(0, 0, 0, 0.45);
    transition: opacity 75ms ease, transform 75ms ease, visibility 0s linear 75ms;
  }

  .fast-tip:hover::after,
  .fast-tip:focus-visible::after {
    visibility: visible;
    opacity: 1;
    transform: translateX(-50%) translateY(0);
    transition: opacity 100ms ease 80ms, transform 100ms ease 80ms, visibility 0s linear 80ms;
  }

  .fast-tip-end::after {
    left: auto;
    right: 0;
    transform: translateY(2px);
  }

  .fast-tip-end:hover::after,
  .fast-tip-end:focus-visible::after {
    transform: translateY(0);
  }
</style>
