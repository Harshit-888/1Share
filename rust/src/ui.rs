use std::f32::consts::PI;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::epaint::PathShape;
use egui::style::ScrollStyle;
use egui::{
    Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Id, Layout,
    Margin, Order, Pos2, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, WidgetType,
};

use crate::state::{
    direct_address, SafeInsets, ServerStatus, ShareState, ADDRESS, SIGN_IN_ADDRESS, USERNAME,
};
use crate::{ShareEngine, UiSnapshot};

static ROBOTO_REGULAR: &[u8] = include_bytes!("../assets/fonts/Roboto-Regular.ttf");
static ROBOTO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Roboto-Medium.ttf");
static ROBOTO_BOLD: &[u8] = include_bytes!("../assets/fonts/Roboto-Bold.ttf");

const FONT_MEDIUM: &str = "medium";
const FONT_BOLD: &str = "bold";

fn font_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn font_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_MEDIUM.into()))
}

fn font_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_BOLD.into()))
}

fn font_mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

fn install_fonts_and_style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "roboto-regular".to_owned(),
        Arc::new(FontData::from_static(ROBOTO_REGULAR)),
    );
    fonts.font_data.insert(
        "roboto-medium".to_owned(),
        Arc::new(FontData::from_static(ROBOTO_MEDIUM)),
    );
    fonts.font_data.insert(
        "roboto-bold".to_owned(),
        Arc::new(FontData::from_static(ROBOTO_BOLD)),
    );

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "roboto-regular".to_owned());
    }
    fonts.families.insert(
        FontFamily::Name(FONT_MEDIUM.into()),
        ["roboto-medium".to_owned()]
            .into_iter()
            .chain(fonts.families[&FontFamily::Proportional].iter().cloned())
            .collect(),
    );
    fonts.families.insert(
        FontFamily::Name(FONT_BOLD.into()),
        ["roboto-bold".to_owned()]
            .into_iter()
            .chain(fonts.families[&FontFamily::Proportional].iter().cloned())
            .collect(),
    );
    ctx.set_fonts(fonts);

    ctx.style_mut(|style| {
        style.wrap_mode = Some(egui::TextWrapMode::Wrap);
        style.spacing.scroll = ScrollStyle {
            floating: true,
            bar_width: 0.0,
            handle_min_length: 0.0,
            bar_inner_margin: 0.0,
            bar_outer_margin: 0.0,
            ..ScrollStyle::floating()
        };
    });
}

#[derive(Clone, Copy)]
struct Palette {
    primary: Color32,
    on_primary: Color32,
    primary_container: Color32,
    on_primary_container: Color32,
    secondary_container: Color32,
    on_secondary_container: Color32,
    tertiary_container: Color32,
    on_tertiary_container: Color32,
    error_container: Color32,
    on_error_container: Color32,
    surface: Color32,
    on_surface: Color32,
    on_surface_variant: Color32,
    surface_container_low: Color32,
    surface_container: Color32,
    surface_container_high: Color32,
    outline_variant: Color32,
}

impl Palette {
    fn for_theme(dark: bool) -> Self {
        if dark {
            Self {
                primary: Color32::from_rgb(0xC9, 0xBF, 0xFF),
                on_primary: Color32::from_rgb(0x30, 0x23, 0x70),
                primary_container: Color32::from_rgb(0x3F, 0x34, 0x7D),
                on_primary_container: Color32::from_rgb(0xEC, 0xE5, 0xFF),
                secondary_container: Color32::from_rgb(0x31, 0x49, 0x57),
                on_secondary_container: Color32::from_rgb(0xD5, 0xEB, 0xF8),
                tertiary_container: Color32::from_rgb(0x24, 0x4D, 0x3D),
                on_tertiary_container: Color32::from_rgb(0xD4, 0xF5, 0xE3),
                error_container: Color32::from_rgb(0x8C, 0x1D, 0x18),
                on_error_container: Color32::from_rgb(0xF9, 0xDE, 0xDC),
                surface: Color32::from_rgb(0x14, 0x12, 0x21),
                on_surface: Color32::from_rgb(0xEC, 0xE6, 0xFB),
                on_surface_variant: Color32::from_rgb(0xCE, 0xC5, 0xE3),
                surface_container_low: Color32::from_rgb(0x1E, 0x1A, 0x30),
                surface_container: Color32::from_rgb(0x24, 0x1F, 0x36),
                surface_container_high: Color32::from_rgb(0x2D, 0x27, 0x41),
                outline_variant: Color32::from_rgb(0x49, 0x42, 0x5B),
            }
        } else {
            Self {
                primary: Color32::from_rgb(0x51, 0x44, 0xA9),
                on_primary: Color32::WHITE,
                primary_container: Color32::from_rgb(0xE5, 0xDE, 0xFF),
                on_primary_container: Color32::from_rgb(0x20, 0x14, 0x5F),
                secondary_container: Color32::from_rgb(0xD9, 0xEA, 0xF5),
                on_secondary_container: Color32::from_rgb(0x14, 0x2E, 0x3A),
                tertiary_container: Color32::from_rgb(0xBD, 0xEE, 0xD6),
                on_tertiary_container: Color32::from_rgb(0x0D, 0x38, 0x29),
                error_container: Color32::from_rgb(0xF9, 0xDE, 0xDC),
                on_error_container: Color32::from_rgb(0x41, 0x0E, 0x0B),
                surface: Color32::from_rgb(0xFA, 0xF8, 0xFF),
                on_surface: Color32::from_rgb(0x1B, 0x19, 0x30),
                on_surface_variant: Color32::from_rgb(0x50, 0x4B, 0x66),
                surface_container_low: Color32::from_rgb(0xF1, 0xED, 0xFA),
                surface_container: Color32::from_rgb(0xEC, 0xE7, 0xF5),
                surface_container_high: Color32::from_rgb(0xE5, 0xDF, 0xF1),
                outline_variant: Color32::from_rgb(0xD1, 0xC9, 0xE0),
            }
        }
    }
}

