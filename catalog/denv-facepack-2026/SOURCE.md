# deNv Facepack 2026

- Author: deNv. Page dated 2026-10-26. Archive `PES 2021 Facepack 2026 1.0 by deNv.rar`.
- URL: https://www.pesmodding.com/2026/10/pes-2021-facepack-2026-10-by-denv.html
- Type: livecpk (faces). FL27: **claimed** (the page title names PES 2021 only).
- Releases: [releases.toml](releases.toml). 1.0 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Copy the numbered face folders to `livecpk\Faces\Asset\model\character\face\real` and add
> `cpk.root = ".\livecpk\faces"`
> if it is not there. The page also describes packing them as a CPK; that way is not used here.

## Mapping

- The archive has the face in a ready `Sider/` root: it goes to `@livecpk/Sider/` as is, with its own `cpk_root` line.
- `Sider` is the folder name in every deNv archive seen so far, so the packs share that root.

## Import

```sh
fl-modman import "PES 2021 Facepack 2026 1.0 by deNv.rar"
```
