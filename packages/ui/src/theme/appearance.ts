const lockedModes = new Map<string, "light" | "dark">([
  ["catppuccin-latte", "light"],
  ["catppuccin-macchiato", "dark"],
  ["catppuccin-mocha", "dark"],
])

/** The one mode a flavor paints in, whatever the color scheme says; undefined follows the scheme. */
export const themeAppearanceMode = (themeId: string) => lockedModes.get(themeId)

const flavors = ["latte", "frappe", "macchiato", "mocha"]

/** Sorts ids by name, with Catppuccin's flavors from lightest to darkest. */
export const compareThemeIds = (a: string, b: string) =>
  sortKey(a).localeCompare(sortKey(b), undefined, { sensitivity: "base" })

function sortKey(id: string) {
  const index = flavors.findIndex((flavor) => id === `catppuccin-${flavor}`)

  return index === -1 ? id : `catppuccin-${index}`
}