pub struct NarzoApp {
    engine: Arc<ShareEngine>,
    show_storage_sheet: bool,
    show_settings_sheet: bool,
    copied_until: Option<Instant>,
    snackbar_until: Option<Instant>,
    last_feedback: Option<String>,
}

impl NarzoApp {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Arc<ShareEngine>) -> Self {
        install_fonts_and_style(&cc.egui_ctx);
        cc.egui_ctx.enable_accesskit();
        engine.set_egui_ctx(Some(cc.egui_ctx.clone()));
        Self {
            engine,
            show_storage_sheet: false,
            show_settings_sheet: false,
            copied_until: None,
            snackbar_until: None,
            last_feedback: None,
        }
    }

    fn copy_with_feedback(&mut self, text: &str) {
        self.engine.copy_address(text);
        self.copied_until = Some(Instant::now() + Duration::from_millis(1800));
    }
}

impl eframe::App for NarzoApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.engine.set_egui_ctx(None);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let snap = self.engine.snapshot();
        let now = Instant::now();
        let p = Palette::for_theme(snap.dark_theme);

        let mut visuals = if snap.dark_theme {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.panel_fill = p.surface;
        visuals.window_fill = p.surface_container_low;
        visuals.override_text_color = Some(p.on_surface);
        visuals.selection.bg_fill = p.primary_container;
        ctx.set_visuals(visuals);

        let copied = self.copied_until.is_some_and(|t| now < t);
        if self.copied_until.is_some() && !copied {
            self.copied_until = None;
        }
        if let Some(next_until) = self.copied_until {
            ctx.request_repaint_after(next_until.saturating_duration_since(now));
        }

        if snap.feedback != self.last_feedback {
            self.last_feedback = snap.feedback.clone();
            self.snackbar_until = snap.feedback.as_ref().map(|_| now + Duration::from_secs(4));
        }
        let active_feedback = if self.snackbar_until.is_some_and(|t| now < t) {
            snap.feedback.as_deref()
        } else {
            if self.snackbar_until.is_some() {
                self.snackbar_until = None;
                self.engine.clear_feedback();
            }
            None
        };
        if let Some(until) = self.snackbar_until {
            ctx.request_repaint_after(until.saturating_duration_since(now));
        }

        let visible_state = if !snap.state.status.is_running()
            && snap.starting_grace_until.is_some_and(|t| now < t)
        {
            ShareState {
                status: ServerStatus::Starting,
                ip: None,
                hotspot: false,
            }
        } else {
            snap.state.clone()
        };
        if let Some(grace) = snap.starting_grace_until {
            if now < grace && !snap.state.status.is_running() {
                ctx.request_repaint_after(grace.saturating_duration_since(now));
            }
        }

        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.surface))
            .show(ctx, |ui| {
                let avail = ui.available_rect_before_wrap();
                let h_pad = if avail.width() < 360.0 { 14.0 } else { 20.0 };
                let left_safe = snap.insets.left + h_pad;
                let right_safe = snap.insets.right + h_pad;
                let top_pad = (snap.insets.top + 6.0).max(12.0);
                let bottom_pad = (snap.insets.bottom + 24.0).max(24.0);
                let content_w = (avail.width() - left_safe - right_safe).clamp(1.0, 480.0);
                let left_offset = ((avail.width() - content_w) * 0.5).max(left_safe);

                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(top_pad);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(left_offset);
                            ui.allocate_ui_with_layout(
                                Vec2::new(content_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_max_width(content_w);
                                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 12.0);
                                    self.draw_top_bar(ui, p);
                                    self.draw_status_card(ctx, ui, p, &visible_state);
                                    self.draw_address_card(ui, p, &snap, &visible_state, copied);
                                    self.draw_storage_card(ui, p, &snap, &visible_state);
                                    self.draw_primary_button(ctx, ui, p, &snap, &visible_state);
                                },
                            );
                        });
                        ui.add_space(bottom_pad);
                    });
            });

        let storage_t = ctx.animate_bool_with_time(
            Id::new("storage_sheet_transition"),
            self.show_storage_sheet,
            0.18,
        );
        let settings_t = ctx.animate_bool_with_time(
            Id::new("settings_sheet_transition"),
            self.show_settings_sheet,
            0.18,
        );
        if storage_t > 0.0 {
            self.draw_storage_sheet(ctx, p, &snap, storage_t);
        } else if settings_t > 0.0 {
            self.draw_settings_sheet(ctx, p, &snap, &visible_state, settings_t);
        }

        if let Some(msg) = active_feedback {
            self.draw_snackbar(ctx, p, &snap.insets, msg);
        }
    }
}

