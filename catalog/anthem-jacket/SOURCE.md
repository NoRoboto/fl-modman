# Anthem Jacket

- Author: Rul's (Ruls). Page dated 2026-10-10. Archive `Mod Anthem Jacket By Ruls V2.0 - PES2021.zip`.
- URL: https://www.pesmodding.com/2026/10/anthem-jacket-mod-for-pes-2021-sider.html
- Type: livecpk + Lua module + DLL. FL27: **claimed** (the page title names PES 2021 only;
  the steps name the `SiderAddons` folder).
- Releases: [releases.toml](releases.toml). 2.0 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Copy the contents to `SiderAddons\` and add `lua.module = "anthem_jacket.lua"` after the kit modules. Needs
> `lua.enabled`, `luajit.ext.enabled` and `match-stats.enabled` at 1. Team colours are text files in
> `content\anthem-jacket\tim`.

## Mapping

- `livecpk/Anthem_Jacket/` to `@livecpk/`, `modules/` to `@modules/`, `content/` to `@sider/content/`;
  one `cpk_root` and
  one `lua_module` line.
- The page speaks of two zips and 144 collar files; this archive has the 144.
- The module runs native code (`modules/anthem_jacket.dll`).

## Import

```sh
fl-modman import "Mod Anthem Jacket By Ruls V2.0 - PES2021.zip"
```
