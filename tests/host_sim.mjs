#!/usr/bin/env node
// End-to-end simulation of the ZackSSH plugin host ABI for Custom Themes.
//
// This does not replace testing in ZackSSH itself, but it exercises the exact
// wire contract the host implements: the display list, click feedback one
// frame late, host-persisted text inputs and checkboxes, the 4-byte
// length-prefixed string results written through the guest's `host_alloc`,
// storage, and clipboard effects. No npm dependencies are required.
//
// Usage: node tests/host_sim.mjs [path/to/plugin.wasm]

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const wasmPath = path.resolve(process.argv[2] ?? path.join(__dirname, "..", "plugin.wasm"));
const wasmBytes = fs.readFileSync(wasmPath);

const STORAGE_KEY = "theme-css-v1";

class HostSim {
  constructor(storage = new Map()) {
    this.storage = storage;
    this.fields = new Map();
    this.checks = new Map();
    this.clicks = new Map();
    this.pendingClicks = new Map();
    this.commands = [];
    this.frameClipboard = [];
    this.totalClipboard = 0;
    this.maxCommands = 0;
    this.frame = null;
    this.instance = null;

    const sim = this;
    const readStr = (ptr, len) => {
      if (len <= 0) return "";
      const buffer = sim.instance.exports.memory.buffer;
      return Buffer.from(buffer, ptr >>> 0, len >>> 0).toString("utf8");
    };
    const writeResult = (text) => {
      const bytes = Buffer.from(text, "utf8");
      const total = bytes.length + 4;
      const ptr = sim.instance.exports.host_alloc(total) | 0;
      assert.ok(ptr > 0, "host_alloc returned a null pointer");
      const buffer = sim.instance.exports.memory.buffer;
      new DataView(buffer).setUint32(ptr >>> 0, bytes.length, true);
      bytes.copy(Buffer.from(buffer), (ptr >>> 0) + 4);
      return ptr;
    };

    const host = {
      host_label(ptr, len) {
        sim.commands.push({ type: "label", text: readStr(ptr, len) });
      },
      host_button(ptr, len) {
        const index = sim.commands.length;
        const label = readStr(ptr, len);
        sim.commands.push({ type: "button", index, label });
        return sim.clicks.get(index) ? 1 : 0;
      },
      host_text_input(idPtr, idLen, hintPtr, hintLen) {
        const id = readStr(idPtr, idLen);
        const hint = readStr(hintPtr, hintLen);
        if (!sim.fields.has(id)) sim.fields.set(id, hint);
        const value = sim.fields.get(id);
        sim.commands.push({ type: "text", id, value });
        return writeResult(value);
      },
      host_checkbox(ptr, len, checked) {
        const label = readStr(ptr, len);
        if (!sim.checks.has(label)) sim.checks.set(label, checked !== 0);
        const value = sim.checks.get(label);
        sim.commands.push({ type: "check", label, checked: value });
        return value ? 1 : 0;
      },
      host_horizontal_begin() {
        sim.commands.push({ type: "hbegin" });
      },
      host_horizontal_end() {
        sim.commands.push({ type: "hend" });
      },
      host_clipboard_write(ptr, len) {
        const text = readStr(ptr, len);
        sim.frameClipboard.push(text);
        sim.totalClipboard += 1;
      },
      host_storage_get(ptr, len) {
        const key = readStr(ptr, len);
        if (!sim.storage.has(key)) return 0;
        return writeResult(sim.storage.get(key));
      },
      host_storage_set(kPtr, kLen, vPtr, vLen) {
        const key = readStr(kPtr, kLen);
        const value = readStr(vPtr, vLen);
        if (key.length > 128) return 2;
        sim.storage.set(key, value);
        return 0;
      },
    };

    const module = new WebAssembly.Module(wasmBytes);
    const imports = { host };
    this.instance = new WebAssembly.Instance(module, imports);
    const exports = this.instance.exports;
    for (const name of [
      "memory",
      "host_alloc",
      "on_load",
      "render_settings_panel",
      "settings_tab_label",
    ]) {
      assert.ok(name in exports, `plugin is missing required export '${name}'`);
    }
    assert.equal(typeof exports.memory, "object");
    assert.equal(typeof exports.host_alloc, "function");
    assert.equal(typeof exports.on_load, "function");
    assert.equal(typeof exports.render_settings_panel, "function");
    assert.equal(typeof exports.settings_tab_label, "function");

    // The Settings tab caption is returned as a host-allocated result string.
    const labelPtr = exports.settings_tab_label() | 0;
    assert.ok(labelPtr > 0, "settings_tab_label returned a null pointer");
    const labelBuffer = exports.memory.buffer;
    const labelLength = new DataView(labelBuffer).getUint32(labelPtr >>> 0, true);
    const label = Buffer.from(labelBuffer, (labelPtr >>> 0) + 4, labelLength).toString("utf8");
    assert.equal(label, "Theme Editor");
  }