impl NarzoApp {
    fn draw_top_bar(&mut self, ui: &mut Ui, p: Palette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let (mark, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            ui.painter()
                .rect_filled(mark, CornerRadius::same(12), p.primary_container);
            paint_share_mark(ui.painter(), mark.center(), p.primary, p.on_primary);
            let (settings, response) = ui
                .with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
                    if response.hovered() {
                        ui.painter()
                            .circle_filled(rect.center(), 20.0, p.surface_container);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new("1Share")
                                    .font(font_bold(22.0))
                                    .color(p.on_surface),
                            )
                            .truncate(),
                        );
                    });
                    (rect, response)
                })
                .inner;
            paint_settings_gear(ui.painter(), settings.center(), 20.0, p.on_surface);
            response
                .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Sharing settings"));
            if response.clicked() {
                self.show_settings_sheet = true;
            }
        });
    }

    fn draw_status_card(&self, ctx: &egui::Context, ui: &mut Ui, p: Palette, state: &ShareState) {
        let ready = state.status == ServerStatus::Ready;
        let error = state.status.is_error();
        let ready_t = ctx.animate_bool(Id::new("status_ready"), ready);
        let error_t = ctx.animate_bool(Id::new("status_err"), error);
        let background = lerp_color(
            lerp_color(p.primary_container, p.tertiary_container, ready_t),
            p.error_container,
            error_t,
        );
        let ink = if error {
            p.on_error_container
        } else if ready {
            p.on_tertiary_container
        } else {
            p.on_primary_container
        };
        Frame::new()
            .fill(background)
            .corner_radius(CornerRadius::same(24))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                    ui.painter().rect_filled(
                        rect,
                        CornerRadius::same(11),
                        ink.gamma_multiply(0.09),
                    );
                    if ready {
                        paint_check(ui.painter(), rect.center(), 18.0, ink);
                    } else if error {
                        paint_info(ui.painter(), rect.center(), 17.0, ink);
                    } else {
                        paint_wifi_mark(ui.painter(), rect.center(), 20.0, ink);
                    }
                    ui.label(
                        RichText::new(state.status.label())
                            .font(font_bold(20.0))
                            .color(ink),
                    );
                });
                ui.label(
                    RichText::new(state.status.detail())
                        .font(font_regular(14.0))
                        .color(ink),
                );
            });
    }

    fn draw_address_card(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        snap: &UiSnapshot,
        state: &ShareState,
        copied: bool,
    ) {
        Frame::new()
            .fill(p.surface_container_low)
            .corner_radius(CornerRadius::same(22))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(0.0, 8.0);
                ui.label(
                    RichText::new("File Explorer address")
                        .font(font_bold(16.0))
                        .color(p.on_surface),
                );
                Frame::new()
                    .fill(p.surface_container_high)
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin {
                        left: 10,
                        right: 4,
                        top: 2,
                        bottom: 2,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let (rect, response) =
                                ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
                            if response.hovered() {
                                ui.painter().circle_filled(
                                    rect.center(),
                                    18.0,
                                    p.primary.gamma_multiply(0.10),
                                );
                            }
                            if copied {
                                paint_check(ui.painter(), rect.center(), 18.0, p.primary);
                            } else {
                                paint_copy_icon(ui.painter(), rect.center(), 17.0, p.primary);
                            }
                            response.widget_info(|| {
                                WidgetInfo::labeled(WidgetType::Button, true, "Copy FTP address")
                            });
                            if response.clicked() {
                                self.copy_with_feedback(ADDRESS);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(ADDRESS)
                                            .font(font_mono(13.0))
                                            .color(p.on_surface),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                    });
                if copied {
                    ui.label(
                        RichText::new("Copied to clipboard")
                            .font(font_regular(13.0))
                            .color(p.primary),
                    );
                }
                if !snap.settings.anonymous
                    && text_action_button(ui, p.primary, "View FTP login", Some(IconKind::Lock))
                        .clicked()
                {
                    self.show_settings_sheet = true;
                }
                if let Some(ip) = state.ip.filter(|_| state.status.is_listening()) {
                    let label = format!("Copy IP · {ip}");
                    if text_action_button(ui, p.primary, &label, None).clicked() {
                        self.copy_with_feedback(&direct_address(ip, snap.settings.anonymous));
                    }
                }
                if let Some(message) = &snap.client_status {
                    ui.label(
                        RichText::new(message)
                            .font(font_regular(13.0))
                            .color(p.on_surface_variant),
                    );
                }
            });
    }

    fn draw_storage_card(
        &mut self,
        ui: &mut Ui,
        p: Palette,
        snap: &UiSnapshot,
        state: &ShareState,
    ) {
        let enabled = !state.status.is_running() && !snap.choosing_folder;
        let bg = if enabled {
            p.secondary_container
        } else {
            p.secondary_container.gamma_multiply(0.92)
        };
        let fg = p.on_secondary_container;

        let inner = Frame::new()
            .fill(bg)
            .corner_radius(CornerRadius::same(22))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let (circle_rect, _) =
                        ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                    ui.painter().circle_filled(
                        circle_rect.center(),
                        22.0,
                        p.surface.gamma_multiply(0.62),
                    );
                    paint_folder_icon(ui.painter(), circle_rect.center(), 22.0, fg);

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.set_width((ui.available_width() - 36.0).max(1.0));
                        ui.set_max_width(ui.available_width());
                        ui.label(
                            RichText::new("Shared storage")
                                .font(font_medium(12.5))
                                .color(fg),
                        );
                        let title = if snap.settings.folder_name().is_empty() {
                            "Choose storage"
                        } else {
                            snap.settings.folder_name()
                        };
                        ui.label(RichText::new(title).font(font_bold(16.5)).color(fg));
                        let sub = if !snap.settings.has_storage() {
                            "A folder, internal storage, or SD card"
                        } else if snap.settings.writable {
                            "Read and write"
                        } else {
                            "Read only"
                        };
                        ui.label(RichText::new(sub).font(font_regular(12.5)).color(fg));
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (chev_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                        if enabled {
                            paint_chevron_right(ui.painter(), chev_rect.center(), 14.0, fg);
                        }
                    });
                });
            });

        let resp = ui.interact(
            inner.response.rect,
            Id::new("shared_storage_card"),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, "Shared storage"));
        if enabled && resp.clicked() {
            self.engine.refresh_volumes();
            self.show_storage_sheet = true;
        }
    }

    fn draw_primary_button(
        &mut self,
        ctx: &egui::Context,
        ui: &mut Ui,
        p: Palette,
        snap: &UiSnapshot,
        state: &ShareState,
    ) {
        let running = state.status.is_running();
        let enabled = running || (snap.settings.has_storage() && !snap.choosing_folder);
        let t_run = ctx.animate_bool(Id::new("share_btn_running"), running);
        let mut bg = lerp_color(p.primary, p.error_container, t_run);
        let mut fg = if running {
            p.on_error_container
        } else {
            p.on_primary
        };
        if !enabled {
            bg = p.on_surface.gamma_multiply(0.10);
            fg = p.on_surface.gamma_multiply(0.42);
        }

        let size = Vec2::new(ui.available_width(), 54.0);
        let (rect, resp) = ui.allocate_exact_size(
            size,
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let pressed =
            ctx.animate_bool_with_time(resp.id, enabled && resp.is_pointer_button_down_on(), 0.10);
        let corner = (27.0 - t_run * 7.0) as u8;
        let fill = lerp_color(bg, fg, pressed * 0.09);
        ui.painter()
            .rect_filled(rect.shrink(pressed * 1.5), CornerRadius::same(corner), fill);

        let label = if running {
            "Stop sharing"
        } else {
            "Start sharing"
        };
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), font_medium(16.0), fg);
        let icon_gap = 8.0;
        let icon_w = 18.0;
        let total_w = icon_w + icon_gap + galley.size().x;
        let start_x = rect.center().x - total_w * 0.5;
        let icon_center = Pos2::new(start_x + icon_w * 0.5, rect.center().y);
        if running {
            paint_close(ui.painter(), icon_center, 16.0, fg);
        } else {
            paint_play(ui.painter(), icon_center, 16.0, fg);
        }
        ui.painter().galley(
            Pos2::new(
                start_x + icon_w + icon_gap,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            fg,
        );

        resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
        if enabled && resp.clicked() {
            if running {
                self.engine.stop_sharing();
            } else {
                self.engine.request_start();
            }
        }
    }

    fn draw_storage_sheet(
        &mut self,
        ctx: &egui::Context,
        p: Palette,
        snap: &UiSnapshot,
        progress: f32,
    ) {
        let dismiss = draw_bottom_sheet_frame(
            ctx,
            p,
            &snap.insets,
            "storage_sheet",
            progress,
            self.show_storage_sheet,
            |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                ui.label(
                    RichText::new("Choose what to share")
                        .font(font_bold(22.0))
                        .color(p.on_surface),
                );
                if primary_pill_button(ui, p, "Choose a folder", true).clicked() {
                    self.show_storage_sheet = false;
                    self.engine.choose_folder();
                }

                ui.add_space(4.0);
                ui.label(
                    RichText::new("Storage roots")
                        .font(font_bold(16.0))
                        .color(p.on_surface),
                );
                ui.label(
                    RichText::new("Share a whole drive. Android protects some app folders.")
                        .font(font_regular(13.0))
                        .color(p.on_surface_variant),
                );

                if !snap.all_files_access {
                    if text_action_button(ui, p.primary, "Grant All files access", None).clicked() {
                        self.engine.request_storage_access();
                    }
                } else if snap.volumes.is_empty() {
                    ui.label(
                        RichText::new("No mounted storage is available.")
                            .font(font_regular(13.5))
                            .color(p.on_surface_variant),
                    );
                } else {
                    for vol in &snap.volumes {
                        let title = format!("Share all of {}", vol.name);
                        if full_width_text_button(ui, p.primary, &title).clicked() {
                            self.engine.choose_volume(vol.clone());
                            self.show_storage_sheet = false;
                        }
                    }
                }
            },
        );
        if dismiss {
            self.show_storage_sheet = false;
        }
    }

    fn draw_settings_sheet(
        &mut self,
        ctx: &egui::Context,
        p: Palette,
        snap: &UiSnapshot,
        state: &ShareState,
        progress: f32,
    ) {
        let dismiss = draw_bottom_sheet_frame(
            ctx,
            p,
            &snap.insets,
            "settings_sheet",
            progress,
            self.show_settings_sheet,
            |ui| {
                ui.spacing_mut().item_spacing.y = 16.0;
                ui.label(
                    RichText::new("Sharing settings")
                        .font(font_bold(22.0))
                        .color(p.on_surface),
                );

                let anon_desc = if state.status.is_running() {
                    "Stop sharing to change login."
                } else {
                    "Anyone who can reach the FTP link can open the share without a password."
                };
                if setting_switch_row(
                    ctx,
                    ui,
                    p,
                    "Anonymous login",
                    anon_desc,
                    snap.settings.anonymous,
                    !state.status.is_running(),
                ) {
                    self.engine.set_anonymous(!snap.settings.anonymous);
                }

                if !snap.settings.anonymous {
                    Frame::new()
                        .fill(p.surface_container)
                        .corner_radius(CornerRadius::same(24))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                RichText::new("File Explorer login")
                                    .font(font_bold(16.0))
                                    .color(p.on_surface),
                            );
                            ui.label(
                                RichText::new(format!("Username: {USERNAME}"))
                                    .font(font_regular(14.0))
                                    .color(p.on_surface),
                            );
                            ui.label(
                                RichText::new("Password")
                                    .font(font_regular(13.0))
                                    .color(p.on_surface_variant),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&snap.settings.password)
                                        .font(font_mono(14.0))
                                        .color(p.on_surface),
                                )
                                .wrap(),
                            );
                            if text_action_button(
                                ui,
                                p.primary,
                                "Copy password login address",
                                None,
                            )
                            .clicked()
                            {
                                self.copy_with_feedback(SIGN_IN_ADDRESS);
                                self.show_settings_sheet = false;
                            }
                        });
                }

                let write_desc = if state.status.is_running() {
                    "Stop sharing to change access."
                } else if snap.settings.anonymous {
                    "Read and write lets guests upload, rename, and delete files."
                } else {
                    "Enable read and write for the selected storage."
                };
                if setting_switch_row(
                    ctx,
                    ui,
                    p,
                    "Allow changes",
                    write_desc,
                    snap.settings.writable,
                    !state.status.is_running() && snap.settings.has_storage(),
                ) {
                    self.engine.set_writable(!snap.settings.writable);
                }

                ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                paint_info(ui.painter(), icon_rect.center(), 17.0, p.on_surface_variant);
                ui.add(
                    egui::Label::new(
                        RichText::new("FTP sends files and login details unencrypted. Share only on trusted Wi-Fi.")
                            .font(font_regular(12.5))
                            .color(p.on_surface_variant),
                    )
                    .wrap(),
                );
            });

                if let Some(ip) = state.ip {
                    if text_action_button(ui, p.primary, "Copy direct IP address", None).clicked() {
                        let url = direct_address(ip, snap.settings.anonymous);
                        self.copy_with_feedback(&url);
                        self.show_settings_sheet = false;
                    }
                }
            },
        );
        if dismiss {
            self.show_settings_sheet = false;
        }
    }

    fn draw_snackbar(&mut self, ctx: &egui::Context, p: Palette, insets: &SafeInsets, msg: &str) {
        let screen = ctx.screen_rect();
        let w = (screen.width() - 32.0).min(560.0);
        let left = (screen.width() - w) * 0.5;
        let bottom_y = screen.bottom() - (insets.bottom.max(16.0) + 12.0);
        egui::Area::new(Id::new("snackbar_area"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(left, 0.0))
            .constrain(false)
            .show(ctx, |ui| {
                ui.set_min_size(Vec2::new(w, bottom_y));
                ui.set_max_size(Vec2::new(w, bottom_y));
                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    Frame::new()
                        .fill(p.on_surface)
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::symmetric(16, 12))
                        .show(ui, |ui| {
                            ui.set_width(w - 32.0);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(msg)
                                            .font(font_regular(14.0))
                                            .color(p.surface),
                                    )
                                    .wrap(),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let resp = ui.add(
                                        egui::Button::new(
                                            RichText::new("Dismiss")
                                                .font(font_medium(13.5))
                                                .color(p.primary_container),
                                        )
                                        .frame(false),
                                    );
                                    if resp.clicked() {
                                        self.snackbar_until = None;
                                        self.engine.clear_feedback();
                                    }
                                });
                            });
                        });
                });
            });
    }
}

