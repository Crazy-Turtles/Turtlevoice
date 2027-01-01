use crate::rack::{Kind, Stage};
use crate::{app::AppState, audio::DeviceInfo, config::Filters};
use gpui::{
    div, prelude::*, px, rgb, ClickEvent, Context, FontWeight, Hsla, MouseButton, MouseDownEvent,
    MouseMoveEvent, SharedString, Window,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
pub struct Drag {
    left: f32,
    width: f32,
    min: f32,
    max: f32,
    step: f32,
    stage: u64,
    param: usize,
}
// shadcn-inspired dark palette
const BG_BASE: u32 = 0x101217;
const BG_CARD: u32 = 0x191c23;
const BG_ELEVATED: u32 = 0x232a36;
const BORDER: u32 = 0x343a46;
const TEXT_PRIMARY: u32 = 0xf5f5f5;
const TEXT_SECONDARY: u32 = 0xa3a3a3;
const TEXT_MUTED: u32 = 0x9ca8bb;
const ACCENT: u32 = 0x3478dd;

const SUCCESS: u32 = 0x22c55e;
const DANGER: u32 = 0xef4444;
const WARNING: u32 = 0xf59e0b;

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Render for AppState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .font_family("Segoe UI")
            .text_sm()
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    this.adjust(e.position.x.into(), cx)
                } else {
                    this.drag = None
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .bg(c(BG_BASE))
            .text_color(c(TEXT_PRIMARY))
            .flex()
            .flex_col()
            .when(self.project.is_none(), |r| r.child(self.render_header(cx)))
            .when(self.quality && self.split_plan.is_none(), |root| {
                root.child(
                    div()
                        .id("settings-scroll")
                        .max_h(px(f32::from(_window.viewport_size().height) * 0.58))
                        .overflow_y_scroll()
                        .child(self.quality_panel(cx)),
                )
            })
            .child(if self.project.is_some() {
                self.studio_panel(cx).into_any_element()
            } else if let Some(plan) = self.split_plan.as_ref() {
                self.split_view(plan, cx).into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .child(self.render_device_list(cx))
                    .child(self.render_filter_panel(f32::from(_window.viewport_size().width), cx))
                    .into_any_element()
            })
            .child(self.render_footer(cx))
    }
}

