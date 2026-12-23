# Broadcast Lineup LITE

- Author: Kris1982 (post by G. Leroy). Page dated 2026-12-02. Archive `Broadcast_Lineup_LITE_1.0.zip`.
- URL: https://www.pesmodding.com/2026/12/broadcast-lineup-lite-10-for-football.html
- Type: Lua module + DLL. FL27: **claimed** (the title names Football Life 26 and 27).
- Releases: [releases.toml](releases.toml). 1.0 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Merge the `SiderAddons` folder into the game folder and add `lua.module = "lineupcards.lua"`.

## Mapping

- `modules/` to `@modules/`, `content/lineup/` to `@sider/content/`, one `lua_module` line.
- The module runs native code (`content/lineup/lineup_dx.dll`).

## Import

```sh
fl-modman import "Broadcast_Lineup_LITE_1.0.zip"
```