fn draw_bottom_sheet_frame(
    ctx: &egui::Context,
    p: Palette,
    insets: &SafeInsets,
    id: &str,
    progress: f32,
    interactive: bool,
    content: impl FnOnce(&mut Ui),
) -> bool {
    let screen = ctx.screen_rect();
    let mut should_dismiss = false;

    let scrim_resp = egui::Area::new(Id::new(id).with("scrim"))
        .order(Order::Middle)
        .fixed_pos(screen.min)
        .constrain(false)
        .fade_in(false)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_black_alpha((115.0 * progress) as u8),
            );
            resp
        })
        .inner;

    let sheet_w = screen.width().min(590.0);
    let sheet_left = (screen.width() - sheet_w) * 0.5;
    let bottom_margin = (insets.bottom.max(24.0) as i8).max(24);
    let inner_w = (sheet_w - 40.0).max(1.0);
    let max_sheet_h = (screen.height() - insets.top - 48.0).max(200.0);

    let sheet_rect = egui::Area::new(Id::new(id).with("sheet"))
        .order(Order::Foreground)
        .anchor(
            egui::Align2::LEFT_BOTTOM,
            Vec2::new(sheet_left, 18.0 * (1.0 - progress)),
        )
        .fade_in(false)
        .default_width(sheet_w)
        .constrain(false)
        .show(ctx, |ui| {
            ui.multiply_opacity(progress);
            ui.set_width(sheet_w);
            ui.set_max_width(sheet_w);
            ui.set_max_height(max_sheet_h);
            Frame::new()
                .fill(p.surface_container_low)
                .corner_radius(CornerRadius {
                    nw: 28,
                    ne: 28,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(Margin {
                    left: 20,
                    right: 20,
                    top: 12,
                    bottom: bottom_margin,
                })
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.vertical(|ui| {
                        ui.vertical_centered(|ui| {
                            let (pill, _) =
                                ui.allocate_exact_size(Vec2::new(36.0, 4.0), Sense::hover());
                            ui.painter().rect_filled(
                                pill,
                                CornerRadius::same(2),
                                p.outline_variant,
                            );
                        });
                        ui.add_space(14.0);
                        ScrollArea::vertical()
                            .max_height((max_sheet_h - 60.0).max(140.0))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.set_width(inner_w);
                                ui.add_enabled_ui(interactive, content);
                            });
                    });
                })
                .response
                .rect
        })
        .inner;

    if interactive && scrim_resp.clicked() {
        let tapped_outside = ctx
            .input(|i| i.pointer.interact_pos())
            .is_none_or(|pos| !sheet_rect.contains(pos));
        if tapped_outside {
            should_dismiss = true;
        }
    }

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        should_dismiss = true;
    }
    should_dismiss
}

