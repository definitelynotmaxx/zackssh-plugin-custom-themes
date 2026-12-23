//! The ZackSSH WebAssembly ABI, Theme Editor tab and persistence.
//!
//! Compiled only for `wasm32-unknown-unknown`. All UI is drawn through the
//! documented display-list primitives (`host_label`, `host_button`,
//! `host_text_input`, `host_checkbox`, `host_horizontal_begin/end`).
//! Persistence uses only `storage:plugin`; export uses only `clipboard:write`.
//!
//! Hosts that support plugin Settings tabs call `render_settings_panel` and
//! place the editor in its own "Theme Editor" tab, hiding the sidebar.
//! `render_sidebar_panel` remains as a compatibility fallback for older hosts.
//!
//! Frame model reminder: host functions append to a display list, button
//! clicks arrive one frame later, and text-input values are always re-read.
//! Every hook resets a bump-arena that backs all temporary `String`s in the
//! pure theme module, so repeated frames never grow linear memory. Persistent
//! state lives in fixed-size inline buffers and therefore never points into
//! that arena.

use alloc::format;
use alloc::string::String;
use core::alloc::{GlobalAlloc, Layout};
use core::panic::PanicInfo;

use crate::theme::{
    C_ANSI_START, C_UI_START, COLOR_COUNT, COLOR_FIELDS, Color, CssReport, PRESETS, ShortText,
    Theme, apply_css, preset_theme, sanitize_id, sanitize_name,
};

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

// -- Host imports (the entire ABI surface this plugin uses) -----------------

#[link(wasm_import_module = "host")]
unsafe extern "C" {
    fn host_label(ptr: *const u8, len: usize);
    fn host_button(ptr: *const u8, len: usize) -> i32;
    fn host_text_input(
        id_ptr: *const u8,
        id_len: usize,
        hint_ptr: *const u8,
        hint_len: usize,
    ) -> i32;
    fn host_checkbox(ptr: *const u8, len: usize, checked: i32) -> i32;
    fn host_horizontal_begin();
    fn host_horizontal_end();
    fn host_clipboard_write(ptr: *const u8, len: usize);
    fn host_storage_get(ptr: *const u8, len: usize) -> i32;
    fn host_storage_set(
        key_ptr: *const u8,
        key_len: usize,
        val_ptr: *const u8,
        val_len: usize,
    ) -> i32;
}

// -- Per-call bump arena -----------------------------------------------------

/// Wasm linear memory is capped at 32 MiB by the host; this arena gives every
/// temporary string in one hook call plenty of room while staying far below
/// that cap. 2 MiB also comfortably covers a pasted CSS field.
const ARENA_SIZE: usize = 2 * 1024 * 1024;

#[repr(align(16))]
struct Arena(#[allow(dead_code)] [u8; ARENA_SIZE]);

static mut ARENA: Arena = Arena([0; ARENA_SIZE]);
static mut ARENA_POS: usize = 0;

fn reset_arena() {
    // SAFETY: single-threaded wasm; no allocation survives a hook boundary.
    unsafe {
        *core::ptr::addr_of_mut!(ARENA_POS) = 0;
    }
}

fn bump_alloc(size: usize, align: usize) -> *mut u8 {
    if size == 0 {
        // Any non-null, suitably aligned pointer is valid for a zero-sized
        // allocation.
        return align.max(1) as *mut u8;
    }
    // SAFETY: wasm is single-threaded and the arena is only used by this
    // module. The pointer stays inside `ARENA` and is never handed out twice
    // within a call.
    unsafe {
        let pos_ptr = core::ptr::addr_of_mut!(ARENA_POS);
        let base = core::ptr::addr_of_mut!(ARENA) as *mut u8;
        let base_addr = base as usize;
        let align = align.max(1);
        let cur = *pos_ptr;
        let aligned = match (base_addr + cur).checked_add(align - 1) {
            Some(value) => value & !(align - 1),
            None => return core::ptr::null_mut(),
        };
        let offset = aligned - base_addr;
        let end = match offset.checked_add(size) {
            Some(value) => value,
            None => return core::ptr::null_mut(),
        };
        if end > ARENA_SIZE {
            return core::ptr::null_mut();
        }
        *pos_ptr = end;
        base.add(offset)
    }
}

struct ArenaAlloc;

unsafe impl GlobalAlloc for ArenaAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        bump_alloc(layout.size(), layout.align())
    }

    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: Layout) {
        // The whole arena is reclaimed by `reset_arena` at the next hook.
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = bump_alloc(new_size, layout.align());
        if !new_ptr.is_null() {
            let copy = layout.size().min(new_size);
            if copy > 0 {
                // SAFETY: both regions are valid for `copy` bytes and do not
                // overlap (the destination is fresh bump-arena memory).
                unsafe { core::ptr::copy_nonoverlapping(ptr, new_ptr, copy) };
            }
        }
        new_ptr
    }
}

