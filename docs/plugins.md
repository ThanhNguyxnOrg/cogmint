# Plugins

Open **Settings → Plugins** (or **Open Plugins** in the command palette). The bundled catalog is empty; enter a trusted HTTPS URL or an absolute path to a local catalog JSON file and select **Load catalog**. Cogmint remembers the last catalog you successfully loaded. There is no marketplace service or automatic installation.

Choose **Review & install** to download and validate the selected package. Cogmint shows the permissions declared by the verified package, not by the catalog. Only **Accept & install** installs it. Reviews expire after five minutes; install a new version by uninstalling the current one and reviewing the new package.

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
      "sha256": "<64 hex characters from sha256sum packages/ocean.zip>"
    }
  ]
}
```

Use one entry per plugin ID. Archive paths are relative to the catalog directory (or URL), with no traversal or cross-origin URLs. HTTPS redirects are not followed. SHA-256 verifies that the package matches the catalog; it is not an author signature, so trust the catalog publisher. A catalog may contain up to 256 entries (256 KiB total).

## Package

Create a ZIP with `cogmint-plugin.toml` at its root and the one JSON asset named by the manifest. No other files, executable code, symlinks, or absolute/traversing paths are allowed. Use stored or Deflate compression. A ZIP is limited to 1 MiB, 32 entries including directories, and 64 KiB per uncompressed file.

The manifest follows [Zed's extension manifest](https://zed.dev/docs/extensions/developing-extensions) for its common metadata, not its runtime API:

```toml
id = "ocean"
name = "Ocean"
version = "1.0.0"
schema_version = 1
kind = "theme"
authors = ["Example"]
description = "A dark blue color palette"
repository = "https://example.org/ocean"
themes = ["themes/ocean.json"]
permissions = ["ui:theme"]
```

`authors`, `description`, and `repository` are optional. IDs must start with a lowercase letter, contain only lowercase ASCII letters, digits, or hyphens, and end with a letter or digit. Versions use SemVer. The ID and version must match the catalog entry exactly.

The theme JSON asset contains an explicit set of color overrides; omitted tokens use the defaults:

```json
{"kind":"theme","colors":{"canvas":"#101B29","mint":"#80ECD4"}}
```

Allowed tokens: `canvas`, `rail`, `raised`, `hover`, `sunken`, `fg`, `fg-2`, `fg-3`, `cobalt`, `cobalt-hover`, `mint`. Values must be `#RRGGBB`; CSS, markup, and URLs are not accepted as theme assets.
After applying defaults for omitted tokens, both `fg` and `fg-2` must have a WCAG contrast ratio of at least 4.5:1 against each of `canvas`, `raised`, and `rail`.

For a previewer, use `kind = "previewer"`, `previewers = ["previewers/example.json"]`, and `permissions = ["ui:preview"]` instead of the three theme fields. The corresponding JSON is `{"kind":"previewer","label":"JSON preview","format":"json"}`. Supported formats are `text` and `json`.

## Security and storage

V1 is declarative and UI-only: no JavaScript, WASM runtime, process execution, filesystem or network permissions, even inside a workspace. The app handles catalog downloads. After validation and consent, it stages only normalized data under `cogmint/plugins/work/` and atomically moves it to `cogmint/plugins/installed/<id>/`. Archive paths are never extracted onto disk. The base is the OS user data directory (e.g. `~/.local/share` on Linux by default). Enabled state is stored with each installed plugin.