fn primary_pill_button(ui: &mut Ui, p: Palette, label: &str, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 48.0),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let bg = if enabled {
        p.primary
    } else {
        p.on_surface.gamma_multiply(0.12)
    };
    let fg = if enabled {
        p.on_primary
    } else {
        p.on_surface.gamma_multiply(0.38)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(24), bg);
    let galley = ui
        .painter()
        .layout_no_wrap(label.into(), font_medium(15.0), fg);
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, fg);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    resp
}

fn text_action_button(
    ui: &mut Ui,
    color: Color32,
    label: &str,
    icon: Option<IconKind>,
) -> Response {
    let icon_space = if icon.is_some() { 24.0 } else { 0.0 };
    let text_galley = ui.painter().layout(
        label.into(),
        font_medium(14.0),
        color,
        (ui.available_width() - icon_space - 16.0).max(1.0),
    );
    let desired = Vec2::new(
        text_galley.size().x + icon_space + 16.0,
        (text_galley.size().y + 12.0).max(44.0),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() || resp.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(19), color.gamma_multiply(0.10));
    }
    let mut text_x = rect.left() + 8.0;
    if let Some(kind) = icon {
        let icon_center = Pos2::new(text_x + 8.0, rect.center().y);
        match kind {
            IconKind::Lock => paint_lock(ui.painter(), icon_center, 15.0, color),
        }
        text_x += 24.0;
    }
    ui.painter().galley(
        Pos2::new(text_x, rect.center().y - text_galley.size().y * 0.5),
        text_galley,
        color,
    );
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    resp
}

