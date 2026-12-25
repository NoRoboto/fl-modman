# RealAddedTime

- Author: not named on the page (posted by "Moderator" / G. Leroy). Page dated 2026-11-24. Archive `RealAddedTime_v3.2.zip`.
- URL: https://www.pesmodding.com/2026/11/pes-2021-sp-football-life-202627.html
- Type: Lua module. FL27: **claimed** (the title names SP Football Life 2026/27).
- Releases: [releases.toml](releases.toml). 3.2 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Copy `RealAddedTime.lua` to `SiderAddons\modules\`, add `lua.module = "RealAddedTime.lua"`. `sider.ini` needs
> `luajit.ext.enabled = 1` and `match-stats.enabled = 1`.

## Mapping

- The two files of the archive go to `@modules/`, one `lua_module` line.
- `install.ps1` is copied with them and never run; fl-modman writes the `sider.ini` line itself.

## Import

```sh
fl-modman import "RealAddedTime_v3.2.zip"
```
