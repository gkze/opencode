import { expect, test } from "bun:test"
import { mkdtemp, rm } from "node:fs/promises"
import os from "node:os"
import path from "node:path"

async function runForkUpgrade(args: string[]) {
  const root = await mkdtemp(path.join(os.tmpdir(), "fork-updater-"))
  try {
    const child = Bun.spawn(
      [
        process.execPath,
        "--define",
        "OPENCODE_FORK=true",
        "--define",
        'OPENCODE_CHANNEL="dev"',
        "src/index.ts",
        "upgrade",
        ...args,
      ],
      {
        cwd: path.join(import.meta.dir, ".."),
        env: {
          ...process.env,
          OPENCODE_TEST_HOME: root,
          XDG_CONFIG_HOME: path.join(root, "config"),
          XDG_DATA_HOME: path.join(root, "data"),
          XDG_STATE_HOME: path.join(root, "state"),
          XDG_CACHE_HOME: path.join(root, "cache"),
        },
        stdout: "pipe",
        stderr: "pipe",
      },
    )
    const output = (await new Response(child.stdout).text()) + (await new Response(child.stderr).text())
    return { exitCode: await child.exited, output }
  } finally {
    await rm(root, { recursive: true, force: true })
  }
}

test.each(["npm", "winget"] as const)("fork CLI rejects explicit upstream upgrades via %s", async (method) => {
  const result = await runForkUpgrade(["2.0.26", "--method", method])
  expect(result.exitCode).not.toBe(0)
  expect(result.output).toContain("Upstream updates are disabled for this build")
  expect(result.output).toContain("github.com/gkze/opencode/releases")
}, 30_000)

test("fork CLI rejects upgrade without --method with fork guidance", async () => {
  const result = await runForkUpgrade([])
  expect(result.exitCode).not.toBe(0)
  expect(result.output).toContain("Upstream updates are disabled for this build")
  expect(result.output).toContain("github.com/gkze/opencode/releases")
  expect(result.output).not.toContain("Could not detect the installation method")
}, 30_000)
