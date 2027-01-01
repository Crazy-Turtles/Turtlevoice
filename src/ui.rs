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
    set: fn(&mut Filters, f32),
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
            .child(self.render_header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .child(self.render_device_list(cx))
                    .child(self.render_filter_panel(cx)),
            )
            .child(self.render_footer())
    }
}

impl AppState {
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
                            .child(if self.busy {
                                if recording {
                                    "Saving...".to_string()
                                } else {
                                    "Starting...".to_string()
                                }
                            } else if !self.initialized {
                                "Scanning...".to_string()
                            } else if recording {
                                format!("● REC {}", elapsed)
                            } else {
                                "○ Stopped".to_string()
                            }),
                    )
                    .child(
                        div()
                            .id("refresh-btn")
                            .when(self.recording || self.busy || !self.initialized, |s| {
                                s.opacity(0.45)
                            })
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
                                this.refresh_devices(cx);
                            }))
                            .child("↻ Refresh"),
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
                                if self.recording && is_enabled {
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
                            dev.state.as_ref().unwrap().side(side).gain_db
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

    fn render_footer(&self) -> impl IntoElement {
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
                    } else if let Some(path) = &self.save_path {
                        format!("Saved: {path}")
                    } else {
                        let cfg = self.audio.config.read();
                        format!(
                            "WAV   /   {} Hz   /   {} bit   /   {}",
                            cfg.session.sample_rate,
                            cfg.session.bit_depth,
                            if cfg.session.single_file {
                                "Multitrack"
                            } else {
                                "Separate files"
                            }
                        )
                    }),
            )
    }

    fn format_elapsed(&self) -> String {
        let s = self.elapsed_seconds;
        format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    }

    fn get_filters(&self, device: &str) -> Filters {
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
            (d.set)(&mut f, v.clamp(d.min, d.max));
            self.update_filters(&name, f, cx);
        }
    }
    fn render_filter_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div()
            .id("processing")
            .min_w_0()
            .flex_1()
            .overflow_y_scroll()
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
        macro_rules! slider {
            ($label:expr,$key:ident,$min:expr,$max:expr,$step:expr,$unit:expr) => {{
                let (min, max, step) = ($min as f32, $max as f32, $step as f32);
                let pct = ((f.$key - min) / (max - min)).clamp(0., 1.);
                let bounds = Rc::new(Cell::new((0f32, 0f32)));
                let b = bounds.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(31.))
                    .text_sm()
                    .child(div().w(px(94.)).text_color(c(0xc6cedd)).child($label))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h(px(26.))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                    let (left, width) = bounds.get();
                                    this.drag = Some(Drag {
                                        left,
                                        width,
                                        min,
                                        max,
                                        step,
                                        set: |f, v| f.$key = v,
                                    });
                                    this.adjust(e.position.x.into(), cx);
                                }),
                            )
                            .child(
                                gpui::canvas(
                                    move |bounds, _, _| {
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
                                    .top(px(11.))
                                    .w_full()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(c(BORDER))
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .w(gpui::relative(pct))
                                            .bg(c(ACCENT)),
                                    ),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(6.))
                                    .left(gpui::relative(pct))
                                    .ml(px(-7.))
                                    .rounded_full()
                                    .size(px(14.))
                                    .bg(c(0xdbeafe)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(82.))
                            .text_right()
                            .text_color(c(0xaacfff))
                            .child(format!(
                                "{:.*} {}",
                                if step >= 1. {
                                    0
                                } else if step < 0.1 {
                                    2
                                } else {
                                    1
                                },
                                f.$key,
                                $unit
                            )),
                    )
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
        panel
            .child(
                div()
                    .flex_none()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if split{format!("{} mono   /   {}",if self.side==0{"Left"}else{"Right"},name)}else{name.clone()}),
            )
            .child(
                card()
                    .child(
                        line()
                            .child("Input")
                            .child(toggle!("Mute", mute))
                            .child(toggle!("Solo", solo)),
                    )
                    .when(stereo,|card|card.child(line().when(locked,|s|s.opacity(0.65))
                        .when(split,|row|row.child(mode("Merge to stereo",false,false)))
                        .when(!split,|row|row.child(mode("Stereo",false,false)).child(mode("Split L / R",false,true)).child(mode("Mix to mono",true,false))))
                        .child(div().text_xs().text_color(c(TEXT_SECONDARY)).child(
                        if locked {"Stop recording to change channel mode."}
                        else if split {"Select Left or Right to edit its filters. Merging restores the stereo settings."}
                        else if f.mono {"Combines left and right into the same signal."}
                        else {"Keeps left and right together in one WAV."})))
                    .child(slider!("Gain", gain_db, -24, 24, 0.5, "dB")),
            )
            .child(
                card()
                    .child(line().child(toggle!("Equalizer", eq_enabled)))
                    .child(slider!("120 Hz", eq_low_gain_db, -12, 12, 0.5, "dB"))
                    .child(slider!("400 Hz", eq_low_mid_gain_db, -12, 12, 0.5, "dB"))
                    .child(slider!("1.5 kHz", eq_mid_gain_db, -12, 12, 0.5, "dB"))
                    .child(slider!("4 kHz", eq_high_mid_gain_db, -12, 12, 0.5, "dB"))
                    .child(slider!("10 kHz", eq_high_gain_db, -12, 12, 0.5, "dB")),
            )
            .child(
                card()
                    .child(
                        line()
                            .child(toggle!("High-pass", highpass_enabled))
                            .child(toggle!("Low-pass", lowpass_enabled)),
                    )
                    .child(slider!("High-pass", highpass_hz, 20, 500, 1, "Hz"))
                    .child(slider!("Low-pass", lowpass_hz, 1000, 20000, 100, "Hz")),
            )
            .child(
                card()
                    .child(line().child(toggle!("Compressor", comp_enabled)))
                    .child(slider!("Threshold", comp_threshold_db, -60, 0, 0.5, "dB"))
                    .child(slider!("Ratio", comp_ratio, 1, 20, 0.1, ": 1"))
                    .child(slider!("Attack", comp_attack_ms, 1, 100, 1, "ms"))
                    .child(slider!("Release", comp_release_ms, 10, 1000, 5, "ms"))
                    .child(slider!("Makeup", comp_makeup_db, 0, 24, 0.5, "dB")),
            )
            .child(
                card()
                    .child(line().child(toggle!("Noise gate", gate_enabled)))
                    .child(slider!("Threshold", gate_threshold_db, -80, 0, 0.5, "dB"))
                    .child(slider!("Attack", gate_attack_ms, 1, 100, 1, "ms"))
                    .child(slider!("Release", gate_release_ms, 10, 500, 5, "ms")),
            )
            .child(
                card()
                    .child(line().child(toggle!("Limiter", limiter_enabled)))
                    .child(slider!("Ceiling", limiter_ceiling_db, -12, 0, 0.5, "dB")),
            )
            .child(
                card()
                    .child(line().child(toggle!("Noise suppression", denoise_enabled)))
                    .child(slider!("Strength", denoise_strength, 0, 1, 0.01, "")),
            )
    }
}
