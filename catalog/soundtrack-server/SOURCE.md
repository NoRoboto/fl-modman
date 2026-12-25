# Soundtrack Server

- Author: MarcoIacovelli02. Page dated 2026-12-14. Archive `SoundtrackServer_v10.0.rar`.
- URL: https://www.pesmodding.com/2026/12/soundtrack-server-v10-radio-server-v1.html
- Type: livecpk + Lua module. FL27: **claimed** (the title names Football Life 2026).
- Releases: [releases.toml](releases.toml). 10.0 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Standalone SoundtrackServer (option 2 of the page): copy the folders to `SiderAddons`, add
> `cpk.root = ".\livecpk\SoundtrackServer"` above the other roots and `lua.module = "SoundtrackServer.lua"`. Needs Sider
> 7.3.3 or later and `luajit.ext.enabled = 1`.

## Mapping

- The three folders go to `@livecpk/`, `@modules/` and `@sider/content/`, with those two lines; new roots go first.
- The music packs are separate downloads on the same page and are not part of this entry. Nor are the RadioServer and
  Merged versions, which need the author's installer.

## Import

```sh
fl-modman import "SoundtrackServer_v10.0.rar"
```
