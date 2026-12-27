//! File › Home and File › Open: the greeting with templates and recent documents, and the Open
//! page's Browse buttons over the same recent list.

use std::borrow::Cow;
use std::path::PathBuf;

use craft::behavior::{ColumnKey, ColumnWidth, Flow, IconId, Proposal, SelectionChange, keyed};
use craft::theme::variant::Tone;
use craft::theme::{Emphasis, Variant};
use craft::ui::buttons::Button;
use craft::ui::contract::{
    ActivateOn, Bind, BodyCx, CollectionEvent, ColumnSpec, CommandSet as _, Commands as _, Gap, Props as _, Remember as _, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing, clicked,
};
use craft::ui::display::{Badge, Elide, Picture, PictureSize, Shade, Text};
use craft::ui::list::{LeadColumn, ListRow, RowEvent, ThumbAspect, ThumbPoints, ThumbSize, TrailingFace, TrailingPart};
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Env, Label, ThemeScope};
use craft::ui::shell::{
    RecentFile, RecentSort, RecentView, ShellWords, StartAction, StartLayout, StartPlace, StartRecentCommands, StartScreen, Template,
};
use craft::ui::table::Table;
use egui::Ui;
use serde_json::json;

use super::{HOME_TEMPLATES, TEMPLATES, TemplateThumbs, error_line, heading, label, open_recent, subheading};
use crate::WordApp;

/// A template card for each of `list` (display label, `file.new` id), named in the interface language.
pub(super) fn template_cards(list: &[(&str, &str)]) -> Vec<Template> {
    list.iter().map(|(name, id)| Template::new(*id, crate::i18n::tc("template", name).to_string(), "")).collect()
}

/// Runs what the user did on a start screen or recent list. A failed open stays on the page as its
/// error (`BackstageState::open_error`); a later success clears it.
fn run_actions(app: &mut WordApp, actions: Vec<StartAction>) {
    for action in actions {
        match action {
            StartAction::New | StartAction::MoreTemplates => app.ui.backstage_page = "new".into(),
            StartAction::Open => {
                let _ = app.run("ui.openFileDialog", json!({}));
            }
            StartAction::OpenRecent(path) => {
                let failed = open_recent(app, &path.to_string_lossy()).err();
                if failed.is_none() {
                    app.canvas.focus_page_after_pass();
                }
                app.backstage_state.open_error = failed;
            }
            StartAction::RemoveRecent(path) => {
                let _ = app.run("ui.recentRemove", json!({"path": path.to_string_lossy()}));
            }
            StartAction::ClearRecent => {
                let _ = app.run("ui.recentClear", json!({}));
            }
            StartAction::UseTemplate(id) => {
                let _ = app.run("file.new", json!({"template": id}));
                app.ui.backstage = false;
                app.canvas.focus_page_after_pass();
            }
            // Pins, folders and reveal are not part of File.
            _ => {}
        }
    }
}