#[global_allocator]
static ALLOCATOR: ArenaAlloc = ArenaAlloc;

/// Reserve `len` bytes for the host to write a length-prefixed string result.
#[unsafe(no_mangle)]
pub extern "C" fn host_alloc(len: i32) -> i32 {
    let size = if len > 0 { len as usize } else { 1 };
    bump_alloc(size, 4) as i32
}

/// Read the `[u32 LE length][UTF-8 bytes]` string the host wrote at `ptr`.
fn read_host_str(ptr: i32) -> &'static str {
    if ptr == 0 {
        return "";
    }
    // SAFETY: `ptr` comes from a host function in this frame and points into
    // this module's memory, which stays alive at least until the next hook.
    unsafe {
        let start = ptr as *const u8;
        let len =
            u32::from_le_bytes([*start, *start.add(1), *start.add(2), *start.add(3)]) as usize;
        let bytes = core::slice::from_raw_parts(start.add(4), len);
        core::str::from_utf8(bytes).unwrap_or("")
    }
}

// -- Persistent plugin state ------------------------------------------------

const STORAGE_KEY: &str = "theme-css-v1";

const REV_NAME: usize = 0;
const REV_ID: usize = 1;
const REV_CSS: usize = 2;
const REV_COLOR_BASE: usize = 3;
const REV_COUNT: usize = REV_COLOR_BASE + COLOR_COUNT;

const STATUS_CAP: usize = 192;
const CSS_CAP: usize = 4096;

const PENDING_NONE: u8 = 0;
const PENDING_COPY_TOML: u8 = 1;
const PENDING_COPY_CSS: u8 = 2;

const SETTINGS_TAB_LABEL: &[u8] = b"Theme Editor";
static mut SETTINGS_TAB_LABEL_BUF: [u8; 4 + 12] = [0; 4 + 12];

static mut THEME: Theme = Theme::blank();
static mut INITIALIZED: bool = false;
static mut REVISIONS: [u32; REV_COUNT] = [0; REV_COUNT];
static mut STATUS: ShortText<STATUS_CAP> = ShortText::empty();
static mut SAVED_CSS: ShortText<CSS_CAP> = ShortText::empty();
static mut LAST_CSS: ShortText<CSS_CAP> = ShortText::empty();
static mut CSS_FIELD_SYNCED: bool = true;
static mut PENDING_ACTION: u8 = PENDING_NONE;

fn theme_state() -> &'static mut Theme {
    // SAFETY: only this module touches THEME, single-threaded wasm.
    unsafe { &mut *core::ptr::addr_of_mut!(THEME) }
}

fn revisions() -> &'static mut [u32; REV_COUNT] {
    // SAFETY: see `theme_state`.
    unsafe { &mut *core::ptr::addr_of_mut!(REVISIONS) }
}

fn status_text() -> &'static mut ShortText<STATUS_CAP> {
    // SAFETY: see `theme_state`.
    unsafe { &mut *core::ptr::addr_of_mut!(STATUS) }
}

fn saved_css() -> &'static mut ShortText<CSS_CAP> {
    // SAFETY: see `theme_state`.
    unsafe { &mut *core::ptr::addr_of_mut!(SAVED_CSS) }
}

fn last_css() -> &'static mut ShortText<CSS_CAP> {
    // SAFETY: see `theme_state`.
    unsafe { &mut *core::ptr::addr_of_mut!(LAST_CSS) }
}