fn full_width_text_button(ui: &mut Ui, color: Color32, label: &str) -> Response {
    let width = ui.available_width();
    let galley = ui.painter().layout(
        label.into(),
        font_medium(14.0),
        color,
        (width - 16.0).max(1.0),
    );
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(width, (galley.size().y + 12.0).max(44.0)),
        Sense::click(),
    );
    if resp.hovered() || resp.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(16), color.gamma_multiply(0.10));
    }
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, color);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    resp
}

fn setting_switch_row(
    ctx: &egui::Context,
    ui: &mut Ui,
    p: Palette,
    title: &str,
    desc: &str,
    checked: bool,
    enabled: bool,
) -> bool {
    let mut toggled = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let text_w = (ui.available_width() - 66.0).max(1.0);
        ui.allocate_ui_with_layout(Vec2::new(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_max_width(text_w);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(
                RichText::new(title)
                    .font(font_medium(16.0))
                    .color(p.on_surface),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(desc)
                        .font(font_regular(12.5))
                        .color(p.on_surface_variant),
                )
                .wrap(),
            );
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (rect, resp) = ui.allocate_exact_size(
                Vec2::new(52.0, 32.0),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let t = ctx.animate_bool(Id::new("switch").with(title), checked);
            let track_color = if !enabled {
                p.on_surface.gamma_multiply(0.12)
            } else {
                lerp_color(p.surface_container_high, p.primary, t)
            };
            let thumb_color = if !enabled {
                p.on_surface.gamma_multiply(0.38)
            } else {
                lerp_color(p.on_surface_variant, p.on_primary, t)
            };
            ui.painter()
                .rect_filled(rect, CornerRadius::same(16), track_color);
            if !checked && enabled {
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(16),
                    Stroke::new(1.5_f32, p.outline_variant),
                    StrokeKind::Inside,
                );
            }
            let thumb_r = 8.0 + 4.0 * t;
            let thumb_x = rect.left() + 16.0 + t * (rect.width() - 32.0);
            ui.painter()
                .circle_filled(Pos2::new(thumb_x, rect.center().y), thumb_r, thumb_color);

            resp.widget_info(|| {
                WidgetInfo::selected(WidgetType::Checkbox, enabled, checked, title)
            });
            if enabled && resp.clicked() {
                toggled = true;
            }
        });
    });
    toggled
}

