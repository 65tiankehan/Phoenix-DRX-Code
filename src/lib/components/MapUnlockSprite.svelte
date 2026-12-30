<script lang="ts">
  // 地图解锁的图标与地图线稿取自已确认稿图；内联同一份 sprite，颜色随主题 token 继承。
</script>

<svg class="mu-sprite" aria-hidden="true" focusable="false">
  <symbol id="mu-ico-user" viewBox="0 0 24 24"><circle cx="12" cy="8" r="4"/><path d="M4.5 21c.4-4.2 3.3-6.5 7.5-6.5s7.1 2.3 7.5 6.5"/></symbol>
  <symbol id="mu-ico-map" viewBox="0 0 24 24"><path d="M3.5 6.5 9 4l6 2.5L20.5 4v13.5L15 20l-6-2.5L3.5 20zM9 4v13.5M15 6.5V20"/><circle cx="12" cy="12" r="1.6"/></symbol>
  <symbol id="mu-ico-expand" viewBox="0 0 24 24"><path d="m12 3 9 4.5-9 4.5-9-4.5zM3 12l9 4.5 9-4.5M3 16.5 12 21l9-4.5"/></symbol>
  <symbol id="mu-ico-x" viewBox="0 0 24 24"><path d="m6 6 12 12M18 6 6 18"/></symbol>
  <symbol id="mu-ico-key" viewBox="0 0 24 24"><circle cx="8" cy="15" r="4"/><path d="m11.2 11.8 8.3-8.3M16 7l3 3M13.5 9.5l2 2"/></symbol>
  <symbol id="mu-ico-undo" viewBox="0 0 24 24"><path d="M8.5 7 4 11.5 8.5 16M4 11.5h9.5a5 5 0 0 1 5 5V18"/></symbol>
  <symbol id="mu-ico-check" viewBox="0 0 24 24"><path d="m5 12 4.5 4.5L19 6.5"/></symbol>
  <symbol id="mu-ico-lock" viewBox="0 0 24 24"><rect x="5" y="10" width="14" height="10" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/></symbol>
  <symbol id="mu-ico-shield" viewBox="0 0 24 24"><path d="M12 3 4.5 6v5.5c0 4.6 3 7.8 7.5 9.5 4.5-1.7 7.5-4.9 7.5-9.5V6z"/><path d="m8.5 12 2.5 2.5 4.5-5"/></symbol>
  <symbol id="mu-ico-info" viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.3v.3"/></symbol>
  <symbol id="mu-ico-server" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="7" rx="2"/><rect x="4" y="13" width="16" height="7" rx="2"/><path d="M8 7.5h.01M8 16.5h.01M12 7.5h4M12 16.5h4"/></symbol>
  <symbol id="mu-ico-restart" viewBox="0 0 24 24"><path d="M4 12a8 8 0 1 0 2.3-5.6L4 8.7M4 4v4.7h4.7"/></symbol>
  <symbol id="mu-ico-arrow-right" viewBox="0 0 24 24"><path d="M5 12h14m-5-5 5 5-5 5"/></symbol>
  <symbol id="mu-art-ground" viewBox="0 0 120 120"><path d="M22 38V24h14M84 24h14v14M98 82v14H84M36 96H22V82"/><circle cx="60" cy="60" r="18"/><path d="M60 34v12M60 74v12M34 60h12M74 60h12"/><circle cx="60" cy="60" r="3"/></symbol>
  <symbol id="mu-art-interchange" viewBox="0 0 120 120"><path d="M60 60c-24 0-24-28 0-28s24 28 0 28Zm0 0c0-24 28-24 28 0s-28 24-28 0Zm0 0c24 0 24 28 0 28s-24-28 0-28Zm0 0c0 24-28 24-28 0s28-24 28 0Z"/><path d="M12 60h20M88 60h20M60 12v20M60 88v20"/></symbol>
  <symbol id="mu-art-customs" viewBox="0 0 120 120"><path d="M18 72h84v22H18zM26 58h68v14H26z"/><path d="M32 72v22M44 72v22M56 72v22M68 72v22M80 72v22M92 72v22M38 58v14M52 58v14M66 58v14M80 58v14M92 58v14"/><path d="M10 106c18-10 34 10 52 0s34 10 48 0"/></symbol>
  <symbol id="mu-art-factory" viewBox="0 0 120 120"><path d="M14 98h92M24 98V58l23 13V58l23 13V58l23 13v27M88 58V24h12v47M100 36h8v10"/><path d="M38 80h10v18M60 80h10v18"/></symbol>
  <symbol id="mu-art-woods" viewBox="0 0 120 120"><path d="M28 76 44 36l16 40M20 76h48M44 84v14M62 88V52l18 36M54 88h44M80 92v12M92 64 105 92M82 92h42"/><path d="M14 108c18-8 34 8 52 0s28 6 42-2"/></symbol>
  <symbol id="mu-art-shoreline" viewBox="0 0 120 120"><circle cx="82" cy="38" r="13"/><path d="M82 14v6M82 56v5M106 38h-6M64 38h-6M99 21l-5 5M65 55l5-5M99 55l-5-5M10 72c12-8 22 8 34 0s22 8 34 0 22 8 32 0M10 89c12-8 22 8 34 0s22 8 34 0 22 8 32 0M10 106c12-8 22 8 34 0s22 8 34 0 22 8 32 0"/></symbol>
  <symbol id="mu-art-lighthouse" viewBox="0 0 120 120"><path d="M48 96h28l-5-52H53zM54 70h16M57 56h10M46 44h32M60 44V22M52 30l-12-8M68 30l12-8M46 100c8-7 16 7 24 0s16 5 26-1"/></symbol>
  <symbol id="mu-art-reserve" viewBox="0 0 120 120"><path d="M20 96V72a14 14 0 0 1 28 0v24zM56 96V72a14 14 0 0 1 28 0v24zM26 80h16M62 80h16M16 96h72"/><circle cx="92" cy="38" r="14"/><path d="M92 18v-6M104 26l6-6M108 38h6M92 52v4"/></symbol>
  <symbol id="mu-art-lab" viewBox="0 0 120 120"><path d="M60 18 96 39v42L60 102 24 81V39z"/><circle cx="60" cy="60" r="11"/><path d="M60 49V34M69 55l14-8M69 65l14 8M60 71v15M51 65l-14 8M51 55l-14-8"/></symbol>
  <symbol id="mu-art-streets" viewBox="0 0 120 120"><path d="M14 98h92M24 98V48h28v50M30 58h16M30 70h16M30 82h16M62 98V26h30v72M69 38h16M69 52h16M69 66h16M69 80h16M14 98h16M52 98h10"/></symbol>
  <symbol id="mu-art-icebreaker" viewBox="0 0 120 120"><path d="M14 80h92l-12 20H28zM24 80V68h70v12M60 68V24M60 30l28 14H60M60 42l-22 10"/><path d="M8 108c14-8 26 8 40 0s26 8 40 0 20 6 28 1"/></symbol>
</svg>

<style>
  .mu-sprite { position: absolute; width: 0; height: 0; overflow: hidden; pointer-events: none; }
</style>
