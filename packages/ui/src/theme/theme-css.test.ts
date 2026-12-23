import { describe, expect, test } from "bun:test"
import { CATPPUCCIN_FLAVOR_NAMES, CATPPUCCIN_FLAVORS } from "./catppuccin"
import type { DesktopTheme } from "./types"
import { themeCacheCss } from "./theme-css"

describe("theme CSS cache", () => {
  test("caches complete native v2 CSS for locked Catppuccin themes", async () => {
    for (const flavor of CATPPUCCIN_FLAVOR_NAMES) {
      const id = `catppuccin-${flavor}`
      // SAFETY: Checked-in theme JSON files under ./themes are generated and validated as DesktopTheme fixtures.
      const theme = (await Bun.file(new URL(`./themes/${id}.json`, import.meta.url)).json()) as DesktopTheme
      const cached = themeCacheCss(theme, id)

      if (flavor === "frappe") {
        expect(cached.light).not.toBe(cached.dark)
        expect(cached.light).toContain(`--v2-border-border-focus: ${CATPPUCCIN_FLAVORS.latte.swatches.lavender};`)
        expect(cached.dark).toContain(`--v2-border-border-focus: ${CATPPUCCIN_FLAVORS.frappe.swatches.lavender};`)
      } else {
        expect(cached.light).toBe(cached.dark)
        expect(cached.light).toContain(`--v2-border-border-focus: ${CATPPUCCIN_FLAVORS[flavor].swatches.lavender};`)
      }
      expect(cached.light).toContain("--v2-overlay-simple-overlay-hover:")
    }
  })
})