impl AppState {
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.split_plan.is_some() {
            return div()
                .flex_none()
                .h(px(64.))
                .px_5()
                .flex()
                .items_center()
                .justify_between()
                .bg(c(BG_CARD))
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::BOLD)
                        .child("Split WAV"),
                )
                .child(
                    div()
                        .id("cancel-split")
                        .cursor_pointer()
                        .text_color(c(TEXT_SECONDARY))
                        .child("Back to recorder")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.busy {
                                this.split_plan = None;
                                this.error_message = None;
                                cx.notify();
                            }
                        })),
                );
        }
        let recording = self.recording;
        let elapsed = self.format_elapsed();

        div()
            .flex_none()
            .h(px(64.0))
            .flex()
            .items_center()
            .justify_between()
            .px(px(24.0))
            .border_b_1()
            .border_color(c(BORDER))
            .bg(c(BG_CARD))
            .child(
                div().flex().items_center().gap(px(12.0)).child(
                    div()
                        .text_xl()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("🐢 TurtleVoice"),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.0))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if recording { c(SUCCESS) } else { c(TEXT_MUTED) })
                            .child(if self.splitting {
                                "Opening...".to_string()
                            } else if self.busy {
                                if recording {
                                    "Saving...".to_string()
                                } else {
                                    "Starting...".to_string()
                                }
                            } else if !self.initialized {
                                "Scanning...".to_string()
                            } else if recording {
                                format!(
                                    "{} {}",
                                    if self.audio.clock().is_some_and(|c| c.paused()) {
                                        "Paused"
                                    } else {
                                        "● REC"
                                    },
                                    elapsed
                                )
                            } else {
                                "○ Stopped".to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("split-wav")
                            .when(self.busy || !self.initialized, |s| s.opacity(0.45))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded_md()
                            .bg(c(BG_ELEVATED))
                            .border_1()
                            .border_color(c(BORDER))
                            .text_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(c(BORDER)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(clock) = this.audio.clock() {
                                    if let Err(e) = clock.mark() {
                                        this.error_message = Some(e.to_string())
                                    } else {
                                        this.notice = Some(format!(
                                            "Chapter {} saved",
                                            clock.marks.load(std::sync::atomic::Ordering::Relaxed)
                                        ));
                                    }
                                } else {
                                    this.choose_wav(cx);
                                }
                                cx.notify();
                            }))
                            .child(if recording { "Mark" } else { "Split WAV" }),
                    )
                    .child(
                        div()
                            .id("refresh-btn")
                            .when(self.busy || !self.initialized, |s| s.opacity(0.45))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded_md()
                            .bg(c(BG_ELEVATED))
                            .border_1()
                            .border_color(c(BORDER))
                            .text_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(c(BORDER)))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(clock) = this.audio.clock() {
                                    clock.toggle();
                                    cx.notify()
                                } else {
                                    this.refresh_devices(cx);
                                }
                            }))
                            .child(if recording {
                                if self.audio.clock().is_some_and(|c| c.paused()) {
                                    "Resume"
                                } else {
                                    "Pause"
                                }
                            } else {
                                "↻ Refresh"
                            }),
                    )
                    .child(
                        div()
                            .id("record-btn")
                            .when(self.busy || !self.initialized, |s| s.opacity(0.45))
                            .px(px(20.0))
                            .py(px(8.0))
                            .rounded_md()
                            .bg(if recording { c(DANGER) } else { c(ACCENT) })
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.transport(cx);
                            }))
                            .child(if recording { "■ Stop" } else { "● Record" }),
                    ),
            )
    }

    fn render_device_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let devices = self.audio.devices.read().clone();

        div()
            .w(gpui::relative(0.33))
            .min_w(px(285.))
            .max_w(px(390.))
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(c(BORDER))
            .bg(c(BG_CARD))
            .child(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_b_1()
                    .border_color(c(BORDER))
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c(TEXT_SECONDARY))
                    .child(format!(
                        "INPUTS ({})",
                        devices
                            .iter()
                            .map(|d| if d.is_split() { 2 } else { 1 })
                            .sum::<usize>()
                    )),
            )
            .child(
                div()
                    .id("inputs")
                    .overflow_y_scroll()
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .p(px(12.0))
                    .gap(px(8.0))
                    .children(devices.iter().map(|dev| {
                        if !dev.is_split() {
                            return self.render_device_card(dev, 0, cx).into_any_element();
                        }
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .py_1()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .px_1()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(dev.name.clone()),
                                    )
                                    .child(self.device_switch(dev, cx)),
                            )
                            .child(self.render_device_card(dev, 0, cx))
                            .child(self.render_device_card(dev, 1, cx))
                            .into_any_element()
                    })),
            )
    }

    fn device_switch(&self, dev: &DeviceInfo, cx: &mut Context<Self>) -> impl IntoElement {
        let is_enabled = dev.state.as_ref().is_some_and(|s| s.enabled);
        div()
            .id(SharedString::from(format!("toggle-{}", dev.name)))
            .flex_none()
            .when(self.recording || self.busy, |s| s.opacity(0.45))
            .w(px(36.0))
            .h(px(20.0))
            .rounded_full()
            .bg(if is_enabled { c(ACCENT) } else { c(BORDER) })
            .flex()
            .items_center()
            .px(px(2.0))
            .cursor_pointer()
            .on_click(cx.listener({
                let name = dev.name.clone();
                move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.toggle_device(&name, cx);
                }
            }))
            .child(
                div()
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded_full()
                    .bg(rgb(0xffffff))
                    .ml(if is_enabled { px(16.0) } else { px(0.0) }),
            )
    }

    fn render_device_card(
        &self,
        dev: &DeviceInfo,
        side: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let split = dev.is_split();
        let is_selected = self.selected_device.as_deref() == Some(dev.name.as_str())
            && (!split || self.side == side);
        let is_enabled = dev.state.as_ref().map(|s| s.enabled).unwrap_or(false);
        let (peak_db, rms_db) = if split {
            dev.lanes[side].levels()
        } else {
            (dev.peak_db(), dev.rms_db())
        };
        let is_capturing = dev.is_capturing.load(std::sync::atomic::Ordering::Relaxed);

        let card_bg = if is_selected {
            c(BG_ELEVATED)
        } else {
            c(BG_BASE)
        };
        let border = if is_selected { c(ACCENT) } else { c(BORDER) };

        div()
            .flex_none()
            .id(SharedString::from(format!("device-{side}-{}", dev.name)))
            .p(px(12.0))
            .rounded_lg()
            .bg(card_bg)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .on_click(cx.listener({
                let name = dev.name.clone();
                move |this, _: &ClickEvent, _, cx| {
                    this.picker = false;
                    this.stack_scroll.set_offset(gpui::point(px(0.), px(0.)));
                    this.side = side;
                    this.drag = None;
                    this.selected_device = Some(name.clone());
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_1()
                            .min_w_0()
                            .mr_2()
                            .flex_col()
                            .gap_1()
                            .items_start()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .w_full()
                                    .truncate()
                                    .child(if split {
                                        let lane = dev.state.as_ref().unwrap().side(side);
                                        format!(
                                            "{} mono{}",
                                            if side == 0 { "Left" } else { "Right" },
                                            if lane.mute {
                                                "  •  Muted"
                                            } else if lane.solo {
                                                "  •  Solo"
                                            } else {
                                                ""
                                            }
                                        )
                                    } else {
                                        dev.name.clone()
                                    }),
                            )
                            .child(div().text_xs().text_color(c(TEXT_MUTED)).child(format!(
                                "{}   /   {} ch   /   {} Hz",
                                if dev.clip.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                                    "CLIP"
                                } else if self.recording && is_enabled {
                                    "Recording"
                                } else if is_capturing {
                                    "Live"
                                } else if is_enabled {
                                    "Enabled"
                                } else {
                                    "Off"
                                },
                                if split { 1 } else { dev.channels },
                                dev.sample_rate
                            ))),
                    )
                    .when(!split, |row| row.child(self.device_switch(dev, cx)))
                    .when(split, |row| {
                        row.child(div().text_xs().text_color(c(TEXT_SECONDARY)).child(format!(
                                "{:+.1} dB",
                                dev.state
                                    .as_ref()
                                    .unwrap()
                                    .side(side)
                                    .stages()
                                    .iter()
                                    .filter(|s| s.enabled && s.kind == crate::rack::Kind::Gain)
                                    .map(|s| s.values[0])
                                    .sum::<f32>()
                            )))
                    }),
            )
            .child(self.render_level_meter(peak_db, rms_db))
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(c(TEXT_MUTED))
                    .child(level("Peak", peak_db))
                    .child(level("RMS", rms_db)),
            )
    }

    fn render_level_meter(&self, peak_db: f32, rms_db: f32) -> impl IntoElement {
        let peak_width = Self::db_to_width(peak_db);
        let rms_width = Self::db_to_width(rms_db);

        div()
            .h(px(6.0))
            .rounded_full()
            .bg(c(BG_ELEVATED))
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(gpui::relative(peak_width))
                    .bg(if peak_db > -6.0 {
                        c(DANGER)
                    } else if peak_db > -20.0 {
                        c(WARNING)
                    } else {
                        c(SUCCESS)
                    })
                    .rounded_full(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .h_full()
                    .w(gpui::relative(rms_width))
                    .bg(c(ACCENT))
                    .rounded_full(),
            )
    }

    fn db_to_width(db: f32) -> f32 {
        if db.is_infinite() || db.is_nan() {
            return 0.0;
        }
        ((db + 60.0) / 60.0).clamp(0.0, 1.0)
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled_count = self
            .audio
            .devices
            .read()
            .iter()
            .filter(|d| d.state.as_ref().map(|s| s.enabled).unwrap_or(false))
            .count();

        div()
            .flex_none()
            .min_h(px(42.))
            .gap_4()
            .py_2()
            .flex()
            .items_center()
            .justify_between()
            .px(px(24.0))
            .border_t_1()
            .border_color(c(BORDER))
            .bg(c(BG_CARD))
            .text_xs()
            .text_color(c(TEXT_MUTED))
            .when(self.split_plan.is_none(), |row| {
                row.when(self.recording, |r| {
                    r.child(
                        div()
                            .id("paste-note")
                            .cursor_pointer()
                            .text_color(c(TEXT_PRIMARY))
                            .child("Paste marker note")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(clock) = this.audio.clock() {
                                    if let Some(note) =
                                        cx.read_from_clipboard().and_then(|item| item.text())
                                    {
                                        match clock.note(&note) {
                                            Ok(()) => {
                                                this.notice = Some("Marker with note saved".into())
                                            }
                                            Err(e) => this.error_message = Some(e.to_string()),
                                        }
                                    } else {
                                        this.notice =
                                            Some("Copy a note to the clipboard first".into())
                                    }
                                }
                                cx.notify()
                            })),
                    )
                })
                .when(!self.recording && self.project.is_none(), |r| {
                    r.child(
                        div()
                            .id("studio")
                            .cursor_pointer()
                            .text_color(c(TEXT_PRIMARY))
                            .child("Studio")
                            .on_click(cx.listener(|this, _, _, cx| this.open_studio(cx))),
                    )
                })
                .child(
                    div()
                        .id("quality")
                        .flex_none()
                        .px_3()
                        .py_1()
                        .bg(c(ACCENT))
                        .text_color(c(TEXT_PRIMARY))
                        .rounded_md()
                        .cursor_pointer()
                        .child(if self.quality {
                            "Done"
                        } else {
                            "Recording settings"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.quality = !this.quality;
                            cx.notify();
                        })),
                )
            })
            .when(self.split_plan.is_none(), |row| {
                row.child(
                    div()
                        .id("recording-folder")
                        .flex_none()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .text_color(c(TEXT_PRIMARY))
                        .bg(c(BG_ELEVATED))
                        .cursor_pointer()
                        .hover(|s| s.bg(c(BORDER)))
                        .when(self.recording || self.busy || self.picking_file, |s| {
                            s.opacity(0.5)
                        })
                        .child("Recording folder...")
                        .on_click(cx.listener(|this, _, _, cx| this.recording_folder(cx))),
                )
            })
            .child(format!(
                "{} device{} enabled",
                enabled_count,
                if enabled_count == 1 { "" } else { "s" }
            ))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(c(if self.error_message.is_some() {
                        0xff9696
                    } else {
                        TEXT_SECONDARY
                    }))
                    .child(if let Some(err) = &self.error_message {
                        format!("Error: {err}")
                    } else if let Some(notice) = &self.notice {
                        notice.clone()
                    } else if let Some(path) = &self.save_path {
                        format!("Saved: {path}")
                    } else {
                        let cfg = self.audio.config.read();
                        format!(
                            "{}   /   {} Hz   /   {}   /   {}   /   {}",
                            cfg.session.format.label(),
                            cfg.session.sample_rate,
                            cfg.session.quality_label(),
                            if cfg.session.single_file {
                                "Multitrack"
                            } else {
                                "Separate files"
                            },
                            cfg.session.output_dir.display()
                        )
                    }),
            )
    }

    fn format_elapsed(&self) -> String {
        let s = self.elapsed_seconds;
        format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    }

    pub fn get_filters(&self, device: &str) -> Filters {
        self.audio
            .devices
            .read()
            .iter()
            .find(|d| d.name == device)
            .and_then(|d| {
                d.state.as_ref().map(|s| {
                    if d.is_split() {
                        s.side(self.side)
                    } else {
                        s.filters.clone()
                    }
                })
            })
            .unwrap_or_default()
    }
}
fn level(label: &str, v: f32) -> String {
    if v.is_finite() {
        format!("{label}  {v:.1} dB")
    } else {
        format!("{label}  -- dB")
    }
}
impl AppState {
    fn adjust(&mut self, x: f32, cx: &mut Context<Self>) {
        if let (Some(d), Some(name)) = (self.drag, self.selected_device.clone()) {
            let mut f = self.get_filters(&name);
            let t = ((x - d.left) / d.width.max(1.)).clamp(0., 1.);
            let v = ((d.min + t * (d.max - d.min)) / d.step).round() * d.step;
            f.edit_stack(|list| {
                if let Some(stage) = list.iter_mut().find(|n| n.id == d.stage) {
                    stage.set(d.param, v)
                }
            });
            self.update_filters(&name, f, cx);
        }
    }
    fn render_filter_panel(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .id("processing")
            .min_w_0()
            .min_h_0()
            .flex_1()
            .overflow_hidden()
            .p_5()
            .flex()
            .flex_col()
            .gap_3();
        let Some(name) = self.selected_device.as_ref() else {
            return panel.child(if self.initialized {
                "No inputs found. Connect a microphone and refresh."
            } else {
                "Looking for audio inputs..."
            });
        };
        let f = self.get_filters(name);
        let stereo = self
            .audio
            .devices
            .read()
            .iter()
            .any(|d| d.name == *name && d.channels >= 2);
        let split = stereo
            && self
                .audio
                .devices
                .read()
                .iter()
                .any(|d| d.name == *name && d.is_split());
        let locked = self.recording || self.busy;
        let mode = |id: &'static str, mono: bool, target_split: bool| {
            let selected = split == target_split && (split || f.mono == mono);
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .text_sm()
                .bg(c(if selected { ACCENT } else { BORDER }))
                .when(!locked, |s| s.cursor_pointer().hover(|s| s.opacity(0.8)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.recording || this.busy {
                        return;
                    }
                    if let Some(name) = this.selected_device.clone() {
                        let mut filters = this
                            .audio
                            .devices
                            .read()
                            .iter()
                            .find(|d| d.name == name)
                            .and_then(|d| d.state.as_ref())
                            .map(|s| s.filters.clone())
                            .unwrap_or_default();
                        filters.mono = mono;
                        filters.split_mono = target_split;
                        this.side = 0;
                        this.drag = None;
                        this.apply_filters(&name, None, filters, cx);
                    }
                }))
                .child(id)
        };
        macro_rules! toggle {
            ($title:expr,$key:ident) => {{
                let on = f.$key;
                div()
                    .id(stringify!($key))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(name) = this.selected_device.clone() {
                            let mut filters = this.get_filters(&name);
                            filters.$key = !filters.$key;
                            this.update_filters(&name, filters, cx);
                        }
                    }))
                    .child(
                        div()
                            .rounded_full()
                            .w(px(34.))
                            .h(px(20.))
                            .p(px(3.))
                            .bg(c(if on { ACCENT } else { 0x495263 }))
                            .child(
                                div()
                                    .rounded_full()
                                    .size(px(14.))
                                    .ml(px(if on { 14. } else { 0. }))
                                    .bg(c(TEXT_PRIMARY)),
                            ),
                    )
                    .child($title)
            }};
        }
        let card = || {
            div()
                .flex_none()
                .flex()
                .flex_col()
                .rounded_lg()
                .border_1()
                .border_color(c(BORDER))
                .bg(c(BG_CARD))
                .px_4()
                .py_3()
                .gap_1()
        };
        let line = || {
            div()
                .flex()
                .gap_3()
                .flex_wrap()
                .items_center()
                .mb_1()
                .font_weight(FontWeight::SEMIBOLD)
        };
        let stages = f.stages();
        let columns = if width >= 1090. {
            3
        } else if width >= 855. {
            2
        } else {
            1
        };
        let title = if split {
            format!(
                "{} mono   /   {}",
                if self.side == 0 { "Left" } else { "Right" },
                name
            )
        } else {
            name.clone()
        };
        let input = card().child(
            line()
                .child(toggle!("Mute", mute))
                .child(toggle!("Solo", solo))
                .when(stereo, |row| {
                    row.when(locked, |r| r.opacity(0.6))
                        .when(split, |r| r.child(mode("Merge to stereo", false, false)))
                        .when(!split, |r| {
                            r.child(mode("Stereo", false, false))
                                .child(mode("Split L / R", false, true))
                                .child(mode("Mix to mono", true, false))
                        })
                }),
        );
        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Filter order  /  {}", stages.len())),
            )
            .child(
                div()
                    .when(cfg!(test), |el| probe(el, "add".to_string()))
                    .id("add-effect")
                    .rounded_md()
                    .bg(c(ACCENT))
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.picker = !this.picker;
                        if this.picker {
                            this.stack_scroll.set_offset(gpui::point(px(0.), px(0.)));
                        }
                        cx.notify();
                    }))
                    .child(if self.picker {
                        "Close menu"
                    } else {
                        "+ Add filter"
                    }),
            );
        let preset_button = |save: bool| {
            let label = if save { "Save preset" } else { "Load preset" };
            div()
                .id(label)
                .flex_none()
                .px_3()
                .py_2()
                .rounded_md()
                .text_sm()
                .cursor_pointer()
                .bg(c(BG_ELEVATED))
                .border_1()
                .border_color(c(BORDER))
                .hover(|s| s.bg(c(BORDER)))
                .when(self.busy || self.picking_file, |s| s.opacity(0.5))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if save {
                        this.save_preset(cx);
                    } else {
                        this.load_preset(cx);
                    }
                }))
        };
        let panel = panel
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(preset_button(true))
                    .child(preset_button(false)),
            )
            .child(input)
            .child(bar);
        let mut rack = div()
            .id("filter-stack")
            .track_scroll(&self.stack_scroll)
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap_3();
        if self.picker {
            rack = rack.child(self.effect_menu(cx));
        }
        if stages.is_empty() {
            rack = rack.child(
                div()
                    .text_color(c(TEXT_SECONDARY))
                    .child("No filters. Add a filter to start processing this input."),
            );
        }
        for (row, group) in stages.chunks(columns).enumerate() {
            let mut strip = div().flex_none().flex().gap_3().items_start();
            for (col, stage) in group.iter().enumerate() {
                strip = strip.child(self.effect_card(stage, row * columns + col, stages.len(), cx));
            }
            for _ in group.len()..columns {
                strip = strip.child(div().flex_1());
            }
            rack = rack.child(strip);
        }
        panel.child(rack)
    }
}
impl AppState {
    fn split_view(
        &self,
        plan: &crate::audio::split::Plan,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut channel = 1;
        let mut rows = div()
            .id("mic-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let names: Vec<_> = self
            .audio
            .config
            .read()
            .devices
            .iter()
            .map(|d| d.name.clone())
            .collect();
        for (i, mic) in plan.mics.iter().enumerate() {
            let label = if mic.channels == 1 {
                format!("Ch {channel}   /   Mono")
            } else {
                format!("Ch {channel}-{}   /   Stereo", channel + 1)
            };
            channel += mic.channels;
            let can_pair =
                mic.channels == 2 || plan.mics.get(i + 1).is_some_and(|m| m.channels == 1);
            let choices = names.clone();
            let row = div()
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .bg(c(BG_CARD))
                .rounded_lg()
                .child(div().w(px(145.)).text_color(c(0xaacfff)).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(plan.output_name(i)),
                )
                .when(!plan.embedded && !choices.is_empty(), |row| {
                    row.child(
                        div()
                            .id(("mic-name", i))
                            .cursor_pointer()
                            .text_sm()
                            .rounded_md()
                            .bg(c(BORDER))
                            .px_3()
                            .py_2()
                            .child("Cycle name")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.busy {
                                    return;
                                }
                                if let Some(m) =
                                    this.split_plan.as_mut().and_then(|p| p.mics.get_mut(i))
                                {
                                    let next = choices
                                        .iter()
                                        .position(|n| n == &m.name)
                                        .map_or(0, |v| v + 1);
                                    m.name = choices.get(next).cloned().unwrap_or_default();
                                    cx.notify();
                                }
                            })),
                    )
                })
                .when(!plan.embedded && can_pair, |row| {
                    row.child(
                        div()
                            .id(("mic-pair", i))
                            .cursor_pointer()
                            .rounded_md()
                            .bg(c(BORDER))
                            .px_3()
                            .py_2()
                            .child(if mic.channels == 2 {
                                "Split to mono"
                            } else {
                                "Pair with next"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.busy {
                                    return;
                                }
                                if let Some(plan) = this.split_plan.as_mut() {
                                    plan.toggle_pair(i);
                                    cx.notify();
                                }
                            })),
                    )
                });
            rows = rows.child(row);
        }
        let help = if plan.embedded {
            "Microphone names and channel groups recovered from the recording."
        } else if names.is_empty() {
            "No microphone names were stored. Pair adjacent channels for stereo or keep them as mono."
        } else {
            "No microphone names were stored. Pair adjacent channels for stereo, then cycle through saved microphone names."
        };
        let filename = plan
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let details = format!(
            "{} channels   /   {} Hz   /   {} bit PCM",
            plan.spec.channels, plan.spec.sample_rate, plan.spec.bits_per_sample
        );
        let export_label = if self.busy {
            "Exporting...".to_string()
        } else {
            format!(
                "Export {} WAV{}",
                plan.mics.len(),
                if plan.mics.len() == 1 { "" } else { "s" }
            )
        };
        let action = div()
            .id("export-wav")
            .flex_none()
            .cursor_pointer()
            .rounded_md()
            .bg(c(ACCENT))
            .px_4()
            .py_2()
            .when(self.busy, |s| s.opacity(0.6))
            .hover(|s| s.opacity(0.9))
            .child(export_label)
            .on_click(cx.listener(|this, _, _, cx| this.export_wav(cx)));
        let footer =
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_4()
                .child(div().flex_1().text_color(c(TEXT_SECONDARY)).child(
                    "Files go into a new folder beside the WAV. The original stays unchanged.",
                ))
                .child(action);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
            .child(
                div()
                    .flex_none()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(filename),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(c(TEXT_SECONDARY))
                    .child(details),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(c(if plan.embedded {
                        TEXT_SECONDARY
                    } else {
                        WARNING
                    }))
                    .child(help),
            )
            .child(rows)
            .child(footer)
    }
}
impl AppState {
    pub fn edit_effects(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Vec<Stage>)) {
        if let Some(name) = self.selected_device.clone() {
            let mut f = self.get_filters(&name);
            f.edit_stack(edit);
            self.update_filters(&name, f, cx);
        }
    }
    fn effect_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap_2()
            .p_3()
            .bg(c(BG_CARD))
            .rounded_lg()
            .children(Kind::ALL.into_iter().map(|kind| {
                div()
                    .when(cfg!(test), |el| probe(el, kind.name().to_string()))
                    .id(kind.name())
                    .rounded_md()
                    .bg(c(BG_ELEVATED))
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(BORDER)))
                    .child(kind.name())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.picker = false;
                        this.stack_scroll.scroll_to_bottom();
                        this.edit_effects(cx, |list| {
                            let id = list.iter().map(|s| s.id).max().unwrap_or(0) + 1;
                            list.push(Stage::new(id, kind));
                        });
                    }))
            }))
    }
    fn effect_card(
        &self,
        stage: &Stage,
        index: usize,
        count: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = stage.id;
        let vst = stage.plugin.clone();
        let action = |key: &'static str, label: String, active: bool| {
            let attached = vst.clone();
            let enabled = stage.enabled;
            let auto = stage.auto_open;
            div()
                .when(cfg!(test), |el| probe(el, format!("{id}-{key}")))
                .id(SharedString::from(format!("fx-{id}-{key}")))
                .text_xs()
                .rounded_md()
                .px_2()
                .py_1()
                .bg(c(if active { 0x244578 } else { BG_ELEVATED }))
                .cursor_pointer()
                .hover(|s| s.bg(c(if key == "remove" { 0x803842 } else { 0x394658 })))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut duplicate = None;
                    if let Some(effect) = attached.as_ref() {
                        if key == "copy" {
                            match effect.duplicate() {
                                Ok(copy) => duplicate = Some(copy),
                                Err(e) => {
                                    this.error_message = Some(e);
                                    cx.notify();
                                    return;
                                }
                            }
                        }
                        if key == "bypass" && auto {
                            let opened = this
                                .editors
                                .iter()
                                .any(|e| &e.effect == effect && e.visible());
                            if opened == enabled {
                                this.toggle_plugin(effect.clone(), cx);
                            }
                        }
                    }
                    let names: Vec<_> = this
                        .audio
                        .devices
                        .read()
                        .iter()
                        .filter(|d| Some(&d.name) != this.selected_device.as_ref())
                        .map(|d| d.name.clone())
                        .collect();
                    this.edit_effects(cx, |list| {
                        let Some(i) = list.iter().position(|s| s.id == id) else {
                            return;
                        };
                        let size = list.len();
                        let n = &mut list[i];
                        match key {
                            "bypass" => n.enabled = !n.enabled,
                            "auto" => n.auto_open = !n.auto_open,
                            "earlier" if i > 0 => list.swap(i, i - 1),
                            "later" if i + 1 < size => list.swap(i, i + 1),
                            "remove" => {
                                list.remove(i);
                            }
                            "copy" => {
                                let mut next = list[i].clone();
                                next.plugin = duplicate.clone();
                                next.id = list.iter().map(|s| s.id).max().unwrap_or(0) + 1;
                                list.insert(i + 1, next);
                            }
                            "reset" => *n = Stage::new(id, n.kind),
                            "detector" => n.peak = !n.peak,
                            "method" => n.speex = !n.speex,
                            "preset" => {
                                let gate = !n.gate_preset;
                                let enabled = n.enabled;
                                *n = Stage::new(id, Kind::Expander);
                                n.gate_preset = gate;
                                n.enabled = enabled;
                                if gate {
                                    n.values[0] = 10.;
                                    n.values[3] = 125.;
                                }
                            }
                            "key" => {
                                let next = n
                                    .sidechain
                                    .as_ref()
                                    .and_then(|key| names.iter().position(|s| s == key))
                                    .map_or(0, |j| j + 1);
                                n.sidechain = names.get(next).cloned();
                            }
                            _ => {}
                        }
                    });
                }))
        };
        let top = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .text_color(c(0x96baff))
                    .child(format!("{:02}", index + 1)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(stage.kind.name()),
            )
            .child(action(
                "bypass",
                if stage.enabled { "On" } else { "Off" }.into(),
                stage.enabled,
            ));
        let tools = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .mt_2()
            .when(index > 0, |r| {
                r.child(action("earlier", "Earlier".into(), false))
            })
            .when(index + 1 < count, |r| {
                r.child(action("later", "Later".into(), false))
            })
            .child(action("copy", "Copy".into(), false))
            .child(action("reset", "Reset".into(), false))
            .child(action("remove", "Remove".into(), false));
        let mut card = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(c(if stage.enabled { BORDER } else { 0x252933 }))
            .bg(c(BG_CARD))
            .child(top);
        if stage.kind == Kind::Vst {
            let plugin = stage.plugin.clone();
            let opened = plugin
                .as_ref()
                .is_some_and(|p| self.editors.iter().any(|e| e.effect == *p && e.visible()));
            card = card
                .child(div().text_xs().text_color(c(TEXT_SECONDARY)).child(
                    if stage.plugin_name.is_empty() {
                        "Choose a trusted 64-bit effect DLL.".to_string()
                    } else {
                        stage.plugin_name.clone()
                    },
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("dll-{id}")))
                        .cursor_pointer()
                        .rounded_md()
                        .bg(c(BORDER))
                        .px_2()
                        .py_1()
                        .child(if plugin.is_some() {
                            "Change plug-in"
                        } else {
                            "Load VST 2 DLL"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_plugin(id, cx))),
                )
                .child(action(
                    "auto",
                    format!(
                        "Open when active: {}",
                        if stage.auto_open { "Yes" } else { "No" }
                    ),
                    stage.auto_open,
                ))
                .when_some(plugin, |card, plugin| {
                    card.child(
                        div()
                            .id(SharedString::from(format!("editor-{id}")))
                            .cursor_pointer()
                            .text_color(c(0xaacfff))
                            .text_sm()
                            .child(if opened {
                                "Close interface"
                            } else {
                                "Open interface"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_plugin(plugin.clone(), cx)
                            })),
                    )
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(c(TEXT_MUTED))
                        .child("Reload the DLL each session. Mono effects sum stereo inputs."),
                );
        }
        if stage.kind == Kind::Echo {
            card=card.child(div().text_xs().text_color(c(TEXT_SECONDARY)).child("Uses default speaker playback during recording. Keep mic monitoring on a separate output."));
        }
        if stage.kind == Kind::Suppress {
            card = card.child(action(
                "method",
                if stage.speex {
                    "Method: Speex"
                } else {
                    "Method: RNNoise"
                }
                .into(),
                false,
            ));
        }
        if stage.kind == Kind::Expander {
            card = card.child(action(
                "preset",
                if stage.gate_preset {
                    "Preset: Gate"
                } else {
                    "Preset: Expander"
                }
                .into(),
                false,
            ));
        }
        if matches!(stage.kind, Kind::Expander | Kind::Upward) {
            card = card.child(action(
                "detector",
                if stage.peak {
                    "Detection: Peak"
                } else {
                    "Detection: RMS"
                }
                .into(),
                false,
            ));
        }
        if stage.kind == Kind::Compressor {
            let devices = self.audio.devices.read();
            let has_other = devices
                .iter()
                .any(|d| Some(&d.name) != self.selected_device.as_ref());
            let key = stage.sidechain.as_ref();
            let inactive = key.is_some_and(|name| {
                !devices
                    .iter()
                    .any(|d| d.name == *name && d.state.as_ref().is_some_and(|s| s.enabled))
            });
            card = card.child(
                div()
                    .text_xs()
                    .text_color(c(TEXT_MUTED))
                    .child("Sidechain / ducking source"),
            );
            if has_other || key.is_some() {
                card = card.child(action(
                    "key",
                    format!("{}  /  Next", key.map(String::as_str).unwrap_or("None")),
                    key.is_some(),
                ));
                if inactive {
                    card = card.child(
                        div()
                            .text_xs()
                            .text_color(c(WARNING))
                            .child("Enable the source input to use ducking."),
                    );
                }
            } else {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(c(TEXT_SECONDARY))
                        .child("Connect another input to use ducking."),
                );
            }
        }
        if stage.kind == Kind::Invert {
            card = card.child(
                div()
                    .text_color(c(TEXT_SECONDARY))
                    .text_xs()
                    .child("Reverses the sign of every sample."),
            );
        }
        for (i, p) in stage.kind.params().iter().enumerate() {
            if stage.kind == Kind::Suppress && i != usize::from(stage.speex) {
                continue;
            }
            let value = stage.values[i];
            let pct = ((value - p.min) / (p.max - p.min)).clamp(0., 1.);
            let bounds = Rc::new(Cell::new((0f32, 0f32)));
            let b = bounds.clone();
            let step = |sign: i32| {
                div()
                    .when(cfg!(test), |el| probe(el, format!("step-{id}-{i}-{sign}")))
                    .id(SharedString::from(format!("step-{id}-{i}-{sign}")))
                    .px_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(BORDER)))
                    .child(if sign < 0 { "-" } else { "+" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_effects(cx, |list| {
                            if let Some(s) = list.iter_mut().find(|s| s.id == id) {
                                s.set(i, s.values[i] + p.step * sign as f32);
                            }
                        })
                    }))
            };
            let text = format!(
                "{:.*} {}",
                if p.step >= 1. {
                    0
                } else if p.step < 0.1 {
                    2
                } else {
                    1
                },
                value,
                p.unit
            );
            let label = div()
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .child(div().text_color(c(0xc6cedd)).child(p.label))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(c(0xaacfff))
                        .child(step(-1))
                        .child(text)
                        .child(step(1)),
                );
            let track = div()
                .relative()
                .h(px(19.))
                .mx_2()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        let (left, width) = bounds.get();
                        this.drag = Some(Drag {
                            left,
                            width,
                            min: p.min,
                            max: p.max,
                            step: p.step,
                            stage: id,
                            param: i,
                        });
                        this.adjust(e.position.x.into(), cx);
                    }),
                )
                .child(
                    gpui::canvas(
                        move |bounds, _, _| {
                            #[cfg(test)]
                            crate::app::interaction::record(
                                format!("slide-{id}-{i}"),
                                bounds.center(),
                            );
                            b.set((bounds.origin.x.into(), bounds.size.width.into()))
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .w_full()
                        .h(px(3.))
                        .rounded_full()
                        .bg(c(BORDER))
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(gpui::relative(pct))
                                .bg(c(if stage.enabled { ACCENT } else { TEXT_MUTED })),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .left(gpui::relative(pct))
                        .ml(px(-6.))
                        .rounded_full()
                        .size(px(12.))
                        .bg(c(0xdbeafe)),
                );
            card = card.child(div().flex().flex_col().child(label).child(track));
        }
        card.child(tools)
    }
}