/// Home: a greeting, Blank plus a short row of templates with a link to New, then Recent.
pub(super) fn home(ui: &mut Ui, app: &mut WordApp) {
    use craft::ui::buttons::Link;

    use super::{Pad, Row, Stack, SurfaceKind, TypeRole};

    // The fixed-zoom template grid leaves one inline gap before the first card.
    fn aligned(ui: &mut Ui, mut body: impl FnMut(&mut Ui)) {
        let _ = Row::new().fill_width().gap(Gap::None).show(ui, |ui, _| {
            ui.add_space(Env::of(ui).tokens.space.gap.inline);
            body(ui);
        });
    }

    let ctx = ui.ctx().clone();
    let hour = wordcraft_engine::cmd::local_now().3.0;
    let greeting = if hour < 12 {
        "Good morning"
    } else if hour < 18 {
        "Good afternoon"
    } else {
        "Good evening"
    };
    if let Some(error) = app.backstage_state.open_error.clone() {
        error_line(ui, &error);
    }
    let mut actions = Vec::new();
    let cards = template_cards(&TEMPLATES[..HOME_TEMPLATES.min(TEMPLATES.len())]);
    let source = TemplateThumbs::of(app, &ctx);
    let mut templates = Vec::new();
    let (mut view, mut sort) = (RecentView::List, RecentSort::Opened);
    let out = StartScreen::new(Bind::bound(&mut view), Bind::bound(&mut sort), &[])
        .layout(StartLayout::Greeting)
        // The File rail beside the page has New and Open; production's Home had no second pair.
        .offers_new(false)
        .offers_open(false)
        .section(StartPlace::BeforeRecent, |ui, _| {
            aligned(ui, |ui| {
                let _ = Text::new(label(greeting)).role(TypeRole::PageTitle).show(ui);
            });
            templates.extend(super::new_page::built_in_templates(ui, &cards, &source, true));
        })
        // Keep both File pages' recent rows alike, inside the greeting's scroll area on Home.
        .max_recent(0)
        .section(StartPlace::AfterSections, |ui, _| {
            aligned(ui, |ui| {
                let _ = Stack::new().fill_width().gap(Gap::Section).show(ui, |ui, _| {
                    // A link's text contrast is defined on a panel.
                    let panel = Stack::new().id_salt("more-templates-panel").surface(SurfaceKind::Panel).pad(Pad::Control);
                    let more = panel.show(ui, |ui, _| clicked(&Link::new(label("More templates →")).id_salt("more-templates").show(ui)));
                    if more.inner == Some(true) {
                        actions.push(StartAction::MoreTemplates);
                    }
                    if app.ui.recent_shown() > 0 {
                        actions.extend(recent_list(ui, app));
                    }
                });
            });
        })
        .show(ui);
    run_actions(app, out.actions);
    run_actions(app, templates.into_iter().map(StartAction::UseTemplate).collect());
    run_actions(app, actions);
}

/// Open: Browse for a file, then the recent documents.
pub(super) fn open(ui: &mut Ui, app: &mut WordApp) {
    heading(ui, "Open");
    if clicked(&Button::new(label("Browse…")).id_salt("open-browse").show(ui)) {
        let _ = app.run("ui.openFileDialog", json!({}));
    }
    // Keep WordCraft's own in-app browser available on every desktop platform, alongside
    // the native system picker, so the File tab has one consistent browsing route.
    #[cfg(not(target_arch = "wasm32"))]
    if clicked(
        &Button::new(label("Browse in WordCraft…"))
            .id_salt("open-browse-own")
            .tooltip(tl!("Browse local folders with WordCraft's built-in file browser.").to_owned())
            .show(ui),
    ) {
        let _ = app.run("ui.fileBrowser", json!({"purpose": "open"}));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if app.object_pick_pending() && clicked(&Button::new(label("Continue Insert Object…")).id_salt("open-recover-object").show(ui)) {
        let _ = app.run("ui.fileBrowser", json!({"purpose": "object"}));
    }
    if let Some(error) = app.backstage_state.open_error.clone() {
        error_line(ui, &error);
    }
    office_explorer(ui, app);
    let actions = recent_list(ui, app);
    run_actions(app, actions);
}


/// Load the current workspace folder only when its root or path has changed, or when
/// the user explicitly refreshes. Filesystem access stays in the engine command.
fn load_office_explorer(app: &mut WordApp) {
    let configured_root = app.session.prefs.office_workspace_root.clone();
    {
        let state = &mut app.backstage_state.office_explorer;
        if state.configured_root != configured_root {
            state.configured_root = configured_root.clone();
            state.canonical_root = None;
            state.current_path = configured_root.clone();
            state.entries.clear();
            state.error = None;
            state.truncated = false;
            state.loaded = false;
        }
        if configured_root.is_none() || state.loaded {
            return;
        }
    }

    let (root, path) = {
        let state = &app.backstage_state.office_explorer;
        let root = state.canonical_root.clone().or_else(|| state.configured_root.clone());
        let path = state.current_path.clone().or_else(|| state.configured_root.clone());
        let (Some(root), Some(path)) = (root, path) else { return };
        (root, path)
    };

    let result = app.session.run(
        "file.listDirectory",
        &json!({ "root": root, "path": path, "limit": 200 }),
    );
    let state = &mut app.backstage_state.office_explorer;
    match result {
        Ok(value) => {
            let canonical_root = value
                .get("root")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(&root)
                .to_string();
            let current_path = value
                .get("path")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(&path)
                .to_string();
            let entries = value
                .get("entries")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|entry| {
                    Some(super::OfficeExplorerEntry {
                        name: entry.get("name")?.as_str()?.to_string(),
                        path: entry.get("path")?.as_str()?.to_string(),
                        directory: entry.get("kind")?.as_str()? == "directory",
                        size: entry.get("size").and_then(serde_json::Value::as_u64).unwrap_or(0),
                    })
                })
                .collect();
            state.canonical_root = Some(canonical_root);
            state.current_path = Some(current_path);
            state.entries = entries;
            state.truncated = value.get("truncated").and_then(serde_json::Value::as_bool).unwrap_or(false);
            state.error = None;
            state.loaded = true;
        }
        Err(error) => {
            state.entries.clear();
            state.error = Some(error);
            state.loaded = true;
        }
    }
}

