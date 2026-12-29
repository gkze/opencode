import { catppuccinTerminalTheme } from "@opencode/ui/theme/catppuccin-terminal"
import latte from "./assets/catppuccin-latte.json" with { type: "json" }
import frappe from "./assets/catppuccin-frappe.json" with { type: "json" }
import macchiato from "./assets/catppuccin-macchiato.json" with { type: "json" }
import mocha from "./assets/catppuccin-mocha.json" with { type: "json" }

export const CATPPUCCIN_THEMES = {
  "catppuccin-latte": latte,
  "catppuccin-frappe": frappe,
  "catppuccin-macchiato": macchiato,
  "catppuccin-mocha": mocha,
  // Existing configs retain their light/dark selection without retaining the obsolete palette.
  catppuccin: { base: mocha.base, light: { ...latte.base, ...latte.light }, dark: mocha.dark },
}

const ansi = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"] as const
const ansiBright = [
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const

/** Catppuccin's official ANSI palette, or undefined when `source` isn't the bundled theme `name`. */
export function catppuccinTerminalPalette(name: string, mode: "dark" | "light", source: unknown) {
  // A custom theme file can replace a bundled name with its own tokens.
  if (!Object.entries(CATPPUCCIN_THEMES).some(([id, theme]) => id === name && theme === source)) return
  const colors = catppuccinTerminalTheme(name, mode)
  if (!colors) return
  return Buffer.from(
    [...ansi, ...ansiBright]
      .map((key, index) => `\x1b]4;${index};${colors[key]}\x1b\\`)
      .concat(
        `\x1b]10;${colors.foreground}\x1b\\`,
        `\x1b]11;${colors.background}\x1b\\`,
        `\x1b]12;${colors.cursor}\x1b\\`,
      )
      .join(""),
  )
}
