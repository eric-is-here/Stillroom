mod decoder;
mod library;

use eframe::egui::{self, Color32, RichText, TextureHandle};
use decoder::RenderMode;
use library::{Filter, Review, Reviews};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::mpsc,
    thread,
};

const THUMBNAIL_CACHE_LIMIT: usize = 128;
const COLLECTION_ROW_HEIGHT: f32 = 70.0;

struct Photo {
    path: PathBuf,
    key: String,
    bytes: Option<u64>,
    review: Review,
}

impl Photo {
    fn from_path(path: PathBuf) -> Self {
        let (key, bytes) = library::photo_identity(&path);
        Self { path, key, bytes, review: Review::default() }
    }
}

struct Loaded {
    texture: TextureHandle,
    width: u32,
    height: u32,
    camera: String,
    source: &'static str,
}

struct Thumbnail {
    texture: Option<TextureHandle>,
    last_seen: u64,
}

fn collection_row(
    ui: &mut egui::Ui,
    photo: &Photo,
    thumbnail: Option<&TextureHandle>,
    selected: bool,
) -> egui::Response {
    let name = photo.path.file_name().unwrap_or_default().to_string_lossy();
    let size = egui::vec2(ui.available_width(), COLLECTION_ROW_HEIGHT);
    let (row, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, ui.is_enabled(), selected, &name)
    });
    if !ui.is_rect_visible(row) {
        return response;
    }

    let painter = ui.painter().with_clip_rect(row);
    let accent = Color32::from_rgb(161, 202, 184);
    if selected {
        painter.rect_filled(row, 7, Color32::from_rgb(38, 53, 48));
        let indicator = egui::Rect::from_center_size(
            egui::pos2(row.left() + 2.0, row.center().y),
            egui::vec2(3.0, 28.0),
        );
        painter.rect_filled(indicator, 2, accent);
    } else if response.hovered() || response.has_focus() {
        painter.rect_filled(row, 7, ui.visuals().widgets.hovered.weak_bg_fill);
    }

    let tile = egui::Rect::from_center_size(
        egui::pos2(row.left() + 42.0, row.center().y),
        egui::vec2(64.0, 54.0),
    );
    painter.rect_filled(tile, 5, ui.visuals().extreme_bg_color);
    if let Some(texture) = thumbnail {
        let image_size = texture.size_vec2();
        let scale = (tile.width() / image_size.x).min(tile.height() / image_size.y);
        let image_rect = egui::Rect::from_center_size(tile.center(), image_size * scale);
        painter.image(
            texture.id(),
            image_rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    let mut markers = Vec::new();
    if photo.review.rating > 0 {
        markers.push("★".repeat(photo.review.rating.min(5) as usize));
    }
    if photo.review.pick {
        markers.push("Pick".into());
    }
    if photo.review.rejected {
        markers.push("Rejected".into());
    }

    let text_left = tile.right() + 12.0;
    let text_width = (row.right() - text_left - 10.0).max(0.0);
    let filename = egui::WidgetText::from(RichText::new(name.as_ref()).strong()).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        text_width,
        egui::TextStyle::Body,
    );
    let detail = (!markers.is_empty()).then(|| {
        egui::WidgetText::from(markers.join("  ·  ")).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            text_width,
            egui::TextStyle::Small,
        )
    });
    let block_height = filename.size().y + detail.as_ref().map_or(0.0, |text| text.size().y + 4.0);
    let text_top = row.center().y - block_height / 2.0;
    let detail_top = text_top + filename.size().y + 4.0;
    let elided = filename.elided;
    painter.galley(egui::pos2(text_left, text_top), filename, ui.visuals().text_color());
    if let Some(detail) = detail {
        painter.galley(egui::pos2(text_left, detail_top), detail, ui.visuals().weak_text_color());
    }
    if elided { response.on_hover_text(name) } else { response }
}

enum Event {
    Scanned(PathBuf, Result<Vec<Photo>, String>),
    Decoded(u64, PathBuf, Result<Loaded, String>),
    ThumbnailDecoded(u64, PathBuf, Option<TextureHandle>),
    ReviewsLoaded(Result<Reviews, String>),
}