fn css_synced() -> &'static mut bool {
    // SAFETY: see `theme_state`.
    unsafe { &mut *core::ptr::addr_of_mut!(CSS_FIELD_SYNCED) }
}

fn pending_action() -> &'static mut u8 {
    // SAFETY: see `theme_state`.
    unsafe { &mut *core::ptr::addr_of_mut!(PENDING_ACTION) }
}

fn initialized() -> &'static mut bool {
    // SAFETY: see `theme_state`.
    unsafe { &mut *core::ptr::addr_of_mut!(INITIALIZED) }
}

fn set_status(message: &str) {
    status_text().set(message);
}

fn clear_status() {
    status_text().set("");
}

fn bump_rev(index: usize) {
    let value = &mut revisions()[index];
    *value = value.wrapping_add(1);
}

fn bump_all_fields() {
    for index in 0..REV_COUNT {
        bump_rev(index);
    }
}

fn field_id(prefix: &str, rev_index: usize) -> String {
    format!("{prefix}:{}", revisions()[rev_index])
}

// -- Host UI wrappers --------------------------------------------------------

fn label(text: &str) {
    // SAFETY: pointer + length describe a valid UTF-8 slice for this call.
    unsafe { host_label(text.as_ptr(), text.len()) };
}

fn button(text: &str) -> bool {
    // SAFETY: as above; button clicks are reported on the next frame.
    unsafe { host_button(text.as_ptr(), text.len()) == 1 }
}

fn checkbox(text: &str, default_checked: bool) -> bool {
    // SAFETY: as above; the host persists checkbox state keyed by label.
    unsafe { host_checkbox(text.as_ptr(), text.len(), i32::from(default_checked)) == 1 }
}

fn text_input(id: &str, hint: &str) -> &'static str {
    // SAFETY: as above; the returned pointer is a host-written string result
    // in this frame's arena.
    let ptr = unsafe { host_text_input(id.as_ptr(), id.len(), hint.as_ptr(), hint.len()) };
    read_host_str(ptr)
}

fn horizontal_begin() {
    // SAFETY: no arguments, no capability required.
    unsafe { host_horizontal_begin() };
}

fn horizontal_end() {
    // SAFETY: no arguments, no capability required.
    unsafe { host_horizontal_end() };
}

fn clipboard_write(text: &str) {
    // SAFETY: granted `clipboard:write`; slice is valid for this call.
    unsafe { host_clipboard_write(text.as_ptr(), text.len()) };
}

// -- Lifecycle ---------------------------------------------------------------

fn ensure_initialized() {
    if *initialized() {
        return;
    }
    *initialized() = true;

    let mut loaded = Theme::default_theme();
    // SAFETY: `storage:plugin` is declared in plugin.toml and must be granted
    // for the host to run the plugin at all.
    let ptr = unsafe { host_storage_get(STORAGE_KEY.as_ptr(), STORAGE_KEY.len()) };
    if ptr != 0 {
        let css = read_host_str(ptr);
        let _ = apply_css(&mut loaded, css);
        saved_css().set(css);
    }
    let compact = loaded.css_compact();
    last_css().set(&compact);
    *css_synced() = true;
    *theme_state() = loaded;
}

/// Called once when the host instantiates the plugin.
#[unsafe(no_mangle)]
pub extern "C" fn on_load() {
    reset_arena();
    ensure_initialized();
}

// -- Actions -----------------------------------------------------------------

fn load_preset(theme: &mut Theme, index: usize) {
    *theme = preset_theme(index);
    bump_all_fields();
    let compact = theme.css_compact();
    last_css().set(&compact);
    *css_synced() = true;
    let message = format!(
        "Preset loaded: {}.",
        PRESETS[index.min(PRESETS.len() - 1)].name
    );
    set_status(&message);
}

fn reset_theme(theme: &mut Theme) {
    *theme = Theme::default_theme();
    bump_all_fields();
    let compact = theme.css_compact();
    last_css().set(&compact);
    *css_synced() = true;
    set_status("Reset to a fresh My Theme.");
}

