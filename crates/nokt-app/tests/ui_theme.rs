#![forbid(unsafe_code)]

use std::{fs, io, path::Path};

// Source guard only. Layout and interaction still require a rendered window.
#[test]
fn shared_theme_is_used_in_slint_views() -> io::Result<()> {
    check_views(&Path::new(env!("CARGO_MANIFEST_DIR")).join("ui"))
}

#[test]
fn palette_semantic_tokens_cover_both_themes() -> io::Result<()> {
    let theme = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/theme.slint"))?;
    assert!(
        theme.contains("export global Theme") && theme.contains("in-out property <bool> dark"),
        "theme mode must remain a dedicated UI-only global"
    );
    for token in [
        "start-bg",
        "start-ink",
        "start-outline",
        "mat",
        "panel",
        "bar",
        "console",
        "well",
        "surface",
        "hover",
        "selected",
        "accent",
        "ink",
        "muted",
        "subtle",
        "body",
        "icon",
        "disabled",
        "strong",
        "accent-text",
        "pressed",
        "divider",
        "tooltip",
        "tooltip-key",
        "track",
        "tick",
        "handle",
        "success",
        "warning",
        "error",
        "error-bg",
        "success-bg",
        "warning-bg",
        "card",
        "input-bg",
        "input-border",
        "focus-ring",
        "glass",
        "glass-hover",
        "glass-pressed",
        "glass-ink",
        "glass-ink-hover",
        "glass-accent",
    ] {
        let declaration = format!("out property <color> {token}:");
        let line = theme
            .lines()
            .find(|line| line.contains(&declaration))
            .unwrap_or_else(|| panic!("Palette.{token} must be declared in theme.slint"));
        assert!(
            line.contains("Theme.dark ?"),
            "Palette.{token} must define both dark and light values"
        );
    }
    for token in [
        "on-overlay",
        "on-overlay-muted",
        "overlay-success",
        "overlay-warning",
        "ramp-dark",
        "ramp-light",
    ] {
        assert!(
            theme.contains(&format!("out property <color> {token}:")),
            "Palette.{token} must be a named token"
        );
    }
    Ok(())
}

#[test]
fn console_card_shell_is_token_driven() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let theme = fs::read_to_string(root.join("theme.slint"))?;
    for token in [
        "window-radius",
        "photo-inset",
        "photo-radius",
        "rail-inset",
        "rail-row",
        "rail-ratio",
        "rail-min-width",
        "rail-max-width",
    ] {
        assert!(
            theme.contains(&format!("out property <length> {token}:"))
                || theme.contains(&format!("out property <float> {token}:")),
            "Metrics.{token} must remain a design token"
        );
    }
    assert!(
        theme.contains("photo-inset: 4px"),
        "the photo-card hairline inset is 4px after visual tuning"
    );
    assert!(
        theme.contains("window-radius: 16px") && theme.contains("photo-radius: 12px"),
        "window and photo corners must stay concentric: 16 - 4 = 12"
    );
    let app = fs::read_to_string(root.join("app.slint"))?;
    for use_site in [
        "paint: Palette.console",
        "SquircleSurface",
        "Metrics.window-radius",
        "Metrics.photo-inset",
        "Metrics.photo-radius",
        "Metrics.rail-ratio",
        "paint: Palette.mat",
        "round-right-corners: false",
    ] {
        assert!(app.contains(use_site), "app.slint must consume {use_site}");
    }
    let squircle = fs::read_to_string(root.join("squircle.slint"))?;
    assert_eq!(
        squircle.matches("SquircleCorner {").count(),
        4,
        "the continuous-curvature surface needs all four optical corners"
    );
    for surface in ["paint: Palette.mat", "paint: Palette.console"] {
        assert!(
            app.contains(surface),
            "card fills must come from semantic Palette paint tokens: {surface}"
        );
    }
    let toolbar = fs::read_to_string(root.join("toolbar.slint"))?;
    for use_site in [
        "Metrics.rail-row",
        "Metrics.rail-inset",
        "Metrics.titlebar",
        "background: transparent",
        "cross-axis-alignment: center",
    ] {
        assert!(
            toolbar.contains(use_site),
            "toolbar.slint must consume {use_site}"
        );
    }
    Ok(())
}