struct Stillroom {
    photos: Vec<Photo>,
    selected: Option<usize>,
    folder: Option<PathBuf>,
    filter: Filter,
    descending: bool,
    reviews: Option<Reviews>,
    review_path: PathBuf,
    reviews_error: Option<String>,
    cache: HashMap<PathBuf, Result<Loaded, String>>,
    cache_order: VecDeque<PathBuf>,
    pending: Vec<(u64, PathBuf)>,
    generation: u64,
    thumbnails: HashMap<PathBuf, Thumbnail>,
    thumbnail_pending: bool,
    folder_generation: u64,
    mode: RenderMode,
    scanning: bool,
    status: String,
    sender: mpsc::Sender<Event>,
    receiver: mpsc::Receiver<Event>,
}

impl Stillroom {
    fn new(context: &eframe::CreationContext<'_>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(24, 27, 24);
        visuals.window_fill = Color32::from_rgb(29, 33, 29);
        visuals.extreme_bg_color = Color32::from_rgb(13, 16, 14);
        visuals.faint_bg_color = Color32::from_rgb(32, 37, 32);
        visuals.selection.bg_fill = Color32::from_rgb(57, 73, 54);
        visuals.selection.stroke.color = Color32::from_rgb(208, 230, 164);
        visuals.widgets.noninteractive.bg_stroke.color = Color32::from_rgb(47, 54, 48);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(35, 40, 35);
        visuals.widgets.inactive.bg_stroke.color = Color32::from_rgb(55, 63, 55);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(45, 53, 44);
        visuals.widgets.hovered.bg_stroke.color = Color32::from_rgb(86, 101, 73);
        visuals.widgets.active.bg_fill = Color32::from_rgb(63, 78, 52);
        visuals.widgets.active.bg_stroke.color = Color32::from_rgb(159, 184, 112);
        context.egui_ctx.set_visuals(visuals);
        context.egui_ctx.style_mut(|style| {
            style.spacing.item_spacing = egui::vec2(9.0, 7.0);
            style.spacing.button_padding = egui::vec2(11.0, 7.0);
            style.spacing.interact_size = egui::vec2(36.0, 28.0);
        });
        let root_path = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("XDG_DATA_HOME").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .unwrap_or_else(std::env::temp_dir)
            .join("Stillroom");
        let review_path = root_path.join("reviews.json");
        let review_path_copy = review_path.clone();
        let (sender, receiver) = mpsc::channel();
        let sender_copy = sender.clone();
        let repaint = context.egui_ctx.clone();
        thread::spawn(move || {
            let _ = sender_copy.send(Event::ReviewsLoaded(Reviews::load(&review_path_copy)));
            repaint.request_repaint();
        });
        Self {
            photos: vec![],
            selected: None,
            folder: None,
            filter: Filter::All,
            descending: false,
            reviews: None,
            review_path,
            reviews_error: None,
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            pending: Vec::new(),
            generation: 0,
            thumbnails: HashMap::new(),
            thumbnail_pending: false,
            folder_generation: 0,
            mode: RenderMode::Review,
            scanning: false,
            status: String::new(),
            sender,
            receiver,
        }
    }

