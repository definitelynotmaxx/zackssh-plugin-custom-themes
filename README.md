# Custom Themes — ZackSSH plugin

A visual theme designer for [ZackSSH](https://github.com/definitelynotmaxx/ZackSSH).

Custom Themes adds its own **Theme Editor** tab to ZackSSH's **Settings** dialog,
where you can edit all 30 colors of a ZackSSH theme, start from a preset, or
paste CSS custom properties (`--zack-*`) and export a ready-to-use `theme.toml`
or `:root { … }` CSS to the clipboard. Plugins that provide a Settings tab are
not drawn in the sidebar; on hosts without plugin Settings-tab support the
plugin falls back to a sidebar panel.

> **Important limitation:** ZackSSH does not load CSS as a theme and plugins
> cannot change the running app's styles or apply a theme directly. This plugin
> is a theme *authoring* tool: it converts CSS variables and GUI edits into
> ZackSSH's native `theme.toml` format. You install the exported theme by saving
> the copied TOML under `<config>/themes/<id>.toml` and selecting it in
> **Settings → General → Theme**.

## Features

- **30 color fields** covering terminal colors (`bg`, `fg`, `accent`, `cursor`),
  the 16-entry ANSI palette, and the 10 UI chrome colors.
- **Graphical color editing** with live validation. `#rgb` and `#rrggbb` are
  accepted and normalized to lowercase `#rrggbb`; invalid input is flagged
  inline and never replaces the last valid color.
- **CSS variable editor:** paste or edit `--zack-*` variables, then click
  **Apply CSS** to update the editor and all color fields. Partial snippets
  only change the properties they mention; invalid values and unknown
  `--zack-*` names are reported and skipped.
- **Theme name and file id** editing with sanitization for TOML and file names.
- **Five presets:** Zack Dark, Dracula, Solarized Dark, Nord, and Gruvbox Dark.
- **Exports:** copy a complete `theme.toml`, or copy pretty-printed `:root` CSS.
- **Auto-save:** the current theme is stored with `storage:plugin`, so it
  survives restarts and reappears when the app is reopened.

## Installation

### Plugin Store

Once listed in the ZackSSH Plugin Store, install it from **Settings → Plugins**.

### Sideload

Build or download `plugin.wasm`, then place it at:

```text
<config>/plugins/com.definitelynotmaxx.custom-themes/plugin.wasm
```

Add the plugin to `<config>/plugins/registry.toml` (create the file if needed):

```toml
[[plugin]]
enabled = true
granted = ["clipboard:write", "storage:plugin"]

[plugin.manifest]
id = "com.definitelynotmaxx.custom-themes"
name = "Custom Themes"
version = "1.1.0"
author = "definitelynotmaxx"
description = "Design ZackSSH themes visually: edit colors, paste CSS variables, and export a ready-to-use theme.toml or CSS."
min_host_version = "0.16.0"
wasm_entry = "plugin.wasm"
icon = "icon.png"
capabilities = ["clipboard:write", "storage:plugin"]
pricing = "free"
```

Restart ZackSSH and enable the plugin under **Settings → Plugins → Installed**.
While iterating, omit `installed_sha256` from the `[[plugin]]` entry; for a
pinned sideload, set it to the SHA-256 of the `plugin.wasm` file.

`<config>` is `%APPDATA%\zackssh` on Windows, `~/.config/zackssh` on Linux, and
`~/Library/Application Support/zackssh` on macOS.

## Using the Theme Editor

1. Open **Settings** and choose the **Theme Editor** tab.
2. Pick a starting point with a preset button, or keep the starter theme.
3. Expand **Core colors**, **ANSI palette (16)**, and **UI chrome (10)** to edit
   colors. Each field accepts `#rgb` or `#rrggbb`.
4. Expand **CSS editor & name** to change the theme name, the theme id (used as
   the `.toml` file stem), or to work with CSS variables directly.
   - **Apply CSS** merges the declarations in the field into the theme. Valid
     entries update; invalid entries are skipped and reported in the status
     line. A partial snippet leaves unmentioned values unchanged.
   - **Sync CSS** discards an unsaved CSS draft and regenerates the field from
     the current colors.
   - When the CSS field is in sync with the colors, editing a color field, the
     name, or the id updates the CSS field automatically. If you have typed a
     draft, it is left alone until you apply or sync it.
5. Click **Copy theme.toml** and save the clipboard contents as:

   ```text
   <config>/themes/<theme-id>.toml
   ```

   For example, on Windows with the Dracula preset:

   ```text
   %APPDATA%\zackssh\themes\my-dracula.toml
   ```

   Then open **Settings → General → Theme** and select the theme (restart
   ZackSSH first if it is not listed yet).
6. **Copy CSS** copies the pretty-printed `:root` block instead, if you want to
   keep or share the theme as CSS variables.

The suggested save path is shown near the bottom of the editor and in the
copied TOML header. Your work is auto-saved immediately; closing Settings with
**Cancel** only discards changes to ZackSSH's other settings.

## CSS variable reference

The editor consumes a `:root` block of CSS custom properties. Surrounding CSS,
comments, and unrelated variables are ignored; matching is forgiving about
whitespace and case. Both `--zack-<name>` and the short alias `--<name>` are
accepted for every color. Canonical output always uses `--zack-<name>`.

| Variable | Meaning | Variable | Meaning |
|---|---|---|---|
| `--zack-id` | Theme id / TOML file stem | `--zack-name` | Display name shown in Settings |
| `--zack-bg` | Terminal background | `--zack-fg` | Terminal foreground |
| `--zack-accent` | Terminal accent | `--zack-cursor` | Cursor color |
| `--zack-ansi-0` … `--zack-ansi-15` | 16 ANSI palette entries | `--zack-ui-bg` | UI background |
| `--zack-ui-fg` | UI foreground | `--zack-ui-dim` | Dimmed UI text |
| `--zack-ui-accent` | UI accent | `--zack-ui-border` | Borders |
| `--zack-ui-selection-bg` | Selection background | `--zack-ui-selection-fg` | Selection foreground |
| `--zack-ui-error` | Error color | `--zack-ui-success` | Success color |
| `--zack-ui-warning` | Warning color | | |

Example:

```css
:root {
  --zack-id: aurora;
  --zack-name: "Aurora";
  --zack-bg: #10141c;
  --zack-fg: #d8dee9;
  --zack-accent: #7aa2f7;
  --ansi-4: #7aa2f7;
  --zack-ui-selection-bg: #24283b;
}
```

### Parsing rules

- Colors must be `#rgb` or `#rrggbb` — the same forms ZackSSH's native theme
  loader accepts. Named colors, `rgb(...)`, alpha hex, and other CSS color
  syntax are rejected so exported TOML always loads.
- `--zack-id` / `--zack-name` may be quoted or unquoted. Ids are lowercased and
  reduced to file-safe characters (`a-z`, `0-9`, `-`, `_`); names are trimmed
  and stripped of control characters. Ids are capped at 40 bytes, names at 64
  bytes, and colors are stored as lowercase six-digit hex.
- Unknown `--zack-*` properties are counted as ignored. Unknown unprefixed
  variables are treated as unrelated CSS and ignored silently.
- CSS longer than 8192 bytes is rejected without changing the theme.
- The canonical theme CSS is stored under the `storage:plugin` key
  `theme-css-v1` and saved automatically whenever it changes.

## Permissions

Custom Themes requests only two capabilities:

| Capability | Why |
|---|---|
| `clipboard:write` | To copy the exported `theme.toml` or CSS to the clipboard. |
| `storage:plugin` | To auto-save your work in the plugin's private storage. |

It does not request network, host, terminal, notification, secret, or
clipboard-read access.

## Building and testing

Prerequisites: Rust (stable, with the `wasm32-unknown-unknown` target) and
Node.js 18 or newer for the host simulation test.

```sh
rustup target add wasm32-unknown-unknown

# Unit tests (pure theme module); pass your host triple explicitly because
# .cargo/config.toml defaults builds to wasm32-unknown-unknown.
cargo test --target x86_64-unknown-linux-gnu     # Linux
cargo test --target x86_64-pc-windows-gnu        # Windows (GNU toolchain)
cargo test --target x86_64-apple-darwin          # macOS

# Release module -> target/wasm32-unknown-unknown/release/zackssh_plugin_custom_themes.wasm
cargo build --release --locked
cp target/wasm32-unknown-unknown/release/zackssh_plugin_custom_themes.wasm plugin.wasm

# Zero-dependency simulation of the ZackSSH host ABI
node tests/host_sim.mjs plugin.wasm
```

The host simulation covers fresh install/auto-save, presets, hex validation,
CSS drafts and selective apply, name/id sanitization, oversized and irrelevant
CSS, restart persistence, corrupt-storage recovery, and TOML export.

## Publishing a release

Releases follow the ZackSSH plugin guide:

1. Keep `version` in `plugin.toml` and `Cargo.toml` in sync.
2. Tag the commit `v<version>` (for example `v1.1.0`) and push the tag.
3. The [`.github/workflows/release.yml`](.github/workflows/release.yml) workflow
   builds the release wasm, copies it to `plugin.wasm`, and attaches it to the
   GitHub release for that tag.
4. Pin the SHA-256 of that exact release asset in the Plugin Store index entry.

```sh
git tag v1.1.0
git push origin v1.1.0
```

## License

MIT — see [LICENSE](LICENSE).