  onLoad() {
    this.instance.exports.on_load();
  }

  render() {
    this.clicks = new Map(this.pendingClicks);
    this.pendingClicks = new Map();
    this.commands = [];
    this.frameClipboard = [];
    // Current hosts draw plugins that provide a Settings tab from
    // render_settings_panel; the sidebar hook is only a fallback for old hosts.
    this.instance.exports.render_settings_panel();
    assert.ok(this.commands.length > 0, "panel emitted no commands");
    assert.ok(
      this.commands.filter((c) => c.type === "hbegin").length ===
        this.commands.filter((c) => c.type === "hend").length,
      "unbalanced horizontal rows",
    );
    this.maxCommands = Math.max(this.maxCommands, this.commands.length);
    this.frame = {
      commands: this.commands.slice(),
      clipboard: this.frameClipboard.slice(),
    };
    return this.frame;
  }

  click(label) {
    const button = this.frame.commands.find((c) => c.type === "button" && c.label === label);
    assert.ok(button, `button '${label}' not found in current frame`);
    this.pendingClicks.set(button.index, true);
  }

  text(prefix) {
    const field = this.frame.commands.find((c) => c.type === "text" && c.id.startsWith(prefix));
    assert.ok(field, `text field '${prefix}' not found in current frame`);
    return field;
  }

  edit(prefix, value) {
    const field = this.text(prefix);
    this.fields.set(field.id, value);
    return field.id;
  }

  checkbox(label) {
    return this.frame.commands.find((c) => c.type === "check" && c.label === label);
  }

  openSection(label) {
    const checkbox = this.checkbox(label);
    assert.ok(checkbox, `checkbox '${label}' not found in current frame`);
    if (!checkbox.checked) {
      this.checks.set(label, true);
      this.render();
    }
    assert.equal(this.checkbox(label).checked, true, `section '${label}' did not open`);
  }

  labels() {
    return this.frame.commands.filter((c) => c.type === "label").map((c) => c.text);
  }

  buttonLabels() {
    return this.frame.commands.filter((c) => c.type === "button").map((c) => c.label);
  }

  storageCss() {
    return this.storage.get(STORAGE_KEY) ?? "";
  }
}

function newSim(storage) {
  const sim = new HostSim(storage);
  sim.onLoad();
  sim.render();
  return sim;
}

function cssVar(css, name) {
  const match = css.match(new RegExp(`--zack-${name}:\\s*([^;]+);`));
  return match ? match[1].trim() : undefined;
}

// -- Scenario tests ----------------------------------------------------------