    fn open_folder(&mut self, context: &egui::Context) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let sender = self.sender.clone();
        let context = context.clone();
        thread::spawn(move || {
            let result = rfd::FileDialog::new()
                .set_title("Choose photo folder")
                .pick_folder();
            let event = match result {
                Some(folder) => {
                    let photos = library::scan(&folder).map(|paths| paths.into_iter().map(Photo::from_path).collect());
                    Event::Scanned(folder, photos)
                }
                None => Event::Scanned(PathBuf::new(), Err(String::new())),
            };
            let _ = sender.send(event);
            context.request_repaint();
        });
    }

    fn visible(&self) -> Vec<usize> {
        self.photos
            .iter()
            .enumerate()
            .filter_map(|(index, photo)| self.filter.matches(&photo.review).then_some(index))
            .collect()
    }

    fn navigate(&mut self, delta: isize) {
        let visible = self.visible();
        if visible.is_empty() {
            self.selected = None;
            return;
        }
        let position = self
            .selected
            .and_then(|selected| visible.iter().position(|index| *index == selected));
        let next = position.map_or(0, |position| {
            (position as isize + delta).clamp(0, visible.len() as isize - 1) as usize
        });
        self.selected = Some(visible[next]);
    }

    fn save_review(&mut self) {
        let Some(reviews) = self.reviews.as_mut() else { return };
        if let Some(index) = self.selected {
            let photo = &self.photos[index];
            reviews.0.insert(photo.key.clone(), photo.review.clone());
            let result = std::fs::create_dir_all(self.review_path.parent().unwrap())
                .map_err(|error| error.to_string())
                .and_then(|_| reviews.save(&self.review_path));
            if let Err(error) = result {
                self.status = format!("Review could not be saved: {error}");
            }
            if !self.filter.matches(&photo.review) {
                self.navigate(0);
            }
        }
    }

    fn rate(&mut self, rating: u8) {
        if self.reviews.is_none() { return; }
        if let Some(index) = self.selected {
            let review = &mut self.photos[index].review;
            review.rating = if review.rating == rating { 0 } else { rating };
            review.rejected = false;
            self.save_review();
        }
    }

    fn toggle_pick(&mut self) {
        if self.reviews.is_none() { return; }
        if let Some(index) = self.selected {
            self.photos[index].review.pick = !self.photos[index].review.pick;
            self.save_review();
        }
    }

    fn toggle_reject(&mut self) {
        if self.reviews.is_none() { return; }
        if let Some(index) = self.selected {
            let review = &mut self.photos[index].review;
            review.rejected = !review.rejected;
            if review.rejected {
                review.rating = 0;
            }
            self.save_review();
        }
    }

    fn clear_previews(&mut self) {
        self.generation += 1;
        self.cache.clear();
        self.cache_order.clear();
    }

    fn poll(&mut self) {
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                Event::Scanned(folder, result) => {
                    self.scanning = false;
                    match result {
                        Ok(mut photos) => {
                            if let Some(reviews) = &self.reviews {
                                for photo in &mut photos {
                                    photo.review = reviews.0.get(&photo.key).cloned().unwrap_or_default();
                                }
                            }
                            self.photos = photos;
                            self.selected = (!self.photos.is_empty()).then_some(0);
                            self.folder = Some(folder);
                            self.filter = Filter::All;
                            self.descending = false;
                            self.clear_previews();
                            self.folder_generation += 1;
                            self.thumbnails.clear();
                            self.status = format!("{} photos", self.photos.len());
                        }
                        Err(error) if !error.is_empty() => self.status = error,
                        Err(_) => {}
                    }
                }
                Event::ReviewsLoaded(Ok(reviews)) => {
                    for photo in &mut self.photos {
                        photo.review = reviews.0.get(&photo.key).cloned().unwrap_or_default();
                    }
                    if !self.selected.is_some_and(|index| self.filter.matches(&self.photos[index].review)) {
                        self.selected = self.visible().first().copied();
                    }
                    self.reviews = Some(reviews);
                }
                Event::ReviewsLoaded(Err(error)) => {
                    self.reviews_error = Some(format!("Reviews are read-only: {error}"));
                }
                Event::Decoded(generation, path, loaded) => {
                    self.pending.retain(|(job, file)| *job != generation || file != &path);
                    if generation != self.generation {
                        continue;
                    }
                    while self.cache_order.len() >= 8 {
                        let selected = self.selected.map(|index| &self.photos[index].path);
                        let oldest = self.cache_order.iter().position(|file| Some(file) != selected).unwrap_or(0);
                        self.cache.remove(&self.cache_order.remove(oldest).unwrap());
                    }
                    self.cache_order.push_back(path.clone());
                    self.cache.insert(path, loaded);
                }
                Event::ThumbnailDecoded(generation, path, texture) => {
                    self.thumbnail_pending = false;
                    if generation != self.folder_generation {
                        continue;
                    }
                    if self.thumbnails.len() >= THUMBNAIL_CACHE_LIMIT
                        && let Some(oldest) = self.thumbnails.iter()
                            .min_by_key(|(_, thumbnail)| thumbnail.last_seen)
                            .map(|(path, _)| path.clone())
                    {
                        self.thumbnails.remove(&oldest);
                    }
                    self.thumbnails.insert(path, Thumbnail { texture, last_seen: 0 });
                }
            }
        }
    }

    fn next_load(&self) -> Option<&PathBuf> {
        let index = self.selected?;
        let selected = &self.photos[index].path;
        let path = if self.cache.contains_key(selected) {
            if !self.pending.is_empty() || self.mode != RenderMode::Review { return None; }
            &self.photos[index + 1..].iter().find(|photo| self.filter.matches(&photo.review))?.path
        } else {
            selected
        };
        if self.pending.len() >= 2 || self.cache.contains_key(path)
            || self.pending.iter().any(|(job, file)| *job == self.generation && file == path) {
            return None;
        }
        Some(path)
    }

    fn schedule_load(&mut self, context: &egui::Context) {
        let Some(path) = self.next_load().cloned() else { return; };
        let generation = self.generation;
        self.pending.push((generation, path.clone()));
        let sender = self.sender.clone();
        let context = context.clone();
        let mode = self.mode;
        thread::spawn(move || {
            let result = decoder::decode(&path, mode).map(|preview| {
                let size = [preview.image.width() as usize, preview.image.height() as usize];
                let pixels = egui::ColorImage::from_rgba_unmultiplied(size, preview.image.as_raw());
                Loaded {
                    texture: context.load_texture(path.to_string_lossy(), pixels, egui::TextureOptions::LINEAR),
                    width: preview.width, height: preview.height, camera: preview.camera, source: preview.source,
                }
            });
            let _ = sender.send(Event::Decoded(generation, path, result));
            context.request_repaint();
        });
    }

    fn next_thumbnail(&self, rows: &[usize]) -> Option<PathBuf> {
        if self.thumbnail_pending {
            return None;
        }
        rows.iter()
            .map(|&index| &self.photos[index].path)
            .find(|&path| !self.thumbnails.contains_key(path))
            .cloned()
    }

    fn schedule_thumbnail(&mut self, context: &egui::Context, path: PathBuf) {
        self.thumbnail_pending = true;
        let generation = self.folder_generation;
        let sender = self.sender.clone();
        let context = context.clone();
        thread::spawn(move || {
            let texture = decoder::decode_thumbnail(&path).map(|image| {
                let size = [image.width() as usize, image.height() as usize];
                let pixels = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
                context.load_texture(
                    format!("Thumbnail {}", path.display()),
                    pixels,
                    egui::TextureOptions::LINEAR,
                )
            });
            let _ = sender.send(Event::ThumbnailDecoded(generation, path, texture));
            context.request_repaint();
        });
    }
}

