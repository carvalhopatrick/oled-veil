<script lang="ts">
  interface Props {
    checked: boolean;
    disabled?: boolean;
    onchange: (value: boolean) => void;
  }
  let { checked, disabled = false, onchange }: Props = $props();
</script>

<button
  type="button"
  role="switch"
  aria-checked={checked}
  aria-label="Toggle"
  {disabled}
  onclick={() => !disabled && onchange(!checked)}
  class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border transition-colors duration-150 focus:outline-none focus-visible:ring-2 focus-visible:ring-[#14B8A6] disabled:cursor-not-allowed disabled:opacity-40 {checked
    ? 'border-[#14B8A6] bg-[#14B8A6]'
    : 'border-white/15 bg-white/10'}"
>
  <span
    class="pointer-events-none inline-block h-3.5 w-3.5 transform rounded-full bg-white shadow transition-transform duration-150 {checked
      ? 'translate-x-4'
      : 'translate-x-0.5'}"
  ></span>
</button>
