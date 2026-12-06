# Plugins

Open **Settings → Plugins** (or **Open Plugins** in the command palette). The bundled catalog is empty; enter a trusted HTTPS URL or an absolute path to a local catalog JSON file and select **Load catalog**. Cogmint remembers the last catalog you successfully loaded. There is no marketplace service or automatic installation.

Choose **Review & install** to download and validate the selected package. Cogmint shows the permissions declared by the verified package, not by the catalog. Uncheck any permissions you do not want to grant, then select **Accept & install**. You can change grants later using the installed plugin's **Permissions** button. A declared but ungranted UI permission prevents that contribution from activating. Revoking an active theme's grant restores the default theme. Reviews expire after five minutes; install a new version by uninstalling the current one and reviewing the new package.

To test a plugin from source, select **Install dev plugin** and choose the folder containing `cogmint-plugin.toml`. The same manifest, asset, and permissions checks apply, but no catalog checksum is available. Cogmint copies only the validated manifest and declared asset and labels the install **Dev**. To pick up local edits, uninstall and install again.

An enabled theme does not become active until you select **Use theme**. Only one theme can be active, and disabling or uninstalling it restores the built-in theme. For an enabled previewer, select **Open preview**, paste plain text or JSON, then select **Render preview**. The preview uses Cogmint's built-in text renderer; JSON mode also checks syntax. Previewers never receive workspace or terminal content automatically.

## Self-hosted catalog

```json
{
  "schema_version": 1,
  "plugins": [
    {
      "id": "ocean",
      "version": "1.0.0",
      "archive": "packages/ocean.zip",
      "sha256": "<64 hex characters from sha256sum packages/ocean.zip>",
      "name": "Ocean",
      "author": "Example",
      "description": "A dark blue color palette",
      "repo": "example/ocean"
    }
  ]
}
```

Name the static file `cogmint-plugins.json` or use a name of your choice. Use one entry per plugin ID. `name`, `author`, `description`, and `repo` follow Obsidian's `community-plugins.json` listing fields and are optional; `repo` is a GitHub `owner/name`. They are shown in the catalog list only: the permission sheet always comes from the verified package's manifest. Archive paths are relative to the catalog directory (or URL), with no traversal or cross-origin URLs. HTTPS redirects are not followed. SHA-256 verifies that the package matches the catalog; it is not an author signature, so trust the catalog publisher. A catalog may contain up to 256 entries (256 KiB total).

Cogmint caches the last successfully loaded custom catalog and packages verified during **Review & install**, even if you cancel at the permission sheet. When that source is unreachable, packages already cached for it can be installed offline after checksum verification and permission approval. Loading a different catalog retains only packages whose checksums appear in the new catalog.

## Package

Create a ZIP with `cogmint-plugin.toml` at its root and the one JSON asset named by the manifest. No other files, executable code, symlinks, or absolute/traversing paths are allowed. Use stored or Deflate compression. A ZIP is limited to 1 MiB, 32 entries including directories, and 64 KiB per uncompressed file.

The manifest follows [Zed's extension manifest](https://zed.dev/docs/extensions/developing-extensions) for its common metadata, not its runtime API:

```toml
id = "ocean"
name = "Ocean"
version = "1.0.0"
schema_version = 1
license = "MIT"
provides = ["theme"]
authors = ["Example"]
description = "A dark blue color palette"
repository = "https://example.org/ocean"
themes = ["themes/ocean.json"]
permissions = ["ui:theme"]
```

`provides` must contain exactly one of `theme` or `previewer`. The optional `wasm` entry (a relative `.wasm` path) is reserved for a future schema; schema version 1 rejects any manifest that declares it. The earlier `kind = "theme"` or `kind = "previewer"` spelling is also accepted. `authors`, `description`, and `repository` are optional. If specified, `license` must be one of `0BSD`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `CC0-1.0`, `ISC`, `MIT`, `MPL-2.0`, or `Unlicense`. IDs must start with a lowercase letter, contain only lowercase ASCII letters, digits, or hyphens, and end with a letter or digit. Versions use SemVer. The ID and version must match the catalog entry exactly.

The theme JSON asset contains an explicit set of color overrides; omitted tokens use the defaults:

```json
{"kind":"theme","colors":{"canvas":"#101B29","mint":"#80ECD4"}}
```

Allowed tokens: `canvas`, `rail`, `raised`, `hover`, `sunken`, `fg`, `fg-2`, `fg-3`, `cobalt`, `cobalt-hover`, `mint`. Values must be `#RRGGBB`; CSS, markup, and URLs are not accepted as theme assets.
After applying defaults for omitted tokens, both `fg` and `fg-2` must have a WCAG contrast ratio of at least 4.5:1 against each of `canvas`, `raised`, and `rail`.

For a previewer, use `provides = ["previewer"]`, `previewers = ["previewers/example.json"]`, and `permissions = ["ui:preview"]` instead of the three theme fields. The corresponding JSON is `{"kind":"previewer","label":"JSON preview","format":"json"}`. Supported formats are `text` and `json`.

## Security and storage

The permission sheet lists every permission the manifest declares, with its description. Only the plugin's UI permission (`ui:theme` or `ui:preview`) is checked by default; you can uncheck any permission, and granting a permission the manifest does not declare is an error.

V1 is declarative and UI-only: no JavaScript, WASM runtime, process execution, filesystem access, or network access, even inside a workspace. A package declaring `process:exec`, `fs:write`, or a `net:` permission is rejected unless its ID, version, and checksum appear in Cogmint's bundled human-review list. That list is empty in v1, and the catalog and dev folders cannot override it. Even a reviewed grant would be recorded only, with no runtime access. The permission sheet marks these permissions as requiring human review and leaves them unchecked.

In an untrusted workspace (Restricted Mode), plugin themes and previews do not activate; you can still reset the theme to the default. Trust the workspace to use them.

The app handles catalog downloads. After validation and consent, it stages only normalized data under `cogmint/plugins/work/` and atomically moves it to `cogmint/plugins/installed/<id>/`. Archive paths are never extracted onto disk. The base is the OS user data directory (e.g. `~/.local/share` on Linux by default). Enabled state and grants are stored with each installed plugin; the catalog and verified archives are stored in `cogmint/plugins/cache/`.