impl eframe::App for Stillroom {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if context.input(|input| input.key_pressed(egui::Key::ArrowRight)) {
            self.navigate(1);
        }
        if context.input(|input| input.key_pressed(egui::Key::ArrowLeft)) {
            self.navigate(-1);
        }
        if context.input(|input| input.key_pressed(egui::Key::P)) {
            self.toggle_pick();
        }
        if context.input(|input| input.key_pressed(egui::Key::X)) {
            self.toggle_reject();
        }
        for (key, rating) in [
            (egui::Key::Num1, 1),
            (egui::Key::Num2, 2),
            (egui::Key::Num3, 3),
            (egui::Key::Num4, 4),
            (egui::Key::Num5, 5),
            (egui::Key::Num0, 0),
        ] {
            if context.input(|input| input.key_pressed(key)) {
                self.rate(rating);
            }
        }
        egui::TopBottomPanel::top("header").show(context, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.heading(RichText::new("Stillroom").color(Color32::from_rgb(218, 236, 181)));
                ui.separator();
                if ui
                    .add_enabled(
                        !self.scanning,
                        egui::Button::new(if self.scanning {
                            "Scanning…"
                        } else {
                            "Open folder"
                        }),
                    )
                    .clicked()
                {
                    self.open_folder(context);
                }
                ui.add_enabled_ui(!self.photos.is_empty(), |ui| {
                    if ui
                        .button(if self.descending { "Name ↓" } else { "Name ↑" })
                        .on_hover_text("Change photo name order")
                        .clicked()
                    {
                        self.photos.reverse();
                        self.descending = !self.descending;
                        self.selected = self.selected.map(|index| self.photos.len() - 1 - index);
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(8.0);
                    let folder = self.folder.as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "No folder selected".into());
                    ui.add(egui::Label::new(RichText::new(folder).weak()).truncate())
                        .on_hover_text(self.folder.as_ref().map(|path| path.display().to_string()).unwrap_or_default());
                });
            });
            ui.add_space(5.0);
        });
        egui::TopBottomPanel::bottom("status").show(context, |ui| {
            ui.horizontal(|ui| {
                let dot = egui::Pos2::new(ui.min_rect().left() + 5.0, ui.min_rect().center().y);
                ui.painter().circle_filled(dot, 3.0, Color32::from_rgb(190, 219, 143));
                ui.label(&self.status);
                if let Some(error) = &self.reviews_error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                ui.separator();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.weak("← → Navigate   1–5 Rate   0 Clear   P Pick   X Reject");
                });
            });
        });
        let next_thumbnail = egui::SidePanel::left("collection")
            .default_width(280.0)
            .width_range(228.0..=420.0)
            .show(context, |ui| {
                ui.add_space(5.0);
                let previous = self.filter;
                let current_label = match self.filter {
                    Filter::All => "All photos",
                    Filter::Unrated => "Unrated",
                    Filter::Rated => "Rated",
                    Filter::Rejected => "Rejected",
                };
                let visible = ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading("Collection");
                        let visible_count = self.visible().len();
                        let total = self.photos.len();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.weak(format!("{visible_count} / {total}"));
                        });
                    });
                    ui.add_space(2.0);
                    egui::ComboBox::from_id_salt("collection_filter")
                        .selected_text(current_label)
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for (value, label) in [
                                (Filter::All, "All photos"),
                                (Filter::Unrated, "Unrated"),
                                (Filter::Rated, "Rated"),
                                (Filter::Rejected, "Rejected"),
                            ] {
                                ui.selectable_value(&mut self.filter, value, label);
                            }
                        });
                    self.visible()
                }).inner;
                let filter_changed = self.filter != previous;
                if filter_changed {
                    self.selected = visible.first().copied();
                }
                ui.add_space(6.0);
                ui.style_mut().spacing.scroll = egui::style::ScrollStyle {
                    bar_inner_margin: 8.0,
                    ..egui::style::ScrollStyle::solid()
                };
                let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if filter_changed {
                    scroll = scroll.vertical_scroll_offset(0.0);
                }
                scroll
                    .show_rows(ui, COLLECTION_ROW_HEIGHT, visible.len(), |ui, rows| {
                        let rows = &visible[rows];
                        let frame = context.cumulative_frame_nr();
                        for &index in rows {
                            let photo = &self.photos[index];
                            let texture = self.thumbnails.get_mut(&photo.path).and_then(|thumbnail| {
                                thumbnail.last_seen = frame;
                                thumbnail.texture.as_ref()
                            });
                            if collection_row(ui, photo, texture, self.selected == Some(index)).clicked() {
                                self.selected = Some(index);
                            }
                        }
                        self.next_thumbnail(rows)
                    })
                    .inner
            })
            .inner;
        egui::SidePanel::right("details").default_width(252.0).width_range(220.0..=380.0).show(context, |ui| {
            ui.add_space(5.0);
            ui.heading("Details");
            ui.add_space(3.0);
            ui.separator();
            if let Some(index) = self.selected {
                let photo = &self.photos[index];
                ui.label(RichText::new(photo.path.file_name().unwrap_or_default().to_string_lossy()).strong().size(15.0));
                ui.label(RichText::new(library::extension(&photo.path).to_uppercase()).small().color(Color32::from_rgb(182, 202, 153)));
                let rating = photo.review.rating;
                ui.add_enabled_ui(self.reviews.is_some(), |ui| {
                ui.add_space(7.0);
                ui.label(RichText::new("Rating").strong());
                ui.horizontal(|ui| { for value in 1..=5 { if ui.selectable_label(rating >= value, "★").clicked() { self.rate(value); } } });
                let photo = &self.photos[index];
                let pick_label = if photo.review.pick { "✓ Picked" } else { "☆ Pick" };
                let reject_label = if photo.review.rejected { "↺ Restore" } else { "× Reject" };
                ui.columns(2, |columns| {
                    if columns[0].button(pick_label).clicked() { self.toggle_pick(); }
                    if columns[1].button(reject_label).clicked() { self.toggle_reject(); }
                });
                });
                ui.separator();
                let photo = &self.photos[index];
                ui.label(RichText::new("Image info").strong());
                if let Some(result) = self.cache.get(&photo.path) {
                    match result {
                        Ok(loaded) => {
                            if !loaded.camera.trim().is_empty() { ui.label(&loaded.camera); }
                            let label = if loaded.source == "Embedded preview" { "Preview: " } else { "" };
                            ui.label(format!("{label}{} × {}", loaded.width, loaded.height));
                            ui.colored_label(if loaded.source == "Embedded preview" { Color32::YELLOW } else { Color32::LIGHT_GREEN }, loaded.source);
                        }
                        Err(error) => { ui.colored_label(Color32::LIGHT_RED, "Preview unavailable"); ui.label(error); }
                    }
                }
                if let Some(bytes) = photo.bytes { ui.label(format!("{:.1} MB", bytes as f64 / 1_048_576.0)); }
                ui.add_space(12.0);
                if library::is_raw(&photo.path) {
                    let old = self.mode;
                    ui.label(RichText::new("RAW rendering").strong());
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.mode, RenderMode::Review, "Fast preview").on_hover_text("Prefer the camera's embedded preview");
                        ui.selectable_value(&mut self.mode, RenderMode::Sensor, "Sensor").on_hover_text("Develop the RAW sensor pixels");
                    });
                    if old != self.mode { self.clear_previews(); }
                }
            } else { ui.weak("Select a photo to see its details."); }
        });
        egui::CentralPanel::default().show(context, |ui| {
            ui.visuals_mut().panel_fill = Color32::from_rgb(14, 17, 15);
            ui.horizontal(|ui| {
                ui.label(RichText::new("PHOTO").small().strong().color(Color32::from_rgb(178, 198, 154)));
                ui.separator();
                if ui.button("‹").on_hover_text("Previous photo").clicked() {
                    self.navigate(-1);
                }
                if ui.button("›").on_hover_text("Next photo").clicked() {
                    self.navigate(1);
                }
                if let Some(index) = self.selected {
                    ui.label(RichText::new(format!("{} / {}", index + 1, self.photos.len())).monospace().small());
                    let photo = &self.photos[index];
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let marker = if photo.review.rejected { ("REJECTED", Color32::from_rgb(235, 161, 145)) }
                            else if photo.review.pick { ("PICKED", Color32::from_rgb(204, 227, 155)) }
                            else if photo.review.rating > 0 { ("RATED", Color32::from_rgb(204, 227, 155)) }
                            else { ("UNRATED", ui.visuals().weak_text_color()) };
                        ui.label(RichText::new(marker.0).small().monospace().color(marker.1));
                    });
                }
            });
            if let Some(index) = self.selected {
                match self.cache.get(&self.photos[index].path) {
                    Some(Ok(loaded)) => {
                        ui.centered_and_justified(|ui| {
                            ui.add(
                                egui::Image::new(&loaded.texture)
                                    .max_size(ui.available_size())
                                    .maintain_aspect_ratio(true),
                            );
                        });
                    }
                    Some(Err(_)) => {
                        ui.centered_and_justified(|ui| {
                            ui.label(RichText::new("Preview unavailable. See Details for the reason.").color(ui.visuals().weak_text_color()));
                        });
                    }
                    None => {
                        ui.centered_and_justified(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Loading photo preview…").weak());
                        });
                    }
                }
            } else {
                ui.vertical_centered(|ui| {
                    ui.add_space(120.0);
                    ui.heading("Your photographs, under review.");
                    ui.label("Choose a folder of RAW, JPEG, TIFF, or other photos.");
                    if ui.button("Choose photo folder").clicked() {
                        self.open_folder(context);
                    }
                });
            }
        });
        self.schedule_load(context);
        if let Some(path) = next_thumbnail {
            self.schedule_thumbnail(context, path);
        }
    }
}

