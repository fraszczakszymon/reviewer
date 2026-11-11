import { Menu, MenuItem } from "@tauri-apps/api/menu";
import { getCurrentWindow } from "@tauri-apps/api/window";

/**
 * Tauri's default macOS menu binds ⌘W to "Close Window", which fires before the page sees the
 * key. Replace it with "Close Tab" (same accelerator): it closes the active tab, or the window
 * when no tab is active. Built from JS so the Rust shell stays untouched; failures are ignored
 * (outside Tauri, or a menu layout we don't recognise), leaving the default menu in place.
 */
export async function installCloseTabMenu(onClose: () => boolean): Promise<void> {
  try {
    const menu = await Menu.default();
    for (const entry of await menu.items()) {
      if (!("items" in entry)) continue;
      for (const item of await entry.items()) {
        if (!("text" in item) || (await item.text()) !== "Close Window") continue;
        await entry.remove(item);
        await entry.append(
          await MenuItem.new({
            text: "Close Tab",
            accelerator: "CmdOrCtrl+W",
            action: () => {
              if (!onClose()) void getCurrentWindow().close();
            },
          }),
        );
        await menu.setAsAppMenu();
        return;
      }
    }
  } catch {
    // Keep the default menu.
  }
}
