<script lang="ts">
  import type { MenuModel, ShellEvent } from "../../../contract.ts";
  import { invoke, showNotice } from "../../lib/bridge.svelte.ts";
  import WindowControl from "../../components/WindowControl.svelte";

  async function openMenu(event: MouseEvent) {
    const button = event.currentTarget as HTMLButtonElement;
    try {
      const menu = await invoke<MenuModel | null>("perry_menu", {});
      if (!button.isConnected) return;
      if (!menu) {
        showNotice("I couldn’t open the menu. Try again.");
        return;
      }
      const items: MenuModel["items"] = [];
      for (const item of menu.items) {
        if (item.kind === "action") {
          const { type } = JSON.parse(item.id) as ShellEvent;
          if (type === "open_hotkey" || type === "type_gesture" || type === "open_settings") continue;
        } else if (items.at(-1)?.kind !== "action") continue;
        items.push(item);
      }
      const { left, bottom } = button.getBoundingClientRect();
      await invoke("perry_popup_menu", { model: { items }, x: left, y: bottom + 4 });
    } catch (error) {
      console.error("perry: menu failed", error);
      showNotice("I couldn’t open the menu. Try again.");
    }
  }
</script>

<WindowControl icon="ellipsis" label="More" aria-haspopup="menu" onclick={openMenu} />