#[test]
fn frameless_windows_shell_uses_transparent_winit_surface() -> io::Result<()> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = fs::read_to_string(manifest_dir.join("../../Cargo.toml"))?;
    assert!(
        workspace.contains("\"unstable-winit-030\""),
        "Slint's winit attribute hook is required for the transparent shell on Windows"
    );
    let shell = fs::read_to_string(manifest_dir.join("src/shell/mod.rs"))?;
    for expected in [
        "with_winit_window_attributes_hook",
        "with_transparent(true)",
        "CornerPreference::DoNotRound",
    ] {
        assert!(
            shell.contains(expected),
            "Windows shell attributes must retain {expected}"
        );
    }
    let root = manifest_dir.join("ui");
    let app = fs::read_to_string(root.join("app.slint"))?;
    assert!(
        app.contains("background: root.integrated-titlebar ? transparent : Palette.console"),
        "transparent window background must remain scoped to the frameless Windows shell"
    );
    Ok(())
}

#[test]
fn shortcuts_settings_and_hover_tooltips_are_wired() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let app = fs::read_to_string(root.join("app.slint"))?;
    assert!(
        app.contains("TooltipHost"),
        "app.slint must mount TooltipHost"
    );
    assert!(app.contains("Shortcuts"), "app.slint must export Shortcuts");

    let settings = fs::read_to_string(root.join("settings.slint"))?;
    assert!(
        settings.contains("SettingsShortcutsPage") && settings.contains("Shortcuts.capture-key"),
        "settings.slint must host the shortcut recorder page"
    );

    let toolbar = fs::read_to_string(root.join("toolbar.slint"))?;
    for binding in [
        "Shortcuts.open-file",
        "Shortcuts.open-folder",
        "Shortcuts.undo",
        "Shortcuts.redo",
        "Shortcuts.reset-all",
        "Shortcuts.open-settings",
        "Shortcuts.toggle-library",
        "Shortcuts.export",
        "Shortcuts.save-sidecar",
    ] {
        assert!(
            toolbar.contains(binding),
            "toolbar.slint must expose hover shortcut {binding}"
        );
    }

    let actions = fs::read_to_string(root.join("workspace/actions.slint"))?;
    for binding in [
        "Shortcuts.toggle-split",
        "Shortcuts.toggle-before",
        "Shortcuts.toggle-actual-zoom",
        "Shortcuts.toggle-filmstrip",
        "Shortcuts.toggle-inspector",
        "Shortcuts.toggle-focus-view",
    ] {
        assert!(
            actions.contains(binding),
            "workspace/actions.slint must expose hover shortcut {binding}"
        );
    }

    let histogram = fs::read_to_string(root.join("inspector/histogram.slint"))?;
    assert!(histogram.contains("Shortcuts.toggle-clipping"));
    let panel = fs::read_to_string(root.join("inspector/panel.slint"))?;
    for binding in ["Shortcuts.toggle-crop", "Shortcuts.open-masks"] {
        assert!(
            panel.contains(binding),
            "inspector/panel.slint must expose hover shortcut {binding}"
        );
    }

    let tone = fs::read_to_string(root.join("inspector/tone.slint"))?;
    assert!(tone.contains("Shortcuts.toggle-wb-dropper"));
    let masks = fs::read_to_string(root.join("inspector/masks.slint"))?;
    assert!(masks.contains("Shortcuts.toggle-mask-overlay"));
    let studio = fs::read_to_string(root.join("studio.slint"))?;
    assert!(
        studio.contains("Shortcuts.toggle-favorite")
            && studio.contains("Shortcuts.toggle-rejected")
    );
    let export = fs::read_to_string(root.join("export.slint"))?;
    let export_form = fs::read_to_string(root.join("export-form.slint"))?;
    assert!(
        export.contains("ExportFormBody") && export.contains("ExportConfig.start-export"),
        "export.slint must mount ExportFormBody and ExportConfig"
    );
    assert!(
        export_form.contains("ExportConfig.jpeg-quality")
            && export_form.contains("ExportConfig.naming-template")
            && export_form.contains("ExportConfig.metadata"),
        "export-form.slint must expose quality, naming template, and EXIF metadata controls"
    );

    let sync_dialog = fs::read_to_string(root.join("sync-dialog.slint"))?;
    let presets_panel = fs::read_to_string(root.join("presets-panel.slint"))?;
    assert!(
        app.contains("SyncOverlay") && app.contains("PresetsConfig"),
        "app.slint must mount SyncOverlay and export PresetsConfig"
    );
    assert!(
        sync_dialog.contains("SyncConfig.grp-wb")
            && sync_dialog.contains("SyncConfig.grp-masks")
            && sync_dialog.contains("SyncConfig.confirm()"),
        "sync-dialog.slint must expose selective group checkboxes and confirm action"
    );
    assert!(
        presets_panel.contains("PresetsConfig.builtin-presets")
            && presets_panel.contains("PresetsConfig.user-presets")
            && presets_panel.contains("PresetsConfig.strength-changed")
            && presets_panel.contains("SyncConfig.open-copy()"),
        "presets-panel.slint must expose built-in/user presets, strength slider, and selective copy/paste"
    );
    assert!(
        studio.contains("Studio.create-snapshot") && studio.contains("Studio.rename-snapshot"),
        "studio.slint must expose named snapshot creation and renaming"
    );
    let canvas = fs::read_to_string(root.join("workspace/canvas.slint"))?;
    let shortcuts = fs::read_to_string(root.join("shortcuts.slint"))?;
    let crop_aspect = fs::read_to_string(root.join("workspace/crop-aspect.slint"))?;
    assert!(
        app.contains("CropTools") && canvas.contains("CropOverlay"),
        "app.slint must export CropTools and canvas.slint must mount CropOverlay"
    );
    assert!(
        shortcuts.contains("CropTools.undo()")
            && shortcuts.contains("CropTools.redo()")
            && crop_aspect.contains("CropTools.apply-custom-ratio"),
        "crop mode must wire draft undo/redo shortcuts and custom numeric aspect ratio"
    );
    Ok(())
}