fn main() -> eframe::Result {
    let mut arguments = std::env::args_os().skip(1);
    if let Some(argument) = arguments.next() {
        if argument == "--inspect" || argument == "--inspect-review" {
            let Some(path) = arguments.next() else {
                eprintln!("Usage: stillroom [--inspect | --inspect-review] <photo>");
                std::process::exit(2);
            };
            let mode = if argument == "--inspect" { RenderMode::Sensor } else { RenderMode::Review };
            let start = std::time::Instant::now();
            match decoder::decode(std::path::Path::new(&path), mode) {
                Ok(preview) => println!(
                    "{}",
                    serde_json::json!({
                        "decode_ms": start.elapsed().as_secs_f64() * 1000.0,
                        "width": preview.width,
                        "height": preview.height,
                        "camera": preview.camera,
                        "source": preview.source,
                        "preview_width": preview.image.width(),
                        "preview_height": preview.image.height(),
                    })
                ),
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
        eprintln!("Usage: stillroom [--inspect | --inspect-review] <photo>");
        std::process::exit(2);
    }
    let icon = image::load_from_memory_with_format(
        include_bytes!("icon.png"),
        image::ImageFormat::Png,
    )
    .expect("embedded application icon must be a valid PNG")
    .into_rgba8();
    let (width, height) = icon.dimensions();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(egui::IconData {
                rgba: icon.into_raw(),
                width,
                height,
            })
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([800.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Stillroom · Photo Review",
        options,
        Box::new(|context| Ok(Box::new(Stillroom::new(context)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reviewer(root: &std::path::Path) -> Stillroom {
        let (sender, receiver) = mpsc::channel();
        Stillroom {
            photos: (0..3)
                .map(|index| Photo {
                    path: root.join(format!("photo{index}.arw")),
                    key: format!("photo{index}"),
                    bytes: None,
                    review: Review::default(),
                })
                .collect(),
            selected: Some(0),
            folder: None,
            filter: Filter::All,
            descending: false,
            reviews: Some(Reviews::default()),
            review_path: root.join("reviews.json"),
            reviews_error: None,
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            pending: Vec::new(),
            generation: 0,
            thumbnails: HashMap::new(),
            thumbnail_pending: false,
            folder_generation: 0,
            mode: RenderMode::Review,
            scanning: false,
            status: String::new(),
            sender,
            receiver,
        }
    }

    #[test]
    fn visible_thumbnail_loads_without_selecting_its_photo() {
        use eframe::App;

        let root = tempfile::tempdir().unwrap();
        let mut app = reviewer(root.path());
        let visible = root.path().join("visible.png");
        image::RgbaImage::new(192, 96).save(&visible).unwrap();
        app.photos[0] = Photo::from_path(visible.clone());
        app.photos.extend((3..24).map(|index| Photo::from_path(root.path().join(format!("photo{index}.arw")))));
        let offscreen = app.photos[23].path.clone();
        app.selected = None;
        let context = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 820.0))),
            ..Default::default()
        };

        let _ = context.run(input.clone(), |context| app.update(context, &mut frame));
        let event = app.receiver.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(matches!(&event, Event::ThumbnailDecoded(_, path, Some(_)) if path == &visible));
        app.sender.send(event).unwrap();
        let output = context.run(input.clone(), |context| app.update(context, &mut frame));

        let thumbnail = app.thumbnails[&visible].texture.as_ref().unwrap();
        assert_eq!(thumbnail.size(), [96, 48]);
        let drawn = context.tessellate(output.shapes, output.pixels_per_point);
        let thumbnail_mesh = drawn.iter().find_map(|primitive| match &primitive.primitive {
            egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == thumbnail.id() => Some(mesh),
            _ => None,
        }).unwrap();
        assert!(!app.thumbnails.contains_key(&offscreen));
        assert!(app.selected.is_none());

        let thumbnail_bounds = thumbnail_mesh.calc_bounds();
        let row_end = egui::pos2(thumbnail_bounds.right() + 147.0, thumbnail_bounds.center().y);
        let mut click = input;
        click.events.push(egui::Event::PointerMoved(row_end));
        for pressed in [true, false] {
            click.events.push(egui::Event::PointerButton {
                pos: row_end,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let _ = context.run(click, |context| app.update(context, &mut frame));
        assert_eq!(app.selected, Some(0));
    }

    #[test]
    fn lookahead_respects_filter_and_prioritizes_new_selection() {
        let root = tempfile::tempdir().unwrap();
        let mut app = reviewer(root.path());
        let paths: Vec<_> = app.photos.iter().map(|photo| photo.path.clone()).collect();
        assert_eq!(app.next_load(), Some(&paths[0]));
        app.cache.insert(paths[0].clone(), Err("unsupported".into()));
        app.filter = Filter::Unrated;
        app.photos[1].review.rejected = true;
        assert_eq!(app.next_load(), Some(&paths[2]));
        app.pending.push((app.generation, paths[2].clone()));
        app.selected = Some(2);
        assert_eq!(app.next_load(), None);
        app.filter = Filter::All;
        app.selected = Some(1);
        assert_eq!(app.next_load(), Some(&paths[1]));
        app.clear_previews();
        app.sender.send(Event::Decoded(0, paths[2].clone(), Err("late".into()))).unwrap();
        app.poll();
        assert!(app.cache.is_empty());
        assert!(app.pending.is_empty());
    }

    #[test]
    fn loading_reviews_after_scan_restores_ratings_without_early_writes() {
        let root = tempfile::tempdir().unwrap();
        let mut app = reviewer(root.path());
        app.reviews = None;
        app.rate(1);
        assert_eq!(app.photos[0].review.rating, 0);
        assert!(!app.review_path.exists());
        let mut reviews = Reviews::default();
        reviews.0.insert("photo0".into(), Review { rating: 4, ..Default::default() });
        app.sender.send(Event::ReviewsLoaded(Ok(reviews))).unwrap();
        app.poll();
        assert_eq!(app.photos[0].review.rating, 4);
    }

    #[test]
    fn navigation_skips_photos_outside_the_active_filter() {
        let root = tempfile::tempdir().unwrap();
        let mut app = reviewer(root.path());
        app.photos[1].review.rejected = true;
        app.filter = Filter::Unrated;
        app.navigate(1);
        assert_eq!(app.selected, Some(2));
        app.navigate(1);
        assert_eq!(app.selected, Some(2));
        app.navigate(-1);
        assert_eq!(app.selected, Some(0));
    }

    #[test]
    fn rejecting_clears_rating_and_persists_the_review() {
        let root = tempfile::tempdir().unwrap();
        let mut app = reviewer(root.path());
        app.rate(5);
        app.toggle_pick();
        app.toggle_reject();
        let saved = Reviews::load(&app.review_path).unwrap();
        assert_eq!(saved.0["photo0"].rating, 0);
        assert!(saved.0["photo0"].rejected);
        assert!(saved.0["photo0"].pick);
    }

    #[test]
    fn removing_the_last_photo_from_a_filter_clears_selection() {
        let root = tempfile::tempdir().unwrap();
        let mut app = reviewer(root.path());
        app.rate(3);
        app.filter = Filter::Rated;
        app.rate(3);
        assert!(app.selected.is_none());
    }
}
