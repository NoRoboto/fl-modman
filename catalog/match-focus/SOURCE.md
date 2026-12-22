# Match Focus 2.1.17

- Author: Kris1982. Archive `MatchFocus_v2.1.17.zip` (2026-11-24, sha256
  `0695ab2d29646e5aecf98cedb2331d5bfea8307281856f814df8a8232e5d25d4`).
- Page: https://www.patreon.com/kris_1982_modding (free posts; newer builds may reach paid members first).
- Download: from the author's page (no direct link kept here).
- Type: Lua module + DLL (`bodycam_dx.dll` hooks the game's Present call for the REC look and the card HUD).
  FL27: **claimed** (made for SP Football Life 2027).

## Original instructions (brief)

> Extract the ZIP into the game root. In `sider.ini`: `lua.enabled = 1`, `luajit.ext.enabled = 1`, and
> `lua.module = "MatchFocus.lua"` after `lib\nesalib.lua`; after `offside.lua` and `goalreplay.lua` when
> those are used. Needs nesalib (FL27 ships it). Restart the game after installing (the DLL loads at start).

## Mapping

- `MatchFocus.lua` + `MatchFocus.ini` to `@modules/`, one `lua_module` line (FL27 loads nesalib first).
- `content/bodycam/` to `@sider/content/bodycam/`.
- `README.md` is not installed. Files the module writes at run time (`MatchFocus.cache`, `MatchFocus.patches`,
  `MatchFocus_players.cache`) are not fl-modman's: delete `MatchFocus.cache` by hand after a game patch.
- Keep Match Focus below Offside VAR and Goal Replay in the list, so its `lua.module` line comes after theirs.
- `luajit.ext.enabled = 1` is a `sider.ini` setting fl-modman does not change: check it is on (Offside VAR needs
  it too).

## Import

The `--root` is the archive's top folder, which carries the version; the manifest does not, so it fits the
next build with the same layout.

```sh
fl-modman import MatchFocus_v2.1.17.zip --root MatchFocus_v2.1.17 --type loose --manifest catalog/match-focus/mod.toml
```
