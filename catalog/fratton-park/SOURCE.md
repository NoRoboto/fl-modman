# Fratton Park (Portsmouth)

- Author: Tom (archive name: TCSSkin). Page dated 2026-11-05. Archive `Fratton Park 25-26 by TCSSkin.7z`.
- URL: https://www.pesmodding.com/2026/11/pes-2021-fratton-park-portsmouth-fc.html
- Type: stadium. FL27: **claimed** (the page gives the SP Football Life team id).
- Releases: [releases.toml](releases.toml). 2026-11-05 is recognised by its SHA-256, so it imports with no flags.

## Original instructions (brief)

> Copy the stadium folder to the Stadium-Server folder and add to `map_teams.txt`:
> `4365, 075, Fratton Park, Fratton Park # Portsmouth FC`.

## Mapping

- Stadium folder to `@stadiums/`, one `map_teams` row for team 4365 (Portsmouth) with the author's slot 075. The row
  replaces the team's other rows.

## Import

```sh
fl-modman import "Fratton Park 25-26 by TCSSkin.7z"
```