/// Word-style Office Explorer embedded in File › Open. The WordCraft picker and Recent
/// list remain available; choosing a listed document still opens through WordCraft's
/// normal open flow and unsaved-changes guard.
fn office_explorer(ui: &mut Ui, app: &mut WordApp) {
    load_office_explorer(app);

    let configured_root = app.session.prefs.office_workspace_root.clone();
    subheading(ui, "Office workspace");

    if configured_root.is_none() {
        let _ = Text::new(label("Choose a local office folder to browse its contracts here.")).show(ui);
        if clicked(&Button::new(label("Configure Office workspace…")).id_salt("office-explorer-configure").show(ui)) {
            let _ = app.run("file.options", json!({ "pane": "advanced" }));
        }
        return;
    }

    let mut navigate_to: Option<String> = None;
    let mut open_file: Option<String> = None;
    let mut refresh = false;
    let mut change_workspace = false;
    {
        let state = &mut app.backstage_state.office_explorer;
        let root = state.canonical_root.as_deref().or(state.configured_root.as_deref()).unwrap_or_default();
        let current = state.current_path.as_deref().unwrap_or(root);
        let _ = super::Row::new().fill_width().gap(Gap::Tight).show(ui, |ui, _| {
            if clicked(&Button::new(label("Up")).id_salt("office-explorer-up").enabled(current != root).show(ui)) {
                navigate_to = std::path::Path::new(current)
                    .parent()
                    .filter(|parent| parent.starts_with(root))
                    .map(|parent| parent.to_string_lossy().into_owned());
            }
            if clicked(&Button::new(label("Refresh")).id_salt("office-explorer-refresh").show(ui)) {
                refresh = true;
            }
            if clicked(&Button::new(label("Change workspace…")).id_salt("office-explorer-change-workspace").show(ui)) {
                change_workspace = true;
            }
        });

        let direction = if crate::i18n::current().rtl() {
            craft::i18n::Direction::Rtl
        } else {
            craft::i18n::Direction::Ltr
        };
        let shown_path = craft::i18n::path(current, direction);
        let _ = Text::new(tl!("Folder: {path}").replace("{path}", &shown_path)).shade(Shade::Muted).show(ui);

        let _ = egui::TextEdit::singleline(&mut state.query)
            .hint_text(tl!("Search this folder").to_string())
            .desired_width(ui.available_width().min(420.0))
            .show(ui);

        if let Some(error) = state.error.clone() {
            error_line(ui, &error);
        } else {
            let query = state.query.trim().to_lowercase();
            let visible: Vec<_> = state
                .entries
                .iter()
                .filter(|entry| query.is_empty() || entry.name.to_lowercase().contains(&query))
                .cloned()
                .collect();

            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                egui::Grid::new("office-explorer-entries").striped(true).show(ui, |ui| {
                    ui.label(tl!("Name"));
                    ui.label(tl!("Type"));
                    ui.label(tl!("Size"));
                    ui.end_row();

                    for entry in &visible {
                        let title = if entry.directory {
                            format!("📁 {}", entry.name)
                        } else {
                            format!("📄 {}", entry.name)
                        };
                        if ui.link(title).clicked() {
                            if entry.directory {
                                navigate_to = Some(entry.path.clone());
                            } else {
                                open_file = Some(entry.path.clone());
                            }
                        }
                        ui.label(if entry.directory { tl!("Folder") } else { tl!("File") });
                        ui.label(if entry.directory { String::new() } else { format!("{} B", entry.size) });
                        ui.end_row();
                    }
                });
            });

            if visible.is_empty() {
                let message = if state.entries.is_empty() {
                    "This folder is empty."
                } else {
                    "No items match your search."
                };
                let _ = Text::new(label(message)).shade(Shade::Muted).show(ui);
            }
            if state.truncated {
                let _ = Text::new(label("Only the first 200 items are shown. Use WordCraft's browser to browse the rest."))
                    .shade(Shade::Muted)
                    .show(ui);
            }
        }
    }

    if refresh {
        app.backstage_state.office_explorer.loaded = false;
        app.backstage_state.office_explorer.error = None;
        load_office_explorer(app);
    }
    if change_workspace {
        let _ = app.run("file.options", json!({ "pane": "advanced" }));
    }
    if let Some(path) = navigate_to {
        let state = &mut app.backstage_state.office_explorer;
        state.current_path = Some(path);
        state.loaded = false;
        state.error = None;
        load_office_explorer(app);
    }
    if let Some(path) = open_file {
        let failed = open_recent(app, &path).err();
        if failed.is_none() {
            app.canvas.focus_page_after_pass();
        }
        app.backstage_state.open_error = failed;
    }
}