fn render_presets(theme: &mut Theme) {
    horizontal_begin();
    if button(PRESETS[0].label) {
        load_preset(theme, 0);
    }
    if button(PRESETS[1].label) {
        load_preset(theme, 1);
    }
    if button(PRESETS[2].label) {
        load_preset(theme, 2);
    }
    horizontal_end();

    horizontal_begin();
    if button(PRESETS[3].label) {
        load_preset(theme, 3);
    }
    if button(PRESETS[4].label) {
        load_preset(theme, 4);
    }
    if button("Reset") {
        reset_theme(theme);
    }
    horizontal_end();
}

fn render_color_row(theme: &mut Theme, slot: usize) {
    let current = theme.color(slot);
    let hint_buf = current.hex_buf();
    let hint = core::str::from_utf8(&hint_buf).unwrap_or("#000000");
    let prefix = format!("c{slot}");
    let id = field_id(&prefix, REV_COLOR_BASE + slot);

    horizontal_begin();
    label(COLOR_FIELDS[slot].label);
    let raw = text_input(&id, hint);
    horizontal_end();

    match Color::parse_hex(raw) {
        Some(color) => {
            if color != current {
                theme.set_color(slot, color);
                clear_status();
            }
        }
        None if raw.trim().is_empty() => {
            label("  enter #rgb or #rrggbb");
        }
        None => {
            label("  invalid hex (#rgb or #rrggbb)");
        }
    }
}

fn render_name_field(theme: &mut Theme) {
    let hint = theme.name;
    label("Theme name");
    let id = field_id("name", REV_NAME);
    let raw = text_input(&id, hint.as_str());
    let sanitized = sanitize_name(raw);
    if sanitized != theme.name {
        theme.name = sanitized;
        clear_status();
    }
}

fn render_id_field(theme: &mut Theme) {
    let hint = theme.id;
    label("Theme id / file stem");
    let id = field_id("id", REV_ID);
    let raw = text_input(&id, hint.as_str());
    let sanitized = sanitize_id(raw);
    if sanitized != theme.id {
        theme.id = sanitized;
        clear_status();
    }
    let hint_text = format!("File: {}", theme.file_hint());
    label(&hint_text);
}

fn css_report_message(report: &CssReport) -> String {
    if report.too_long {
        return "CSS too long (max 8192 bytes). Nothing applied.".into();
    }
    if report.applied == 0 {
        let mut message = String::from("No theme values applied");
        if report.invalid > 0 || report.unknown > 0 {
            message.push_str(&format!(
                " ({} invalid, {} unknown)",
                report.invalid, report.unknown
            ));
        }
        message.push('.');
        return message;
    }
    let mut message = format!("Applied {} CSS value(s).", report.applied);
    if report.invalid > 0 {
        message.push_str(&format!(" Skipped {} invalid.", report.invalid));
    }
    if report.unknown > 0 {
        message.push_str(&format!(" Ignored {} unknown.", report.unknown));
    }
    message
}

fn render_css_editor(theme: &mut Theme) {
    let open = checkbox("CSS editor & name", false);
    if open {
        render_name_field(theme);
        render_id_field(theme);
    }

    // Recompute the canonical CSS after all synced fields. If the editor's
    // text was in sync and the theme changed, move the field to a fresh id so
    // its hint becomes the new canonical CSS. An unsaved draft is kept as-is.
    let compact = theme.css_compact();
    if compact.as_str() != last_css().as_str() {
        if *css_synced() {
            bump_rev(REV_CSS);
        }
        last_css().set(&compact);
    }

    if !open {
        return;
    }

    label("CSS variables (--zack-*)");
    let id = field_id("css", REV_CSS);
    let raw = text_input(&id, &compact);
    *css_synced() = raw == compact.as_str();

    horizontal_begin();
    let apply_clicked = button("Apply CSS");
    let sync_clicked = button("Sync CSS");
    horizontal_end();

    if apply_clicked {
        let mut candidate = *theme;
        let report = apply_css(&mut candidate, raw);
        if report.applied > 0 {
            *theme = candidate;
            bump_all_fields();
            *css_synced() = true;
            let new_compact = theme.css_compact();
            last_css().set(&new_compact);
        }
        let message = css_report_message(&report);
        set_status(&message);
    }

    if sync_clicked {
        bump_rev(REV_CSS);
        *css_synced() = true;
        last_css().set(&compact);
        set_status("CSS text synced to the current colors.");
    }
}