#[derive(Clone, Copy)]
enum IconKind {
    Lock,
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn paint_share_mark(painter: &egui::Painter, center: Pos2, folder: Color32, signal: Color32) {
    let point = |x: f32, y: f32| center + Vec2::new(x - 16.0, y - 16.0);
    let body = Rect::from_min_max(point(3.0, 9.0), point(29.0, 26.0));
    let tab = Rect::from_min_max(point(3.0, 6.0), point(15.0, 15.0));
    painter.rect_filled(tab, CornerRadius::same(4), folder);
    painter.rect_filled(body, CornerRadius::same(4), folder);

    let stroke = Stroke::new(1.55_f32, signal);
    for radius in [6.5_f32, 3.8] {
        let arc = (0..=16)
            .map(|i| {
                let angle = (-46.0_f32 + 92.0 * i as f32 / 16.0).to_radians();
                point(16.0 + radius * angle.sin(), 21.5 - radius * angle.cos())
            })
            .collect();
        painter.add(PathShape::line(arc, stroke));
    }
    painter.circle_filled(point(16.0, 21.5), 1.0, signal);
}

fn paint_folder_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let scale = size / 24.0;
    let point = |x: f32, y: f32| c + Vec2::new(x - 12.0, y - 12.0) * scale;
    // One closed contour keeps the tab and body aligned at every size.
    let outline = [
        (4.5, 5.0),
        (9.0, 5.0),
        (11.5, 7.5),
        (19.5, 7.5),
        (20.6, 7.9),
        (21.0, 9.0),
        (21.0, 17.5),
        (20.6, 18.6),
        (19.5, 19.0),
        (4.5, 19.0),
        (3.4, 18.6),
        (3.0, 17.5),
        (3.0, 6.5),
        (3.4, 5.4),
    ];
    painter.add(PathShape::closed_line(
        outline.into_iter().map(|(x, y)| point(x, y)).collect(),
        Stroke::new(1.9 * scale, color),
    ));
    painter.line_segment(
        [point(3.0, 10.5), point(21.0, 10.5)],
        Stroke::new(1.5 * scale, color),
    );
}