fn recent_list(ui: &mut Ui, app: &mut WordApp) -> Vec<StartAction> {
    // Older browser preferences can still contain names. Neither File page can reopen them (#7338).
    if app.browser_saves() {
        return Vec::new();
    }
    // Only this section uses the roomier text and file icons.
    super::Stack::new()
        .fill_width()
        .gap(Gap::Stack)
        .theme(ThemeScope::new().density(craft::theme::Size::Comfortable))
        .command_scope(StartRecentCommands::SCOPE)
        .show(ui, |ui, cx| recent_rows(ui, cx, app))
        .inner
        .unwrap_or_default()
}

const NAME: ColumnKey = ColumnKey::new("name");
const MODIFIED: ColumnKey = ColumnKey::new("modified");
const REMOVE: TrailingPart = TrailingPart::new(0);

/// Table's built-in headers offer column actions. These two captions only describe the fixed layout.
fn recent_headers(ui: &mut Ui, date_width: f32, modified: &Label) {
    let env = Env::of(ui);
    let height = env.tokens.typography.label.line_height;
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), height));
    let (date, name) = Flow::new(rect, env.direction.is_rtl()).take_end(date_width);
    for (text, cell) in [(label("Name"), name.rect()), (modified.clone(), date)] {
        let inset = env.tokens.space.gap.inline.min(cell.width() * 0.5);
        let caption = Text::new(text).role(super::TypeRole::Label).shade(Shade::Muted).elide(Elide::End);
        let response = caption.show_at(ui, cell.shrink2(egui::vec2(inset, 0.0)));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_role(egui::accesskit::Role::ColumnHeader);
            node.clear_value();
        });
    }
}