fn run_pending_action(theme: &Theme, action: u8) {
    match action {
        PENDING_COPY_TOML => {
            let toml = theme.toml();
            clipboard_write(&toml);
            let message = format!("Copied theme.toml -> {}.", theme.file_hint());
            set_status(&message);
        }
        PENDING_COPY_CSS => {
            let css = theme.css_pretty();
            clipboard_write(&css);
            set_status("Copied :root CSS variables to clipboard.");
        }
        _ => {}
    }
}

// -- Editor panel ------------------------------------------------------------

/// Caption for the plugin's Settings tab, as a length-prefixed string.
#[unsafe(no_mangle)]
pub extern "C" fn settings_tab_label() -> i32 {
    // SAFETY: single-threaded wasm; the buffer has room for the length prefix
    // and the 12-byte label, and the host copies the result before the next
    // hook call.
    unsafe {
        let buf = core::ptr::addr_of_mut!(SETTINGS_TAB_LABEL_BUF) as *mut u8;
        let len = SETTINGS_TAB_LABEL.len() as u32;
        core::ptr::copy_nonoverlapping(len.to_le_bytes().as_ptr(), buf, 4);
        core::ptr::copy_nonoverlapping(
            SETTINGS_TAB_LABEL.as_ptr(),
            buf.add(4),
            SETTINGS_TAB_LABEL.len(),
        );
        buf as i32
    }
}

/// Called every frame while the Settings Theme Editor tab is visible.
#[unsafe(no_mangle)]
pub extern "C" fn render_settings_panel() {
    render_editor_panel();
}

/// Legacy hook for hosts without plugin Settings-tab support.
#[unsafe(no_mangle)]
pub extern "C" fn render_sidebar_panel() {
    render_editor_panel();
}

fn render_editor_panel() {
    reset_arena();
    ensure_initialized();
    *pending_action() = PENDING_NONE;

    let theme = theme_state();

    // Primary exports first, always visible regardless of collapsed sections.
    horizontal_begin();
    if button("Copy theme.toml") {
        *pending_action() = PENDING_COPY_TOML;
    }
    if button("Copy CSS") {
        *pending_action() = PENDING_COPY_CSS;
    }
    horizontal_end();

    let current_status = *status_text();
    if !current_status.as_str().is_empty() {
        label(current_status.as_str());
    }

    render_presets(theme);

    if checkbox("Core colors", true) {
        for slot in 0..4 {
            render_color_row(theme, slot);
        }
    }
    if checkbox("ANSI palette (16)", false) {
        for slot in C_ANSI_START..C_UI_START {
            render_color_row(theme, slot);
        }
    }
    if checkbox("UI chrome (10)", false) {
        for slot in C_UI_START..COLOR_COUNT {
            render_color_row(theme, slot);
        }
    }

    render_css_editor(theme);

    let hint = format!("Install: save copied TOML as {}", theme.file_hint());
    label(&hint);

    // Copy actions run after every text field has been synced this frame, so a
    // copy triggered in the same frame as an edit always contains that edit.
    let pending = *pending_action();
    *pending_action() = PENDING_NONE;
    run_pending_action(theme, pending);

    // Auto-save whenever the canonical CSS differs from what storage holds.
    let pretty = theme.css_pretty();
    if pretty.as_str() != saved_css().as_str() {
        // SAFETY: `storage:plugin` is declared and granted. A non-zero return
        // means the quota was exceeded and the host rolled the write back.
        let failed = unsafe {
            host_storage_set(
                STORAGE_KEY.as_ptr(),
                STORAGE_KEY.len(),
                pretty.as_ptr(),
                pretty.len(),
            )
        } != 0;
        saved_css().set(&pretty);
        if failed {
            set_status("Storage quota exceeded; theme not saved.");
        }
    }
}
