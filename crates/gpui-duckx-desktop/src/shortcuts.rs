//! Categorized, searchable keyboard shortcut reference for Settings → Shortcuts.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, IntoElement, ParentElement, ScrollHandle, SharedString, Styled, Window, div,
    point, px,
};
use gpui_duckx_primitives::{
    Badge, Column, Divider, Frame, Icon, Row, ScrollEdgeFade, SurfaceKind, Text, TextInput,
};
use gpui_duckx_theme::{Density, FrameTier, Theme};

/// One keyboard or mouse shortcut displayed in Settings → Shortcuts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutEntry {
    pub category: SharedString,
    pub label: SharedString,
    pub keys: SharedString,
    pub description: Option<SharedString>,
}

impl ShortcutEntry {
    pub fn new(
        category: impl Into<SharedString>,
        label: impl Into<SharedString>,
        keys: impl Into<SharedString>,
    ) -> Self {
        Self {
            category: category.into(),
            label: label.into(),
            keys: keys.into(),
            description: None,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// Complete, code-verified shortcut catalog for Duckx Canvas.
pub fn default_shortcuts() -> Vec<ShortcutEntry> {
    vec![
        // Tools
        ShortcutEntry::new("Tools", "Select Tool", "V")
            .description("Move, select, and transform objects"),
        ShortcutEntry::new("Tools", "Image Tool", "I")
            .description("Place an image on the canvas"),
        ShortcutEntry::new("Tools", "Text Tool", "T").description("Draw a text box"),
        ShortcutEntry::new("Tools", "Rectangle Tool", "R").description("Draw a rectangle"),
        ShortcutEntry::new("Tools", "Ellipse Tool", "E").description("Draw an ellipse"),
        ShortcutEntry::new("Tools", "Polygon Tool", "H").description("Draw a polygon"),
        ShortcutEntry::new("Tools", "Bezier Path Tool", "P")
            .description("Create or extend vector paths"),
        ShortcutEntry::new("Tools", "Draw / Ink Tool", "N").description("Freehand brush drawing"),
        ShortcutEntry::new("Tools", "Line Tool", "L").description("Draw a straight line"),
        ShortcutEntry::new("Tools", "Code Block Tool", "C")
            .description("Draw a syntax-highlighted code block"),
        ShortcutEntry::new("Tools", "Markdown Tool", "M").description("Draw a Markdown card"),
        ShortcutEntry::new("Tools", "Bookmark Tool", "B").description("Place a canvas bookmark"),
        ShortcutEntry::new("Tools", "Node Tool", "O").description("Place a node on the canvas"),
        ShortcutEntry::new("Tools", "Search & Place Objects", "Shift+A")
            .description("Quick-place nodes, objects, and workflow presets"),
        ShortcutEntry::new("Tools", "Prompt Palette", "Ctrl+Shift+P")
            .description("Open AI Prompt Palette at the bottom of the canvas"),
        ShortcutEntry::new("Tools", "Constrain / Square Draw", "Shift+Drag")
            .description("Keep square aspect or snap line angle"),
        // Edit & Clipboard
        ShortcutEntry::new("Edit & Clipboard", "Undo", "Ctrl+Z"),
        ShortcutEntry::new("Edit & Clipboard", "Redo", "Ctrl+Shift+Z / Ctrl+Y"),
        ShortcutEntry::new("Edit & Clipboard", "Copy", "Ctrl+C"),
        ShortcutEntry::new("Edit & Clipboard", "Cut", "Ctrl+X"),
        ShortcutEntry::new("Edit & Clipboard", "Paste", "Ctrl+V"),
        ShortcutEntry::new("Edit & Clipboard", "Paste in Place", "Ctrl+Shift+V")
            .description("Paste at original world coordinates"),
        ShortcutEntry::new("Edit & Clipboard", "Duplicate", "Ctrl+D"),
        ShortcutEntry::new("Edit & Clipboard", "Duplicate with Wires", "Ctrl+Shift+D")
            .description("Duplicate nodes keeping internal connections"),
        ShortcutEntry::new("Edit & Clipboard", "Copy Style", "Ctrl+Alt+C"),
        ShortcutEntry::new("Edit & Clipboard", "Paste Style", "Ctrl+Alt+V"),
        ShortcutEntry::new("Edit & Clipboard", "Delete Selection", "Delete / Backspace / X"),
        // Selection & Transform
        ShortcutEntry::new("Selection & Transform", "Group / Frame Selection", "Ctrl+G")
            .description("Group objects or frame selected nodes"),
        ShortcutEntry::new("Selection & Transform", "Ungroup Selection", "Ctrl+Shift+G"),
        ShortcutEntry::new("Selection & Transform", "Toggle Edit Mode", "Tab")
            .description("Edit vector path, clipping mask, or ASCII artboard"),
        ShortcutEntry::new(
            "Selection & Transform",
            "Edit Group / Text / Label",
            "Double-click",
        )
        .description("Enter group or start inline editing"),
        ShortcutEntry::new("Selection & Transform", "Rename Frame or Node", "F2"),
        ShortcutEntry::new("Selection & Transform", "Confirm Active Action", "Enter"),
        ShortcutEntry::new("Selection & Transform", "Cancel / Exit Mode", "Esc"),
        ShortcutEntry::new(
            "Selection & Transform",
            "Proportional Content Scale",
            "Ctrl+Drag",
        )
        .description("Scale text, stroke, and corner radius with frame"),
        ShortcutEntry::new("Selection & Transform", "Free Aspect Resize", "Shift+Drag")
            .description("Unlock corner aspect ratio while resizing"),
        ShortcutEntry::new("Selection & Transform", "Duplicate on Drag", "Alt+Drag")
            .description("Drag a copy of selected objects"),
        // Nudge
        ShortcutEntry::new("Nudge", "Nudge Selection (10 px)", "Arrow Keys")
            .description("Move selected objects or path points"),
        ShortcutEntry::new("Nudge", "Fine Nudge (1 px)", "Ctrl+Arrow Keys"),
        ShortcutEntry::new("Nudge", "Coarse Nudge (100 px)", "Shift+Arrow Keys"),
        // Vector Path Editing
        ShortcutEntry::new("Vector Path Editing", "Select Path Points", "A")
            .description("Switch to anchor selection on a vector path"),
        ShortcutEntry::new("Vector Path Editing", "Transform Point Handles", "S")
            .description("Toggle transform handles in path edit mode"),
        ShortcutEntry::new("Vector Path Editing", "Merge Selected Points", "Ctrl+J")
            .description("Join selected path endpoints"),
        ShortcutEntry::new(
            "Vector Path Editing",
            "Delete Selected Points",
            "Delete / Backspace / X",
        )
        .description("Remove active anchors in path edit mode"),
        // Nodes & Wires
        ShortcutEntry::new("Nodes & Wires", "Cut Wires", "Right-Drag")
            .description("Slash across wires to disconnect"),
        ShortcutEntry::new(
            "Nodes & Wires",
            "Insert / Bundle Reroutes",
            "Shift+Click / Shift+Right-Drag",
        )
        .description("Insert or bundle reroute points on wires"),
        // View & Navigation
        ShortcutEntry::new("View & Navigation", "Pan Canvas", "Middle-Drag"),
        ShortcutEntry::new("View & Navigation", "Zoom Canvas", "Scroll Wheel"),
        ShortcutEntry::new("View & Navigation", "Reset Zoom (100%)", "Ctrl+0"),
        ShortcutEntry::new("View & Navigation", "Focus Selection", "F")
            .description("Fit selected objects in view or restore zoom"),
        ShortcutEntry::new("View & Navigation", "Quick Look Preview", "Space")
            .description("Preview selected image or media"),
        ShortcutEntry::new("View & Navigation", "ASCII Artboard Select All", "Ctrl+A")
            .description("Select entire grid in ASCII edit mode"),
        // File
        ShortcutEntry::new("File", "New Document", "Ctrl+N"),
        ShortcutEntry::new("File", "New Window", "Ctrl+Shift+N")
            .description("Open a new Duckx Canvas window"),
        ShortcutEntry::new("File", "Open Document", "Ctrl+O"),
        ShortcutEntry::new("File", "Save", "Ctrl+S"),
        ShortcutEntry::new("File", "Save As", "Ctrl+Shift+S"),
        // Picture-in-Picture
        ShortcutEntry::new("Picture-in-Picture", "Close PiP Window", "Esc"),
        ShortcutEntry::new("Picture-in-Picture", "Reset PiP Zoom & Position", "0"),
        ShortcutEntry::new("Picture-in-Picture", "Zoom PiP In / Out", "+ / -"),
        ShortcutEntry::new("Picture-in-Picture", "Flip PiP Horizontally", "H"),
        ShortcutEntry::new("Picture-in-Picture", "Lock PiP Window", "L"),
        ShortcutEntry::new("Picture-in-Picture", "Adjust PiP Opacity", "Shift+Scroll"),
    ]
}

fn category_icon(category: &str) -> &'static str {
    match category {
        "Tools" => "tools",
        "Edit & Clipboard" => "clipboard",
        "Selection & Transform" => "transform",
        "Nudge" => "arrows-move",
        "Vector Path Editing" => "vector-bezier",
        "Nodes & Wires" => "plug-connected",
        "View & Navigation" => "eye",
        "File" => "file",
        "Picture-in-Picture" => "picture-in-picture",
        _ => "keyboard",
    }
}

fn normalize_key_token(token: &str) -> String {
    token
        .replace("cmd", "ctrl")
        .replace(['+', '/'], " ")
}

/// Returns `true` when every whitespace-separated token in `query` matches the
/// shortcut's label, category, description, or key combination.
pub fn shortcut_matches_query(entry: &ShortcutEntry, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let label = entry.label.to_ascii_lowercase();
    let category = entry.category.to_ascii_lowercase();
    let description = entry
        .description
        .as_ref()
        .map(|d| d.to_ascii_lowercase())
        .unwrap_or_default();
    let keys_raw = entry.keys.to_ascii_lowercase();
    let keys_spaced = keys_raw.replace(['+', '/'], " ");

    for raw_token in trimmed.split_whitespace() {
        let token = raw_token.to_ascii_lowercase();
        let key_alias = normalize_key_token(&token);
        let key_parts: Vec<&str> = key_alias.split_whitespace().collect();
        let alias_matches_keys = !key_parts.is_empty()
            && key_parts.iter().all(|part| {
                let p = if *part == "del" { "delete" } else { *part };
                keys_raw.contains(p) || keys_spaced.contains(p)
            });

        let text_match = label.contains(&token)
            || category.contains(&token)
            || description.contains(&token)
            || keys_raw.contains(&token)
            || keys_spaced.contains(&token)
            || alias_matches_keys;
        if !text_match {
            return false;
        }
    }
    true
}

/// Filters `entries` by `query` and groups matches by category in original order.
pub fn group_filtered_shortcuts<'a>(
    entries: &'a [ShortcutEntry],
    query: &str,
) -> Vec<(SharedString, Vec<&'a ShortcutEntry>)> {
    let mut groups: Vec<(SharedString, Vec<&'a ShortcutEntry>)> = Vec::new();
    for entry in entries {
        if !shortcut_matches_query(entry, query) {
            continue;
        }
        if let Some((_, items)) = groups.iter_mut().find(|(cat, _)| cat == &entry.category) {
            items.push(entry);
        } else {
            groups.push((entry.category.clone(), vec![entry]));
        }
    }
    groups
}

pub(crate) fn render_shortcuts_tab(
    entries: &[ShortcutEntry],
    is_floating: bool,
    theme: &Theme,
    density: Density,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let sizes = density.sizes();
    let query_state = window.use_keyed_state(
        SharedString::from("settings-shortcuts-query"),
        cx,
        |_, _| String::new(),
    );
    let scroll_handle = window
        .use_keyed_state(
            SharedString::from("settings-shortcuts-scroll-handle"),
            cx,
            |_, _| ScrollHandle::new(),
        )
        .read(cx)
        .clone();

    let query = query_state.read(cx).clone();
    let groups = group_filtered_shortcuts(entries, &query);
    let total = entries.len();
    let matched: usize = groups.iter().map(|(_, items)| items.len()).sum();

    let mut search_input = TextInput::new("settings-shortcuts-search", query.clone())
        .icon("search")
        .placeholder("Search tool, action, or key (e.g. Text, Ctrl+D, Shift+A)…")
        .clearable(true)
        .theme(theme.clone())
        .density(density);

    {
        let qs = query_state.clone();
        let sh = scroll_handle.clone();
        search_input = search_input.on_change(move |next, window, cx| {
            qs.update(cx, |q, _| *q = next);
            sh.set_offset(point(px(0.0), px(0.0)));
            window.refresh();
        });
    }
    {
        let qs = query_state;
        let sh = scroll_handle.clone();
        search_input = search_input.on_escape(move |window, cx| {
            let had_query = !qs.read(cx).is_empty();
            if had_query {
                qs.update(cx, |q, _| q.clear());
                sh.set_offset(point(px(0.0), px(0.0)));
                window.refresh();
            }
        });
    }

    let count_label = if query.trim().is_empty() {
        format!("{total}")
    } else {
        format!("{matched} / {total}")
    };

    let search_bar = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(div().flex_1().min_w_0().child(search_input))
                .child(
                    div().flex_shrink_0().child(
                        Badge::new(count_label)
                            .mono()
                            .filled(true)
                            .theme(theme.clone())
                            .density(density),
                    ),
                ),
        );

    let mut list_col = Column::new()
        .fill()
        .gap_large()
        .theme(theme.clone())
        .density(density);

    if groups.is_empty() {
        list_col = list_col.child(
            Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new(format!("No shortcuts match \"{}\".", query.trim()))
                        .sm()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(
                    Text::new("Try searching by tool name, category, or key (e.g. \"Ctrl+D\", \"Shift+A\", \"Text\").")
                        .xs()
                        .muted()
                        .theme(theme.clone()),
                ),
        );
    } else {
        for (category, items) in groups {
            let mut card = Frame::medium()
                .surface(SurfaceKind::Field)
                .bordered(true)
                .fill_width()
                .theme(theme.clone())
                .density(density)
                .child(
                    Row::new()
                        .fill()
                        .justify_between()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Row::new()
                                .gap_small()
                                .theme(theme.clone())
                                .density(density)
                                .child(
                                    div().flex_shrink_0().child(
                                        Icon::new(category_icon(category.as_ref()))
                                            .size(px(sizes.icon_small))
                                            .color(theme.text.secondary)
                                            .theme(theme.clone()),
                                    ),
                                )
                                .child(
                                    Text::new(category.clone())
                                        .md()
                                        .medium()
                                        .primary()
                                        .theme(theme.clone()),
                                ),
                        )
                        .child(
                            Badge::new(format!("{}", items.len()))
                                .mono()
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(Divider::horizontal().theme(theme.clone()));

            for entry in items {
                let mut label_col = div().flex_1().min_w(px(140.0)).flex().flex_col().child(
                    Text::new(entry.label.clone())
                        .sm()
                        .medium()
                        .primary()
                        .theme(theme.clone()),
                );
                if let Some(ref desc) = entry.description {
                    label_col = label_col.child(
                        Text::new(desc.clone())
                            .xs()
                            .muted()
                            .theme(theme.clone()),
                    );
                }

                let mut key_row = Row::new()
                    .wrap()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density);
                for part in entry.keys.split(" / ") {
                    let key_label = part.trim();
                    if !key_label.is_empty() {
                        key_row = key_row.child(
                            Badge::new(key_label.to_string())
                                .mono()
                                .theme(theme.clone())
                                .density(density),
                        );
                    }
                }

                card = card.child(
                    Row::new()
                        .fill()
                        .wrap()
                        .justify_between()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(label_col)
                        .child(div().flex_shrink_0().child(key_row)),
                );
            }

            list_col = list_col.child(card);
        }
    }

    if is_floating {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(theme.frame.gap(FrameTier::Large)))
            .child(div().w_full().flex_shrink_0().child(search_bar))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("settings-shortcuts-scroll")
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_y_scroll()
                            .track_scroll(&scroll_handle)
                            .on_scroll(|_, window, cx| {
                                cx.stop_propagation();
                                window.refresh();
                            })
                            .child(list_col),
                    )
                    .child(
                        ScrollEdgeFade::vertical(&scroll_handle)
                            .surface(SurfaceKind::Modal)
                            .theme(theme.clone())
                            .density(density),
                    ),
            )
            .into_any_element()
    } else {
        Column::new()
            .fill()
            .gap_large()
            .theme(theme.clone())
            .density(density)
            .child(search_bar)
            .child(list_col)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{default_shortcuts, group_filtered_shortcuts, shortcut_matches_query};

    #[test]
    fn default_shortcuts_are_well_formed_and_cover_core_bindings() {
        let entries = default_shortcuts();
        assert!(entries.len() >= 50);
        for entry in &entries {
            assert!(!entry.category.trim().is_empty());
            assert!(!entry.label.trim().is_empty());
            assert!(!entry.keys.trim().is_empty());
        }
        assert!(entries.iter().any(|e| e.label.as_ref() == "Select Tool" && e.keys.as_ref() == "V"));
        assert!(entries.iter().any(|e| e.label.as_ref() == "Duplicate with Wires" && e.keys.as_ref() == "Ctrl+Shift+D"));
        assert!(entries.iter().any(|e| e.label.as_ref() == "Search & Place Objects" && e.keys.as_ref() == "Shift+A"));
        assert!(entries.iter().any(|e| e.label.as_ref() == "Nudge Selection (10 px)"));
    }

    #[test]
    fn shortcut_search_matches_tools_descriptions_and_keys() {
        let entries = default_shortcuts();
        let dup_wires = entries
            .iter()
            .find(|e| e.label.as_ref() == "Duplicate with Wires")
            .expect("Duplicate with Wires");
        assert!(shortcut_matches_query(dup_wires, ""));
        assert!(shortcut_matches_query(dup_wires, "duplicate"));
        assert!(shortcut_matches_query(dup_wires, "connections"));
        assert!(shortcut_matches_query(dup_wires, "Ctrl+Shift+D"));
        assert!(shortcut_matches_query(dup_wires, "ctrl shift d"));
        assert!(shortcut_matches_query(dup_wires, "cmd+shift+d"));
        assert!(!shortcut_matches_query(dup_wires, "ellipse"));

        let delete_entry = entries
            .iter()
            .find(|e| e.label.as_ref() == "Delete Selection")
            .expect("Delete Selection");
        assert!(shortcut_matches_query(delete_entry, "del"));
        assert!(shortcut_matches_query(delete_entry, "backspace"));
    }

    #[test]
    fn group_filtered_shortcuts_preserves_order_and_drops_empty_groups() {
        let entries = default_shortcuts();
        let all_groups = group_filtered_shortcuts(&entries, "");
        assert_eq!(all_groups.len(), 9);
        assert_eq!(all_groups[0].0.as_ref(), "Tools");
        assert_eq!(all_groups[8].0.as_ref(), "Picture-in-Picture");

        let filtered = group_filtered_shortcuts(&entries, "Shift+A");
        assert!(!filtered.is_empty());
        assert!(filtered.iter().all(|(_, items)| !items.is_empty()));
        assert!(filtered
            .iter()
            .flat_map(|(_, items)| items.iter())
            .any(|e| e.label.as_ref() == "Search & Place Objects"));

        assert!(group_filtered_shortcuts(&entries, "no-such-shortcut-xyz").is_empty());
    }
}