fn check_views(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            check_views(&path)?;
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "slint") || path.ends_with("theme.slint") {
            continue;
        }
        for (index, line) in fs::read_to_string(&path)?.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            for value in code.split("font-size:").skip(1) {
                let size = value.split(';').next().unwrap_or_default();
                assert!(
                    !size.contains("px"),
                    "{}:{} use TypeScale for font sizes",
                    path.display(),
                    index + 1
                );
            }
            let literal = code.split('"').step_by(2).any(|part| part.contains('#'));
            assert!(
                !literal || tool_color(&path, code),
                "{}:{} use Palette for UI colors",
                path.display(),
                index + 1
            );
        }
    }
    Ok(())
}

fn tool_color(path: &Path, line: &str) -> bool {
    match path.file_name().and_then(|name| name.to_str()) {
        Some("color.slint") => line.contains("swatch-color:"),
        Some("curve.slint") => line.contains("property <color> ink:"),
        Some("slider.slint") => line.contains("@linear-gradient"),
        Some("mask-gizmo.slint")
        | Some("mask-gizmo-visuals.slint")
        | Some("crop-overlay.slint") => true,
        Some("canvas.slint") => ["#000a", "#fff8"].iter().any(|c| line.contains(c)),
        Some("filmstrip.slint") => line.contains("#000b"),
        _ => false,
    }
}
