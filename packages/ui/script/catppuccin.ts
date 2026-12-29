#!/usr/bin/env bun

import { CATPPUCCIN_FLAVOR_NAMES, createCatppuccinDesktopTheme } from "../src/theme/catppuccin"

const check = process.argv.includes("--check")

const files = CATPPUCCIN_FLAVOR_NAMES.map((flavor) => ({
  path: new URL(`../src/theme/themes/catppuccin-${flavor}.json`, import.meta.url),
  content: `${JSON.stringify(createCatppuccinDesktopTheme(flavor), null, 2)}\n`,
}))

const changed = (
  await Promise.all(
    files.map(async (file) => {
      const current = (await Bun.file(file.path).exists()) ? await Bun.file(file.path).text() : ""

      if (current === file.content) return null

      if (check) return file.path.pathname
      await Bun.write(file.path, file.content)

      return file.path.pathname
    }),
  )
).filter((file): file is string => file !== null)

if (changed.length === 0) {
  console.log("Desktop Catppuccin themes already synced")
  process.exit(0)
}

if (check) {
  console.error("Desktop Catppuccin themes are out of sync:")

  for (const file of changed) console.error(`- ${file}`)
  process.exit(1)
}

console.log("Updated desktop Catppuccin themes:")

for (const file of changed) console.log(`- ${file}`)