fn recent_rows(ui: &mut Ui, cx: &mut BodyCx<'_>, app: &mut WordApp) -> Vec<StartAction> {
    let recent = super::recent::files(ui, app);
    let env = Env::of(ui);
    let words = env.words::<ShellWords>();
    // A single collection has a label, not a tab switcher.
    let mut badge = Badge::new(label("Recent")).variant(Variant::look(Emphasis::Solid, Tone::Accent));
    let gap = env.tokens.space.gap.inline;
    let size = badge.measure_in(ui, Proposal::Ideal) + egui::vec2(2.0 * gap, gap);
    let (_, rect) = ui.allocate_space(egui::vec2(size.x.min(ui.available_width()), size.y));
    let _ = badge.show_at(ui, rect);
    if recent.is_empty() {
        let empty = label("Documents you open will show up here.");
        let _ = Text::new(empty).shade(Shade::Muted).show(ui);
        return Vec::new();
    }
    let mut lead = cx.keep::<Option<PathBuf>>().clone().filter(|path| recent.iter().any(|f| &f.path == path));
    let mut actions = Vec::new();
    while let Some((command, _)) = cx.take_command::<StartRecentCommands>() {
        match (command, lead.as_ref()) {
            (StartRecentCommands::Open, Some(path)) => actions.push(StartAction::OpenRecent(path.clone())),
            (StartRecentCommands::Remove, Some(path)) => actions.push(StartAction::RemoveRecent(path.clone())),
            (StartRecentCommands::Clear, _) => actions.push(StartAction::ClearRecent),
            _ => {}
        }
    }

    let modified = label("Last Modified");
    // Reserve the same row height independently of the decorative file type icon.
    let row_height = ThumbSize::Custom(ThumbPoints::new(env.tokens.size.thumb.lg.round() as u16));
    let control = env.tokens.size.control.md;
    let date_width = control * if ui.available_width() >= 14.0 * control { 5.0 } else { 4.5 };
    recent_headers(ui, date_width, &modified);
    let columns = vec![
        ColumnSpec::new(NAME, label("Name"), ColumnWidth::fill(1.0)),
        ColumnSpec::new(MODIFIED, modified.clone(), ColumnWidth::Fixed(date_width)),
    ];
    let files = keyed(&recent, |file: &RecentFile| file.path.clone()).with_text(|file| Cow::Borrowed(file.name.as_str()));
    let table = Table::<PathBuf>::new(label("Recent"), columns)
        .header(false)
        .select(SelectMode::Single)
        .deletable(true)
        .activate(ActivateOn::Click)
        .sizing(Sizing::FillWidth)
        .natural_height(true)
        .show_items(ui, &files, &mut |path, icx| {
            let Some(file) = recent.iter().find(|f| &f.path == path) else { return ListRow::new(Label::Empty) };
            let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
            let remove = words.remove_recent.fill(&[("name", file.name.as_str())]);
            let close = TrailingFace::Icon(IconSpec::svg(IconId::new("close")));
            // A thumbnail slot always draws a frame. The paper is the icon's own outline.
            let icon = Picture::painter(Label::Empty, ThumbAspect::new(15, 16), super::recent::file_icon(file))
                .extent(PictureSize::Thumb(ThumbSize::Medium));
            let row = ListRow::new(file.name.clone())
                .cells(icx.cells())
                .layer(true)
                .detail(folder.clone())
                .tooltip(path.display().to_string())
                .trailing_part_revealed(REMOVE, close, remove)
                .thumb_height(row_height)
                .lead_column(LeadColumn::new(Label::Empty).field(icon, |_| {}));
            let Some(date) = &file.note else { return row };
            let name = crate::i18n::fmt(
                tl!("{name}, {folder}, {column} {date}"),
                &[("name", file.name.as_str()), ("folder", folder.as_str()), ("column", modified.as_str()), ("date", date.as_str())],
            );
            row.cell(MODIFIED, date.clone()).cell_muted(MODIFIED).accessible_name(name)
        });
    for event in table.events {
        match event {
            CollectionEvent::Activate(path) => {
                lead = Some(path.clone());
                actions.push(StartAction::OpenRecent(path));
            }
            CollectionEvent::LeadMoved { key, .. } => lead = Some(key),
            CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } if !keys.is_empty() => lead = keys.into_iter().last(),
            CollectionEvent::Delete(paths) => actions.extend(paths.into_iter().map(StartAction::RemoveRecent)),
            CollectionEvent::Item(path, RowEvent::Trailing { part, .. }) if part == REMOVE => actions.push(StartAction::RemoveRecent(path)),
            _ => {}
        }
    }
    // The row that opened the menu can differ from the keyboard lead. The collection
    // keeps that row available for the lifetime of the menu.
    if let Some(path) = table.menu.as_ref().map(|menu| &menu.key).or(lead.as_ref()) {
        let _ = Menu::context(words.recent_menu.clone(), &table.response).show(ui, |ui, _| {
            let _ = MenuItem::command(StartRecentCommands::Open).show(ui);
            if MenuItem::new(tl!("Copy path").to_string()).show(ui).ran {
                let result = app.run("ui.recentCopyPath", json!({"path": path.to_string_lossy()}));
                app.backstage_state.open_error = result.err();
            }
            let _ = MenuItem::command(StartRecentCommands::Remove).show(ui);
            let _ = MenuItem::command(StartRecentCommands::Clear).show(ui);
        });
    }
    *cx.keep::<Option<PathBuf>>() = lead;
    actions
}
