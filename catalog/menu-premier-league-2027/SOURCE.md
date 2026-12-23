# Premier League Menu 2026/2027

- Author: Diyaad. Page dated 2026-10-26. Archive `Menu Premier League.rar`.
- URL: https://www.pesmodding.com/2026/10/pes-2021-premier-league-menu-20262027.html
- Type: livecpk + Lua module. FL27: **claimed** (the page title names PES 2021 only).
- Releases: [releases.toml](releases.toml). 2026-10-26 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Needs CommonLib as the first module. Copy `content`, `livecpk` and `modules` to the Sider folder, add the roots
> `.\livecpk\Menu Premier League` and `.\livecpk\UIColors`, and `lua.module = "UIColors.lua"`.

## Mapping

- The folders go to `@livecpk/`, `@modules/` and `@sider/content/`, with those three lines. FL27 already loads
  CommonLib first.
- `UIColors` is shared with the other Diyaad menus (see `menu-barcelona-2027`): enable one menu.

## Import

```sh
fl-modman import "Menu Premier League.rar"
```
