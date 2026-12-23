# Bundesliga 2027 Facepack Vol.1

- Author: Pudd. Page dated 2026-12-01. Archive `Bundesliga_Facepack_Vol.1.rar`.
- URL: https://www.pesmodding.com/2026/12/pes-2021-bundesliga-2027-facepack-vol1.html
- Type: faces. FL27: **claimed** (the page title names PES 2021 only).
- Releases: [releases.toml](releases.toml). 2026-12-01 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Copy the numbered face folders to `livecpk\Faces\Asset\model\character\face\real` and add
> `cpk.root = ".\livecpk\faces"`
> if it is not there. The page also describes packing them as a CPK; that way is not used here.

## Mapping

- The numbered folders go to the shared `Faces` root, one `cpk_root` line.
- A lower mod in the list wins for the same player.
- The archive has one folder per player around the numbered ones; those names are not installed.

## Import

```sh
fl-modman import "Bundesliga_Facepack_Vol.1.rar"
```