#[cfg(not(test))]
fn probe(d: gpui::Div, _: String) -> gpui::Div {
    d
}
#[cfg(test)]
fn probe(d: gpui::Div, name: String) -> gpui::Div {
    d.on_children_prepainted(move |bounds, _, _| {
        if let Some(b) = bounds.first() {
            crate::app::interaction::record(name.clone(), b.center());
        }
    })
}
impl AppState {
    fn quality_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::config::{OutputFormat::*, SessionConfig};
        let session = self.audio.config.read().session.clone();
        let locked = self.busy || self.recording;
        let button = |name: &'static str, on: bool, change: fn(&mut SessionConfig)| {
            div()
                .id(name)
                .rounded_md()
                .bg(c(if on { ACCENT } else { BG_ELEVATED }))
                .px_3()
                .py_1()
                .text_sm()
                .child(name)
                .when(!locked, |s| s.cursor_pointer().hover(|s| s.opacity(0.85)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.busy || this.recording {
                        return;
                    }
                    {
                        let mut cfg = this.audio.config.write();
                        change(&mut cfg.session);
                        if matches!(cfg.session.format, Mp3 | Opus | Aac) {
                            cfg.session.single_file = false;
                        }
                    }
                    this.notice = None;
                    this.error_message = None;
                    if let Err(e) = this.audio.save_config() {
                        this.error_message = Some(e);
                    }
                    cx.notify();
                }))
        };
        let row = |label: &'static str| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().w(px(102.)).text_color(c(TEXT_SECONDARY)).child(label))
        };
        let route =
            |id: &'static str, selected: &Option<String>, choices: Vec<(String, String)>| {
                let current = choices
                    .iter()
                    .position(|(key, _)| Some(key) == selected.as_ref());
                let title = if selected.is_none() {
                    "Off".to_string()
                } else {
                    current
                        .map(|i| choices[i].1.clone())
                        .unwrap_or("Disconnected".into())
                };
                let next = if selected.is_none() {
                    choices.first()
                } else {
                    current.and_then(|i| choices.get(i + 1))
                }
                .map(|(key, _)| key.clone());
                div()
                    .id(id)
                    .max_w(px(275.))
                    .truncate()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(c(if selected.is_some() {
                        ACCENT
                    } else {
                        BG_ELEVATED
                    }))
                    .cursor_pointer()
                    .child(format!("{id}  ·  {title}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.recording || this.busy {
                            return;
                        }
                        {
                            let mut cfg = this.audio.config.write();
                            let target = match id {
                                "Headphones" => &mut cfg.session.monitor_out,
                                "Mix-minus" => &mut cfg.session.send_out,
                                _ => &mut cfg.session.exclude,
                            };
                            *target = next.clone();
                        }
                        if let Err(e) = this.audio.save_config() {
                            this.error_message = Some(e)
                        }
                        cx.notify();
                    }))
            };
        let lossy = matches!(session.format, Mp3 | Opus | Aac);
        let quality = if lossy {
            row("Bitrate")
                .child(button("96 kbps", session.bitrate == 96, |s| s.bitrate = 96))
                .child(button("128 kbps", session.bitrate == 128, |s| {
                    s.bitrate = 128
                }))
                .child(button("192 kbps", session.bitrate == 192, |s| {
                    s.bitrate = 192
                }))
                .child(button("256 kbps", session.bitrate == 256, |s| {
                    s.bitrate = 256
                }))
                .child(button("320 kbps", session.bitrate == 320, |s| {
                    s.bitrate = 320
                }))
        } else {
            row("Bit depth")
                .child(button("16 bit", session.bit_depth == 16, |s| {
                    s.bit_depth = 16
                }))
                .child(button("24 bit", session.bit_depth == 24, |s| {
                    s.bit_depth = 24
                }))
        };
        let help = if locked {
            "Stop recording to change settings."
        } else {
            match session.format{
 Wav=>"Multitrack WAV keeps microphone names for Split WAV. Split L/R always writes separate files.",
 Flac=>"Lossless compression. Use multitrack WAV for automatic microphone name recovery.",
 Aac=>"AAC in M4A writes separate files per input.",
 Mp3=>"MP3 writes separate files per input. Encoding runs when you stop.",
 Opus=>"Opus writes separate files at 48 kHz. Encoding runs when you stop."
 }
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .px_5()
            .py_3()
            .gap_2()
            .bg(c(BG_CARD))
            .border_b_1()
            .border_color(c(BORDER))
            .when(locked, |s| s.opacity(0.7))
            .child(row("Presets")
 .child(button("Archive",false,|s|{s.format=Wav;s.bit_depth=24;s.sample_rate=48000;s.single_file=true;}))
 .child(button("Podcast",false,|s|{s.format=Mp3;s.bitrate=192;s.sample_rate=48000;s.single_file=false;}))
 .child(button("Voice",false,|s|{s.format=Opus;s.bitrate=96;s.sample_rate=48000;s.single_file=false;})))
            .child(
                row("Format")
                    .child(button("WAV", matches!(session.format, Wav), |s| {
                        s.format = Wav
                    }))
                    .child(button("FLAC", matches!(session.format, Flac), |s| {
                        s.format = Flac
                    }))
                    .child(button("MP3", matches!(session.format, Mp3), |s| {
                        s.format = Mp3
                    }))
                    .child(button("AAC",matches!(session.format,Aac),|s|s.format=Aac))
                    .child(button("Opus", matches!(session.format, Opus), |s| {
                        s.format = Opus;
                        s.sample_rate = 48000;
                    })),
            )
            .child(quality)
            .child(row("Safety").child(div().id("recover-session").cursor_pointer().px_3().py_1().bg(c(BG_ELEVATED)).rounded_md().child("Recover session").on_click(cx.listener(|this,_,_,cx|this.recover(cx)))).child(button("Keep dry WAVs",session.keep_dry,|s|s.keep_dry=!s.keep_dry))
 .child(button("2 s pre-roll",session.pre_roll,|s|s.pre_roll=!s.pre_roll))
 .child(button("Save auto mix",session.auto_mix,|s|s.auto_mix=!s.auto_mix)))
 .child(row("Live sends").child(route("Headphones",&session.monitor_out,self.outputs.clone())).child(route("Mix-minus",&session.send_out,self.outputs.clone())).child(route("Exclude",&session.exclude,self.audio.devices.read().iter().map(|d|(d.name.clone(),d.name.clone())).collect())))
 .child(div().text_xs().text_color(c(TEXT_SECONDARY)).child("Click to cycle outputs. Sends are active during recording. Use headphones to prevent feedback."))
            .child(
                row("Sample rate")
                    .when(!matches!(session.format, Opus), |r| {
                        r.child(button("44.1 kHz", session.sample_rate == 44100, |s| {
                            s.sample_rate = 44100
                        }))
                    })
                    .child(button("48 kHz", session.sample_rate == 48000, |s| {
                        s.sample_rate = 48000
                    })),
            )
            .child(
                row("Output")
                    .when(!lossy, |r| {
                        r.child(button("Multitrack", session.single_file, |s| {
                            s.single_file = true
                        }))
                    })
                    .child(button("Separate files", !session.single_file, |s| {
                        s.single_file = false
                    }))
                    .child(button("Per input", session.channels_per_track == 2, |s| {
                        s.channels_per_track = 2
                    }))
                    .child(button("Force mono", session.channels_per_track == 1, |s| {
                        s.channels_per_track = 1
                    })),
            )
            .child(div().text_xs().text_color(c(TEXT_SECONDARY)).child(help))
    }
}