function testFreshInstallShowsEditorAndSavesDefaults() {
  const sim = newSim();
  const buttons = sim.buttonLabels();
  for (const label of [
    "Copy theme.toml",
    "Copy CSS",
    "Zack",
    "Dracula",
    "Solar",
    "Nord",
    "Gruvbox",
    "Reset",
  ]) {
    assert.ok(buttons.includes(label), `missing button '${label}'`);
  }
  assert.equal(sim.checkbox("Core colors").checked, true);
  assert.equal(sim.checkbox("ANSI palette (16)").checked, false);
  assert.equal(sim.checkbox("UI chrome (10)").checked, false);
  assert.equal(sim.checkbox("CSS editor & name").checked, false);
  assert.equal(
    sim.frame.commands.some((c) => c.type === "text" && c.id.startsWith("name:")),
    false,
    "name field should be collapsed initially",
  );
  assert.equal(sim.text("c0:").value, "#0d1013");
  assert.equal(sim.text("c1:").value, "#d8dee9");

  const css = sim.storageCss();
  assert.equal(cssVar(css, "id"), "my-theme");
  assert.equal(cssVar(css, "name"), '"My Theme"');
  assert.equal(cssVar(css, "bg"), "#0d1013");
  assert.equal(cssVar(css, "accent"), "#4fa377");
  assert.equal(cssVar(css, "ansi-15"), "#ffffff");
  assert.equal(cssVar(css, "ui-warning"), "#d9a857");
  assert.match(css, /^:root \{\n/);
  console.log("ok - fresh install renders the editor and auto-saves the starter theme");
}

function testPresetCopyTomlAndFieldsUpdate() {
  const sim = newSim();
  sim.click("Dracula");
  sim.render();
  assert.equal(cssVar(sim.storageCss(), "bg"), "#282a36");
  assert.equal(cssVar(sim.storageCss(), "accent"), "#ff79c6");
  assert.equal(cssVar(sim.storageCss(), "id"), "my-dracula");
  // Field hints and the status line are emitted at the top of the next frame.
  sim.render();
  assert.equal(sim.text("c0:").value, "#282a36");
  assert.equal(sim.text("c1:").value, "#f8f8f2");
  assert.ok(
    sim.labels().some((text) => text.includes("Preset loaded: Dracula")),
    "preset status should be visible on the following frame",
  );

  // Clicking a copy button records the click; the next frame performs it.
  sim.click("Copy theme.toml");
  const frame = sim.render();
  assert.equal(frame.clipboard.length, 1);
  const toml = frame.clipboard[0];
  assert.match(toml, /^# ZackSSH custom theme generated by Custom Themes\.\n/);
  assert.match(toml, /themes\/my-dracula\.toml/);
  assert.match(toml, /\nname = "Dracula"\n/);
  assert.match(toml, /\nbg = "#282a36"\n/);
  assert.match(toml, /\nfg = "#f8f8f2"\n/);
  assert.match(toml, /\ncursor = "#ff79c6"\n/);
  assert.match(toml, /\naccent = "#ff79c6"\n/);
  assert.match(toml, /\npalette = \[\n  "#21222c",\n  "#ff5555",/);
  assert.match(toml, /\nui_bg = "#21222c"\n/);
  assert.match(toml, /\nui_warning = "#f1fa8c"\n$/);
  assert.equal((toml.match(/^  "#[0-9a-f]{6}",$/gm) ?? []).length, 16);
  const next = sim.render();
  assert.ok(next.commands.some((c) => c.type === "label" && c.text.includes("Copied theme.toml -> themes/my-dracula.toml")));
  plainRender(sim);
  console.log("ok - presets update fields/storage and Copy theme.toml exports the full theme");
}

function plainRender(sim) {
  sim.render();
}

function testColorInputsValidateAndSyncCss() {
  const sim = newSim();
  sim.openSection("CSS editor & name");
  const cssBefore = sim.text("css:").value;
  assert.match(cssBefore, /^:root \{ --zack-id: my-theme; --zack-name: "My Theme"; --zack-bg: #0d1013;/);

  // Valid edit updates state, storage and the in-sync CSS field.
  const bgField = sim.text("c0:");
  sim.fields.set(bgField.id, "#123456");
  const frame = sim.render();
  assert.equal(sim.storageCss().includes("--zack-bg: #123456;"), true);
  assert.equal(cssVar(sim.storageCss(), "bg"), "#123456");
  assert.equal(sim.text("c0:").value, "#123456", "field keeps the raw text the user typed");
  assert.match(sim.text("css:").value, /--zack-bg: #123456;/);

  // Invalid edit keeps the last valid value and shows an inline error.
  const fgField = sim.text("c1:");
  sim.fields.set(fgField.id, "#12zz");
  sim.render();
  assert.equal(cssVar(sim.storageCss(), "fg"), "#d8dee9");
  assert.ok(sim.labels().some((text) => text.includes("invalid hex")));
  assert.equal(sim.text("c1:").value, "#12zz");

  // 3-digit shorthand normalizes in storage/CSS while the raw field is kept.
  sim.fields.set(fgField.id, "#ABC");
  sim.render();
  assert.equal(cssVar(sim.storageCss(), "fg"), "#aabbcc");
  assert.equal(sim.text("c1:").value, "#ABC");

  // Sections open independently and expose every color.
  sim.openSection("ANSI palette (16)");
  for (let index = 0; index < 16; index += 1) {
    assert.ok(sim.text(`c${4 + index}:`), `missing ANSI field ${index}`);
  }
  assert.ok(frame.commands.length > 0);
  sim.openSection("UI chrome (10)");
  for (let index = 0; index < 10; index += 1) {
    assert.ok(sim.text(`c${20 + index}:`), `missing UI field ${index}`);
  }
  sim.edit("c29:", "#000000");
  sim.render();
  assert.equal(cssVar(sim.storageCss(), "ui-warning"), "#000000");
  console.log("ok - color fields validate hex, keep raw input, normalize output and sync CSS");
}

function testCssApplyEditNameAndDraftBehavior() {
  const sim = newSim();
  sim.openSection("CSS editor & name");

  // A partial CSS draft applies only the properties it lists, keeping the rest.
  const cssField = sim.text("css:");
  sim.fields.set(
    cssField.id,
    ":root { --bg: #001122; --zack-accent: #abcdef; --zack-ui-selection-bg: #334455; --zack-bogus: #fff; --zack-fg: nope; }",
  );
  sim.render();
  // Being a draft, it must survive unrelated updates until explicitly applied.
  sim.fields.set(sim.text("name:").id, "Aurora");
  sim.render();
  sim.render();
  assert.equal(sim.text("name:").value, "Aurora");
  assert.ok(sim.text("css:").value.includes("--zack-bogus"), "draft CSS must not be overwritten");

  sim.click("Apply CSS");
  sim.render();
  const css = sim.storageCss();
  assert.equal(cssVar(css, "id"), "my-theme");
  assert.equal(cssVar(css, "name"), '"Aurora"');
  assert.equal(cssVar(css, "bg"), "#001122");
  assert.equal(cssVar(css, "fg"), "#d8dee9");
  assert.equal(cssVar(css, "accent"), "#abcdef");
  assert.equal(cssVar(css, "ui-selection-bg"), "#334455");
  // The name was already synced through its field, so only the three colour
  // properties in the draft count as applied.
  sim.render();
  sim.openSection("UI chrome (10)");
  assert.equal(sim.text("c0:").value, "#001122");
  assert.equal(sim.text("c2:").value, "#abcdef");
  assert.equal(sim.text("c25:").value, "#334455");
  assert.ok(
    sim
      .labels()
      .some(
        (text) =>
          text.includes("Applied 3 CSS value(s).") &&
          text.includes("Skipped 1 invalid.") &&
          text.includes("Ignored 1 unknown."),
      ),
  );
  const canonical = sim.text("css:").value;
  assert.ok(canonical.startsWith(":root { --zack-id: my-theme; --zack-name: \"Aurora\"; --zack-bg: #001122;"));
  assert.ok(!canonical.includes("--zack-bogus"));
  assert.ok(!canonical.includes("nope"));

  // Name and id edits are sanitized for TOML and for the file stem.
  sim.fields.set(sim.text("name:").id, '  Night "Owl"  ');
  sim.render();
  sim.fields.set(sim.text("id:").id, "  Midnight Owl!!  ");
  sim.render();
  assert.equal(cssVar(sim.storageCss(), "id"), "midnight-owl");
  assert.equal(cssVar(sim.storageCss(), "name"), '"Night \\"Owl\\""');
  assert.match(sim.text("css:").value, /--zack-id: midnight-owl; --zack-name: "Night \\"Owl\\"";/);
  assert.ok(sim.labels().some((text) => text.includes("themes/midnight-owl.toml")));

  // Explicit full CSS including id/name, with whitespace and shorthand.
  sim.fields.set(
    sim.text("css:").id,
    `:root {
      --zack-id: "Ocean!";
      --zack-name: 'Deep Sea';
      --zack-bg: #012;
      --ansi-4: #456789;
      --zack-ui-border: #fff;
    }`,
  );
  sim.render();
  sim.click("Apply CSS");
  sim.render();
  const applied = sim.storageCss();
  assert.equal(cssVar(applied, "id"), "ocean");
  assert.equal(cssVar(applied, "name"), '"Deep Sea"');
  assert.equal(cssVar(applied, "bg"), "#001122");
  assert.equal(cssVar(applied, "ansi-4"), "#456789");
  assert.equal(cssVar(applied, "ui-border"), "#ffffff");
  sim.render();
  assert.ok(sim.text("css:").value.startsWith(':root { --zack-id: ocean; --zack-name: "Deep Sea";'));

  // Sync CSS discards a draft without changing any colors.
  const storageBefore = sim.storageCss();
  const dirty = sim.text("css:");
  sim.fields.set(dirty.id, "--zack-bg: #ffffff;");
  sim.render();
  assert.equal(sim.storageCss(), storageBefore);
  sim.click("Sync CSS");
  sim.render();
  const synced = sim.render();
  assert.ok(sim.text("css:").value.startsWith(":root { --zack-id: ocean;"));
  assert.ok(synced.commands.some((c) => c.type === "text" && c.id.startsWith("css:") && c.value.startsWith(":root { --zack-id: ocean;")));

  // Clicking Copy CSS exports pretty :root CSS for the current state.
  sim.click("Copy CSS");
  const copied = sim.render();
  assert.equal(copied.clipboard.length, 1);
  const exported = copied.clipboard[0];
  assert.match(exported, /^:root \{\n  --zack-id: ocean;\n  --zack-name: "Deep Sea";\n  --zack-bg: #001122;\n/);
  assert.match(exported, /\n  --zack-ansi-4: #456789;\n/);
  assert.match(exported, /\n  --zack-ui-border: #ffffff;\n/);
  assert.match(exported, /\n  --zack-ui-selection-bg: #334455;\n/);
  assert.match(exported, /\n  --zack-ui-warning: #d9a857;\n\}\n$/);
  console.log("ok - CSS drafts apply selectively, preserve unrelated values and export cleanly");
}

function testEmptyAndOversizedCssAreRejectedWithoutChanges() {
  const sim = newSim();
  sim.openSection("CSS editor & name");
  const before = sim.storageCss();

  const cssField = sim.text("css:");
  sim.fields.set(cssField.id, "--not-a-theme: 1; color: red;");
  sim.render();
  sim.click("Apply CSS");
  sim.render();
  assert.equal(sim.storageCss(), before);
  sim.render();
  assert.ok(sim.labels().some((text) => text.includes("No theme values applied")));

  sim.fields.set(sim.text("css:").id, `--zack-bg: #000000; ${" ".repeat(9000)}`);
  sim.render();
  sim.click("Apply CSS");
  sim.render();
  assert.equal(sim.storageCss(), before);
  sim.render();
  assert.ok(sim.labels().some((text) => text.includes("CSS too long")));
  console.log("ok - empty/irrelevant and oversized CSS leave the theme untouched");
}

function testResetAndPersistenceAcrossRestart() {
  const storage = new Map();
  const sim = newSim(storage);
  sim.click("Nord");
  sim.render();
  assert.equal(cssVar(sim.storageCss(), "bg"), "#2e3440");
  assert.equal(cssVar(sim.storageCss(), "id"), "my-nord");
  sim.openSection("CSS editor & name");
  sim.fields.set(sim.text("name:").id, "Polar Night");
  sim.render();
  sim.fields.set(sim.text("id:").id, "polar");
  sim.render();
  sim.edit("c2:", "#ff00aa");
  sim.render();
  const saved = sim.storageCss();
  assert.equal(cssVar(saved, "name"), '"Polar Night"');
  assert.equal(cssVar(saved, "id"), "polar");
  assert.equal(cssVar(saved, "accent"), "#ff00aa");

  // A second instance opening the same storage simulates restarting ZackSSH.
  const restarted = newSim(storage);
  restarted.openSection("CSS editor & name");
  assert.equal(restarted.text("name:").value, "Polar Night");
  assert.equal(restarted.text("id:").value, "polar");
  assert.equal(restarted.text("c2:").value, "#ff00aa");
  assert.equal(cssVar(restarted.storageCss(), "name"), '"Polar Night"');
  assert.equal(restarted.storageCss(), saved, "loading must not rewrite canonical storage");

  // Reset restores the starter theme and persists it.
  restarted.click("Reset");
  restarted.render();
  const reset = restarted.storageCss();
  assert.equal(cssVar(reset, "id"), "my-theme");
  assert.equal(cssVar(reset, "name"), '"My Theme"');
  assert.equal(cssVar(reset, "bg"), "#0d1013");
  assert.equal(cssVar(reset, "accent"), "#4fa377");
  assert.equal(restarted.text("c2:").value, "#4fa377");
  assert.equal(restarted.text("name:").value, "My Theme");
  assert.equal(restarted.text("id:").value, "my-theme");
  console.log("ok - state persists across restart and Reset restores the starter theme");
}

function testCorruptStorageFallsBackSafely() {
  const storage = new Map([[STORAGE_KEY, "this is not css and { has --zack-bg: broken;"]]);
  const sim = newSim(storage);
  const css = sim.storageCss();
  assert.equal(cssVar(css, "bg"), "#0d1013");
  assert.equal(cssVar(css, "id"), "my-theme");
  assert.equal(sim.text("c0:").value, "#0d1013");
  console.log("ok - corrupt stored CSS falls back to valid starter values");
}

function testAllPresetsProduceValidLookingToml() {
  const sim = newSim();
  for (const [label, bg] of [
    ["Zack", "#0d1013"],
    ["Dracula", "#282a36"],
    ["Solar", "#002b36"],
    ["Nord", "#2e3440"],
    ["Gruvbox", "#282828"],
  ]) {
    sim.click(label);
    sim.render();
    sim.render();
    assert.equal(cssVar(sim.storageCss(), "bg"), bg, `${label} bg`);
    sim.click("Copy theme.toml");
    const frame = sim.render();
    assert.equal(frame.clipboard.length, 1, `${label} clipboard`);
    const toml = frame.clipboard[0];
    assert.match(toml, /\nname = "[^"]+"\n/);
    assert.equal((toml.match(/^  "#[0-9a-f]{6}",$/gm) ?? []).length, 16, `${label} palette`);
    assert.match(toml, /\nui_warning = "#[0-9a-f]{6}"\n$/);
    sim.render();
  }
  console.log("ok - every preset exports a complete TOML theme");
}

const tests = [
  testFreshInstallShowsEditorAndSavesDefaults,
  testPresetCopyTomlAndFieldsUpdate,
  testColorInputsValidateAndSyncCss,
  testCssApplyEditNameAndDraftBehavior,
  testEmptyAndOversizedCssAreRejectedWithoutChanges,
  testResetAndPersistenceAcrossRestart,
  testCorruptStorageFallsBackSafely,
  testAllPresetsProduceValidLookingToml,
];

let failed = 0;
for (const test of tests) {
  try {
    test();
  } catch (error) {
    failed += 1;
    console.error(`FAIL - ${test.name}`);
    console.error(error);
  }
}

if (failed > 0) {
  console.error(`\n${failed} host simulation test(s) failed`);
  process.exit(1);
}
console.log(`\nAll ${tests.length} host simulation scenarios passed (${wasmPath})`);
