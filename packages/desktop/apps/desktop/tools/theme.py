#!/usr/bin/env python3
"""Regenerates assets/theme.json from @opencode/ui's v2 tokens.

usage: tools/theme.py <opencode>/packages/ui/src/styles/tokens > assets/theme.json

Palette entries come from colors.css; light and dark tokens from the explicit
[data-color-scheme] blocks in theme.css. Tokens that are not plain colours
(shadows, rgba(), color-mix()) are skipped; the app spells those out.

SHELL is the desktop's own neutral palette, laid over those tokens.
"""
import json
import re
import sys
from pathlib import Path

SHELL = {
    "light": {
        "background-bg-accent": "#1680f3ff",
        "background-bg-base": "#ffffffff",
        "background-bg-button-neutral": "#ffffffff",
        "background-bg-contrast": "#1c1c1cff",
        "background-bg-deep": "#fcfcfcff",
        "background-bg-icon-button-contrast": "#1c1c1cff",
        "background-bg-inverse": "#1c1c1cff",
        "background-bg-layer-01": "#fcfcfcff",
        "background-bg-layer-02": "#f5f5f5ff",
        "background-bg-layer-03": "#edededff",
        "background-bg-layer-04": "#e0e0e0ff",
        "border-border-base": "#1c1c1c14",
        "border-border-focus": "#1680f3ff",
        "border-border-inverse": "#1c1c1cff",
        "border-border-muted": "#1c1c1c0f",
        "border-border-strong": "#1c1c1c1a",
        "icon-icon-accent": "#1680f3ff",
        "icon-icon-accent-hover": "#0f6bd6ff",
        "icon-icon-base": "#1c1c1cff",
        "icon-icon-contrast": "#ffffffff",
        "icon-icon-faint": "#8c8c8cff",
        "icon-icon-inverse": "#ffffffff",
        "icon-icon-muted": "#5c5c5cff",
        "overlay-simple-overlay-hover": "#1c1c1c0a",
        "overlay-simple-overlay-pressed": "#1c1c1c12",
        "state-fg-danger": "#d93025ff",
        "state-fg-info": "#1680f3ff",
        "state-fg-success": "#16803cff",
        "state-fg-warning": "#a46701ff",
        "text-text-accent": "#1680f3ff",
        "text-text-accent-hover": "#0f6bd6ff",
        "text-text-base": "#1c1c1cff",
        "text-text-contrast": "#ffffffff",
        "text-text-faint": "#8c8c8cff",
        "text-text-inverse": "#ffffffff",
        "text-text-muted": "#5c5c5cff",
    },
    "dark": {
        "background-bg-accent": "#71aeffff",
        "background-bg-base": "#191919ff",
        "background-bg-button-neutral": "#f5f5f50f",
        "background-bg-contrast": "#f5f5f5ff",
        "background-bg-deep": "#141414ff",
        "background-bg-icon-button-contrast": "#f5f5f5ff",
        "background-bg-inverse": "#f5f5f5ff",
        "background-bg-layer-01": "#1e1e1eff",
        "background-bg-layer-02": "#232323ff",
        "background-bg-layer-03": "#2a2a2aff",
        "background-bg-layer-04": "#343434ff",
        "border-border-base": "#f5f5f514",
        "border-border-focus": "#71aeffff",
        "border-border-inverse": "#f5f5f5ff",
        "border-border-muted": "#f5f5f50f",
        "border-border-strong": "#f5f5f51a",
        "icon-icon-accent": "#71aeffff",
        "icon-icon-accent-hover": "#8ec0ffff",
        "icon-icon-base": "#f5f5f5ff",
        "icon-icon-contrast": "#141414ff",
        "icon-icon-faint": "#f5f5f59e",
        "icon-icon-inverse": "#141414ff",
        "icon-icon-muted": "#f5f5f5bd",
        "overlay-simple-overlay-hover": "#f5f5f50d",
        "overlay-simple-overlay-pressed": "#f5f5f517",
        "state-fg-danger": "#ff6161ff",
        "state-fg-info": "#71aeffff",
        "state-fg-success": "#41cb7eff",
        "state-fg-warning": "#e0b05cff",
        "text-text-accent": "#71aeffff",
        "text-text-accent-hover": "#8ec0ffff",
        "text-text-base": "#f5f5f5ff",
        "text-text-contrast": "#141414ff",
        "text-text-faint": "#f5f5f59e",
        "text-text-inverse": "#141414ff",
        "text-text-muted": "#f5f5f5bd",
    },
}

root = Path(sys.argv[1])
colors = (root / "colors.css").read_text()
theme = (root / "theme.css").read_text()

decl = re.compile(r"--v2-([a-z0-9-]+):\s*([^;]+);")
palette = {k: v.strip() for k, v in decl.findall(colors)}


def block(selector):
    start = theme.index(selector)
    depth, i = 0, theme.index("{", start)
    for j in range(i, len(theme)):
        depth += {"{": 1, "}": -1}.get(theme[j], 0)
        if depth == 0:
            return theme[i + 1 : j]
    raise SystemExit(f"unclosed {selector}")


def tokens(src):
    raw = {k: " ".join(v.split()) for k, v in decl.findall(src)}
    out = {}
    for k in raw:
        v, seen = raw[k], set()
        while (m := re.fullmatch(r"var\(--v2-([a-z0-9-]+)\)", v)) and m.group(1) not in seen:
            seen.add(m.group(1))
            name = m.group(1)
            if name in palette:
                v = name
                break
            v = raw.get(name, v)
        if v in palette or re.fullmatch(r"#[0-9a-fA-F]{3,8}", v):
            out[k] = v
    return out


light = tokens(block('[data-color-scheme="light"]'))
dark = tokens(block('[data-color-scheme="dark"]'))
# Fixed tokens (avatars) live only in :root.
fixed = tokens(theme[: theme.index("/* OS preference fallback")])
for k, v in fixed.items():
    if k.startswith("avatar-"):
        light.setdefault(k, v)
        dark.setdefault(k, v)

for mode, out in (("light", light), ("dark", dark)):
    if unknown := SHELL[mode].keys() - out.keys():
        raise SystemExit(f"{mode} tokens the design system no longer has: {sorted(unknown)}")
    out.update(SHELL[mode])

json.dump(
    {
        "name": "OpenCode",
        "blend": {"mode": "srgb", "over": "background-bg-base"},
        "palette": palette,
        "light": dict(sorted(light.items())),
        "dark": dict(sorted(dark.items())),
        "numbers": {"radius-panel": 10, "radius-row": 6, "inset-shell": 8, "container-session": 744},
    },
    sys.stdout,
    indent=1,
)
print()