fn paint_copy_icon(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.8_f32, color);
    let back = Rect::from_min_size(
        Pos2::new(c.x - size * 0.42, c.y - size * 0.45),
        Vec2::new(size * 0.56, size * 0.68),
    );
    let front = Rect::from_min_size(
        Pos2::new(c.x - size * 0.14, c.y - size * 0.20),
        Vec2::new(size * 0.56, size * 0.68),
    );
    painter.rect_stroke(back, CornerRadius::same(2), stroke, StrokeKind::Inside);
    painter.rect_stroke(front, CornerRadius::same(2), stroke, StrokeKind::Inside);
}

fn paint_settings_gear(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let r_ring = size * 0.23;
    let r_inner_tooth = size * 0.25;
    let r_outer_tooth = size * 0.45;
    painter.circle_stroke(c, r_ring, Stroke::new(size * 0.15, color));
    let teeth = 8;
    for i in 0..teeth {
        let a = (i as f32 / teeth as f32) * 2.0 * PI;
        let p1 = Pos2::new(c.x + a.cos() * r_inner_tooth, c.y + a.sin() * r_inner_tooth);
        let p2 = Pos2::new(c.x + a.cos() * r_outer_tooth, c.y + a.sin() * r_outer_tooth);
        painter.line_segment([p1, p2], Stroke::new(size * 0.145, color));
    }
}

fn paint_check(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let p1 = Pos2::new(c.x - size * 0.30, c.y + size * 0.02);
    let p2 = Pos2::new(c.x - size * 0.06, c.y + size * 0.26);
    let p3 = Pos2::new(c.x + size * 0.32, c.y - size * 0.22);
    painter.add(PathShape::line(
        vec![p1, p2, p3],
        Stroke::new(2.4_f32, color),
    ));
}

fn paint_close(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let d = size * 0.32;
    let stroke = Stroke::new(2.2_f32, color);
    painter.line_segment(
        [Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)],
        stroke,
    );
}

fn paint_play(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let r = size * 0.40;
    let pts = vec![
        Pos2::new(c.x - r * 0.55, c.y - r * 0.85),
        Pos2::new(c.x + r * 0.90, c.y),
        Pos2::new(c.x - r * 0.55, c.y + r * 0.85),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

fn paint_info(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let r = size * 0.42;
    painter.circle_stroke(c, r, Stroke::new(1.8_f32, color));
    painter.circle_filled(Pos2::new(c.x, c.y - r * 0.38), 1.3_f32, color);
    painter.line_segment(
        [
            Pos2::new(c.x, c.y - r * 0.08),
            Pos2::new(c.x, c.y + r * 0.45),
        ],
        Stroke::new(1.8_f32, color),
    );
}

fn paint_lock(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let body = Rect::from_min_size(
        Pos2::new(c.x - size * 0.34, c.y - size * 0.05),
        Vec2::new(size * 0.68, size * 0.52),
    );
    painter.rect_filled(body, CornerRadius::same(2), color);
    let arch_r = size * 0.22;
    let mut pts = Vec::with_capacity(12);
    for i in 0..=10 {
        let a = PI + (i as f32 / 10.0) * PI;
        pts.push(Pos2::new(
            c.x + a.cos() * arch_r,
            c.y - size * 0.05 + a.sin() * arch_r,
        ));
    }
    painter.add(PathShape::line(pts, Stroke::new(1.8_f32, color)));
}

fn paint_chevron_right(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let d = size * 0.28;
    painter.add(PathShape::line(
        vec![
            Pos2::new(c.x - d * 0.5, c.y - d),
            Pos2::new(c.x + d * 0.5, c.y),
            Pos2::new(c.x - d * 0.5, c.y + d),
        ],
        Stroke::new(2.0_f32, color),
    ));
}

fn paint_wifi_mark(painter: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let origin = Pos2::new(c.x, c.y + size * 0.30);
    let stroke = Stroke::new(2.2_f32, color);
    for ratio in [0.69_f32, 0.48, 0.27] {
        let r = size * ratio;
        let mut pts = Vec::with_capacity(15);
        for i in 0..=14 {
            let deg = 224.0 + (i as f32 / 14.0) * 92.0;
            let rad = deg.to_radians();
            pts.push(Pos2::new(
                origin.x + rad.cos() * r,
                origin.y + rad.sin() * r,
            ));
        }
        painter.add(PathShape::line(pts, stroke));
    }
    painter.circle_filled(origin, 2.2_f32, color);
}
