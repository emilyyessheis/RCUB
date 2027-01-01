# Hotfixes and update channels

RCUB updates come in two channels, chosen in config
(`"update_channel": "stable" | "fast"`, default `stable`;
`.update` asks on first use, `.updatecfg` switches).

| | Fast | Stable |
|---|---|---|
| Python hotfix (compats/sidecar) | immediately from the `hotfixes` branch | after promotion |
| Core fix | pre-release binary immediately | same binary once it becomes latest |

## Hotfix branch layout

Branch `hotfixes` in `emilyyessheis/RCUB` carries only the
Python part plus the manifest:

```
hotfixes.json
sidecar.py                  (optional, replaces .rcub_sidecar.py)
compats/hikka/loader.py     (optional, replaces compats/hikka/loader.py)
compats/mcub/inline.py
```

Manifest (`hotfixes.json`, see `hotfixes.example.json`):

```json
{
  "hotfixes": [
    {
      "id": "2027-01-01-terminal-form",
      "min_core_version": "2.4.32",
      "channel": "fast",
      "files": [
        {"path": "compats/hikka/loader.py", "sha256": "<64 hex>"},
        {"path": "sidecar.py", "sha256": "<64 hex>"}
      ]
    }
  ]
}
```

- `id` — unique hotfix id; an already-applied id is never
  downloaded again. Entries are oldest → newest; only the
  newest entry is considered.
- `min_core_version` — oldest core that may apply it. A hotfix
  needing a newer core is skipped and `.update` falls through
  to the core release.
- `channel` — `"fast"` (default) or `"stable"`. `"promoted": true`
  is equivalent to `"stable"`.
- `files[].path` — path in the branch: `sidecar.py` or
  `compats/<framework>/<file>.py` (bare `<framework>/<file>.py`
  also works). Nothing else is accepted.
- `files[].sha256` — SHA256 of the file body; verified before
  any live file is touched. A mismatch aborts the hotfix.

## How applying works

1. `.update` checks the manifest first. Fast applies the newest
   hotfix; Stable applies it only once promoted.
2. Files download from
   `raw.githubusercontent.com/emilyyessheis/RCUB/hotfixes/<path>`
   through the SSRF-safe fetch, hashes verified.
3. Previous generation is backed up to `.rcub_hotfix/backup/`,
   new files land in `.rcub_hotfix/files/` (overlay) and over
   the live copies, state in `.rcub_hotfix/state.json`, then a
   `pending` marker is written.
4. On the next sidecar request only the Python sidecar restarts
   (core and Telegram session stay up). If it does not come up
   and answer ping, the backup is restored, the overlay is
   dropped, and the sidecar restarts on the embedded generation.
5. The overlay wins over embedded files on every later sync,
   until a core update ships a generation that includes the fix
   (then publish a newer hotfix id or clear the manifest entry).

## Promotion process

1. Push the fix + manifest entry with `"channel": "fast"` to
   the `hotfixes` branch. Fast users get it on `.update`.
2. After checking it live, flip the entry to
   `"channel": "stable"` (or `"promoted": true`) and push.
   Stable users get it on their next `.update`.
3. Fold the same change into `main` for the next core release.

## Core fixes on Fast

Publish the binary as a GitHub **pre-release** (e.g.
`v2.4.33-fast.1`) with the usual `RCUB-arm64.tar.gz` /
`RCUB-linux-x86_64.tar.gz` assets. Fast `.update` installs the
newest release including pre-releases (asset digest verified);
the asset is also prefetched in the background into
`.rcub-update-cache/` next to the binary, so applying needs no
network wait. After checking, un-mark the pre-release — Stable
then sees the same artifact as latest, no rebuild.