impl AppState {
    fn studio_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::audio::studio::{self, Action, Project};
        let p = self.project.as_ref().unwrap();
        let button = |name: &'static str, on: bool, change: fn(&mut Project)| {
            div()
                .when(cfg!(test), |d| probe(d, name.to_string()))
                .id(name)
                .bg(c(if on { ACCENT } else { BG_ELEVATED }))
                .rounded_md()
                .px_3()
                .py_2()
                .cursor_pointer()
                .hover(|s| s.opacity(0.8))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.busy {
                        if let Some(p) = &mut this.project {
                            change(p)
                        }
                        cx.notify();
                    }
                }))
        };
        let action = |name: &'static str, a: Action| {
            div()
                .id(name)
                .rounded_md()
                .bg(c(if a == Action::Export {
                    ACCENT
                } else {
                    BG_ELEVATED
                }))
                .px_3()
                .py_2()
                .cursor_pointer()
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| this.studio_action(a, cx)))
        };
        let row = || div().flex().items_center().flex_wrap().gap_2();
        let count = p.wave.len();
        div().id("studio-view").flex_1().min_h_0().overflow_y_scroll().p_5().child(div().flex().flex_col().gap_4()
 .child(row().justify_between().child(div().text_xl().font_weight(FontWeight::BOLD).child("Podcast Studio"))
 .child(div().id("back-rec").cursor_pointer().child("Back to recorder").on_click(cx.listener(|this,_,_,cx|{if !this.busy{studio::stop();this.playback=None;this.project=None;this.notice=None;cx.notify();}}))))
 .child(format!("{}    /    {} selected    /    {:.1} seconds",p.files[0].file_name().unwrap_or_default().to_string_lossy(),p.files.len(),p.seconds))
 .child(div().flex().items_center().h(px(120.)).bg(c(BG_CARD)).p_3().rounded_lg().children(p.wave.iter().enumerate().map(|(i,&value)|{
 let pos=i as f64*p.seconds/count as f64;
 div().id(("wave",i)).flex_1().h_full().flex().items_center().cursor_pointer().hover(|s|s.bg(c(BORDER))).child(div().w_full().h(px(2.+value*85.)).bg(c(if pos<p.cursor||pos>=p.end.unwrap_or(p.seconds){BORDER}else{ACCENT})))
 .on_click(cx.listener(move|this,_,_,cx|{if let Some(p)=&mut this.project{p.cursor=pos}cx.notify()}))
 })))
 .child(row().child(format!("Cursor {:.2} s",p.cursor)).child(button("-1 s",false,|p|p.cursor=(p.cursor-1.).max(0.))).child(button("+1 s",false,|p|p.cursor=(p.cursor+1.).min((p.seconds-0.05).max(0.))))
 .when(p.files.len()==1,|r|r.child(button("Set end",false,|p|p.end=Some(p.cursor))).child(button("Trim to range",p.trim,|p|p.trim=!p.trim)).child(format!("End {:.2} s",p.end.unwrap_or(p.seconds))))
 .child(button("Reset range",false,|p|{p.cursor=0.;p.end=None;p.trim=false})))
 .child("Click the waveform to seek. Previews play up to 20 seconds from the cursor.")
 .child(row().child(action("Original",Action::Raw)).child(action("Processed",Action::Clean)).child(action("Removed sound",Action::Removed)).child(button("Stop audio",false,|_|studio::stop()))
 .child(button("Speed",false,|p|p.speed=(p.speed+1)%5)).child(format!("{}x",[1.,1.25,1.5,2.,0.75][p.speed])))
 .child(row().child(button("Spectral cleanup",!p.ai,|p|p.ai=false)).child(button("DeepFilterNet",p.ai,|p|p.ai=true))
 .child(button("Normalize",p.normalize,|p|p.normalize=!p.normalize)).child(button("-16 LUFS",p.target == -16,|p|p.target= -16)).child(button("-19 LUFS",p.target == -19,|p|p.target= -19)))
 .child(row().child(button("Local transcript",p.speech,|p|p.speech=!p.speech)).child(button("Label L/R speakers",p.stereo,|p|{p.stereo=!p.stereo;p.speech=true})))
 .child(div().text_color(c(TEXT_SECONDARY)).child("Exports a stereo mix, silence and loudness report, and optional TXT and SRT. Use L/R labels only for one speaker per channel. Source files stay unchanged."))
 .child(row().child(action("Export selected files",Action::Export)).child(format!("{}   /   {}",self.audio.config.read().session.format.label(),self.audio.config.read().session.output_dir.display())))
 .when(self.busy,|r|r.child(row().child(p.progress.read().clone()).child(div().id("cancel-job").cursor_pointer().child("Cancel after file").on_click(cx.listener(|this,_,_,_|{if let Some(p)=&this.project{p.cancel.store(true,std::sync::atomic::Ordering::Release)}})))))
 )
    }
}
