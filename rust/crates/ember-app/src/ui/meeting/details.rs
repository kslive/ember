//! `MeetingDetailsView.swift` — two panes: transcript on the left, summary on the right
//! (empty / generating / ready states), header with rename/copy/regenerate, template chip,
//! regenerate-over-edits confirmation. `SummaryMarkdownView` (dead code in 1.7.1) is not ported.

use std::cell::RefCell;
use std::rc::Rc;

use ember_core::{
    AppLanguage, LocalizedStrings, Meeting, MeetingSummary, ProcessingProgress, ProcessingStage, SpeakerLabel, SummaryExport,
    SummaryTemplate, SummaryTemplates, TranscriptSegment,
};
use ember_core::localization::interpolate;
use ember_design::prelude::*;
use ember_platform::{format, pasteboard, sage, workspace};
use ember_ui::prelude::*;
use ember_ui::view::CoordinateSpace;

use super::editor_model::SummaryEditorModel;
use super::skeleton::summary_skeleton;
use super::web_editor::{summary_web_editor, theme_json, EditorParent};

const MIN_PANE: f64 = 320.0;

/// Inputs of `MeetingDetailsView` (Swift init params + the environment objects it reads).
#[derive(Clone)]
pub struct MeetingDetailsProps {
    pub language: AppLanguage,
    /// `settings.summaryTemplateId` (global default template).
    pub default_template_id: String,
    /// `settings.exportFolderPath`.
    pub export_folder_path: String,
    /// `templateStore.templates`.
    pub templates: Vec<SummaryTemplate>,
    pub editor: Rc<SummaryEditorModel>,
    pub meeting: Meeting,
    /// Shared, not copied per render (long transcripts hold thousands of segments).
    pub segments: Rc<[TranscriptSegment]>,
    pub summary: Option<MeetingSummary>,
    pub is_processing: bool,
    pub progress: Option<ProcessingProgress>,
    /// `SageIntegration.isInstalled` (read per render in Swift).
    pub sage_installed: bool,
    pub on_regenerate: Rc<dyn Fn()>,
    pub on_rename: Rc<dyn Fn(String)>,
    pub on_template_change: Rc<dyn Fn(String)>,
}

/// View `@State` of `MeetingDetailsView`.
#[derive(Clone)]
struct ViewState {
    editing_title: State<bool>,
    title_draft: State<String>,
    title_focused: State<bool>,
    split_fraction: State<f64>,
    confirm_regenerate: State<bool>,
    editor_ready: State<bool>,
    template_open: State<bool>,
}

#[derive(Clone)]
struct Ctx {
    p: Rc<MeetingDetailsProps>,
    s: ViewState,
}

impl Ctx {
    fn t(&self, key: &str) -> String {
        LocalizedStrings::lookup(self.p.language, key)
    }

    /// Recorded id wins; with none, an already-generated summary predates per-meeting
    /// templates (Standard); only a not-yet-generated meeting follows the global default.
    fn current_template_id(&self) -> String {
        if !self.p.meeting.template_id.is_empty() {
            return self.p.meeting.template_id.clone();
        }
        if self.has_summary() { SummaryTemplates::STANDARD_ID.to_string() } else { self.p.default_template_id.clone() }
    }

    fn has_summary(&self) -> bool {
        self.p.summary.as_ref().is_some_and(|s| !s.markdown.is_empty())
    }

    fn current_template_name(&self) -> String {
        let id = self.current_template_id();
        self.p
            .templates
            .iter()
            .find(|t| t.id == id)
            .or_else(|| self.p.templates.first())
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "Standard".into())
    }

    fn edited(&self) -> bool {
        let e = &self.p.editor;
        self.p.summary.as_ref().is_some_and(|s| s.edited_at.is_some())
            || (e.ever_edited() && e.meeting_id().as_deref() == Some(self.p.meeting.id.as_str()))
    }

    /// Picking a template persists it, then regenerates: silently for AI output, with
    /// confirmation over hand-edited markdown.
    fn change_template(&self, id: &str) {
        if id == self.current_template_id() {
            return;
        }
        (self.p.on_template_change)(id.to_string());
        if !self.has_summary() {
            return;
        }
        if self.edited() {
            self.s.confirm_regenerate.set(true);
        } else {
            (self.p.on_regenerate)();
        }
    }

    fn regenerate_tapped(&self) {
        let non_empty = self.p.summary.as_ref().is_some_and(|s| !s.markdown.is_empty());
        if self.edited() && non_empty {
            self.s.confirm_regenerate.set(true);
        } else {
            (self.p.on_regenerate)();
        }
    }

    fn editor_visible(&self) -> bool {
        self.s.editor_ready.get() && self.p.editor.settled_id().as_deref() == Some(self.p.meeting.id.as_str())
    }

    fn start_editing_title(&self) {
        self.s.title_draft.set(self.p.meeting.title.clone());
        self.s.editing_title.set(true);
        self.s.title_focused.set(true);
    }

    fn commit_title(&self) {
        if !self.s.editing_title.get() {
            return;
        }
        self.s.editing_title.set(false);
        let trimmed = self.s.title_draft.get().trim().to_string();
        if !trimmed.is_empty() && trimmed != self.p.meeting.title {
            (self.p.on_rename)(trimmed);
        }
    }

    fn meta_line(&self) -> String {
        let lang = self.p.language;
        let mut parts = vec![format::date(self.p.meeting.created_at, "d MMMM yyyy", lang.bcp47())];
        if let Some(d) = self.p.meeting.duration_seconds
            && d > 0.0
        {
            parts.push(format::duration(d, lang.raw_value()));
        }
        if let Some(n) = self.p.meeting.participant_count {
            parts.push(format!("{n} {}", self.t("meeting.participants")));
        }
        parts.join(" · ")
    }

    fn copy_to_pasteboard(&self) {
        let text = self.p.segments.iter().map(|s| format!("[{}] {}", s.timecode(), s.text)).collect::<Vec<_>>().join("\n");
        pasteboard::set_string(&text);
    }

    /// The live editor draft when it is bound to THIS meeting; the stored markdown otherwise.
    fn current_markdown(&self) -> String {
        let e = &self.p.editor;
        let text = e.text();
        if e.meeting_id().as_deref() == Some(self.p.meeting.id.as_str()) && !text.is_empty() {
            text
        } else {
            self.p.summary.as_ref().map(|s| s.markdown.clone()).unwrap_or_default()
        }
    }

    fn write_export(&self, md: &str) -> Option<std::path::PathBuf> {
        self.p.editor.flush_now();
        SummaryExport::write(
            md,
            &self.p.meeting.title,
            self.p.meeting.created_at,
            &self.t("meeting.exportType"),
            &self.p.export_folder_path,
        )
    }

    fn open_in_sage(&self, md: &str) {
        let Some(url) = self.write_export(md) else { return };
        sage::open(&url, Some(&self.p.export_folder_path));
    }

    fn open_in_obsidian(&self, md: &str) {
        let Some(url) = self.write_export(md) else { return };
        let path = url.to_string_lossy();
        if let Some(u) = workspace::url_with_query("obsidian", "open", &[("path", &path)])
            && workspace::open_url(&u)
        {
            return;
        }
        workspace::open_file(&url);
    }
}

/// Only genuinely external links leave the app; everything else is inert.
pub fn open_external_link(href: &str) {
    if is_external_link(href) {
        workspace::open_url(href);
    }
}

fn is_external_link(href: &str) -> bool {
    let Some((scheme, _)) = href.split_once(':') else { return false };
    let valid = scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    valid && ["http", "https", "mailto"].contains(&scheme.to_ascii_lowercase().as_str())
}

pub fn meeting_details_view(props: MeetingDetailsProps) -> View {
    let props = Rc::new(props);
    stateful(move |scope| {
        let s = ViewState {
            editing_title: scope.state(|| false),
            title_draft: scope.state(String::new),
            title_focused: scope.state(|| false),
            split_fraction: scope.state(|| 1.15 / 2.15),
            confirm_regenerate: scope.state(|| false),
            editor_ready: scope.state(|| false),
            template_open: scope.state(|| false),
        };
        body(Ctx { p: props.clone(), s })
    })
}

fn body(c: Ctx) -> View {
    let split_ctx = c.clone();
    let split = GeometryReader::new(move |geo: &GeometryProxy| {
        let c = split_ctx.clone();
        let w = geo.size().width;
        let raw = w * c.s.split_fraction.get();
        let left_w = raw.max(MIN_PANE).min(MIN_PANE.max(w - MIN_PANE));
        HStack::new(views![
            transcript_pane(&c).width(left_w),
            divider(&c, w),
            summary_pane(&c).max_width_infinity(),
        ])
        .spacing(0.0)
        .coordinate_space("split")
    });
    let dialog = c.s.confirm_regenerate.get().then(|| {
        let (c1, c2) = (c.clone(), c.clone());
        ember_dialog(
            DialogTone::Info,
            &c.t("dialog.regenEdited.title"),
            &c.t("dialog.regenEdited.msg"),
            &c.t("meeting.regenerate"),
            &c.t("common.cancel"),
            move || {
                c1.s.confirm_regenerate.set(false);
                (c1.p.on_regenerate)();
            },
            move || c2.s.confirm_regenerate.set(false),
        )
        .transition(Transition::opacity().combined(Transition::scale(0.97)))
    });
    ZStack::new(views![VStack::new(views![header(&c), split]).spacing(0.0), dialog])
        .into_view()
        .max_width_infinity()
        .max_height_infinity()
        .background(EmberColor::BG)
}

fn header(c: &Ctx) -> View {
    let title: View = if c.s.editing_title.get() {
        let (c1, c2) = (c.clone(), c.clone());
        TextField::new("", c.s.title_draft.binding())
            .font(EmberType::semibold(23.0))
            .tracking(-0.46)
            .foreground(EmberColor::TEXT)
            .focused(c.s.title_focused.binding())
            .on_submit(move || c1.commit_title())
            .on_change(c.s.title_focused.get(), move || {
                if !c2.s.title_focused.get() {
                    c2.commit_title();
                }
            })
    } else {
        let c1 = c.clone();
        Text::new(c.p.meeting.title.clone())
            .font(EmberType::semibold(23.0))
            .tracking(-0.46)
            .foreground(EmberColor::TEXT)
            .on_tap_count(2, move || c1.start_editing_title())
            .help(&c.t("meeting.renameHint"))
    };
    let (copy, regen) = (c.clone(), c.clone());
    HStack::new(views![
        VStack::new(views![title, Text::new(c.meta_line()).font(EmberType::mono(12.0)).foreground(EmberColor::TEXT3)])
            .alignment(HAlign::Leading)
            .spacing(6.0),
        Spacer::new(),
        HStack::new(views![
            EmberButton::new(c.t("meeting.copy"), move || copy.copy_to_pasteboard())
                .kind(EmberButtonKind::Secondary)
                .height(34.0),
            EmberButton::new(c.t("meeting.regenerate"), move || regen.regenerate_tapped())
                .kind(EmberButtonKind::Primary)
                .height(34.0),
        ])
        .spacing(8.0),
    ])
    .alignment(VAlign::Top)
    .spacing(20.0)
    .padding_edges(Edges::HORIZONTAL, 30.0)
    .padding_edges(Edges::TOP, 16.0)
    .padding_edges(Edges::BOTTOM, 18.0)
    .overlay_aligned(Rectangle::new().fill(EmberColor::BORDER).height(1.0), Alignment::BOTTOM)
}

fn divider(c: &Ctx, total_width: f64) -> View {
    let fraction = c.s.split_fraction.clone();
    Rectangle::new().fill(EmberColor::BORDER).width(1.0).overlay(
        Color::CLEAR
            .width(11.0)
            .content_shape(Rectangle::new())
            .on_hover(|inside| if inside { Cursor::ResizeLeftRight.push() } else { Cursor::pop() })
            .gesture(DragGesture::new().coordinate_space(CoordinateSpace::Named("split".into())).on_changed(move |v| {
                if total_width <= 2.0 * MIN_PANE {
                    return;
                }
                let f = v.location.x / total_width;
                fraction.set(f.max(MIN_PANE / total_width).min(1.0 - MIN_PANE / total_width));
            })),
    )
}

fn pane_label(text: String) -> View {
    Text::new(text)
        .font(EmberType::mono(10.5))
        .tracking(1.26)
        .text_case(Some(TextCase::Uppercase))
        .foreground(EmberColor::TEXT3)
        .padding_edges(Edges::BOTTOM, 18.0)
}

fn transcript_pane(c: &Ctx) -> View {
    let rows: View = if c.p.segments.is_empty() {
        Text::new(c.t("meeting.processing")).font(EmberType::regular(13.5)).foreground(EmberColor::TEXT3).into_view()
    } else {
        let (me, them) = (c.t("speaker.me.short"), c.t("speaker.them.short"));
        // Lazy rows: only the segments near the visible part of the transcript are built.
        ForEach::lazy(
            c.p.segments.clone(),
            |seg: &TranscriptSegment| seg.id.clone(),
            move |seg: &TranscriptSegment| {
                let tag: View = match SpeakerLabel::tag(seg.source, &me, &them) {
                    Some(lbl) => Text::new(lbl).font(EmberType::mono(11.0)).foreground(EmberColor::accent_text()).fixed_size().into_view(),
                    None => Color::CLEAR.into_view(),
                };
                HStack::new(views![
                    Text::new(seg.timecode())
                        .font(EmberType::mono(12.0))
                        .foreground(EmberColor::TEXT3)
                        .padding_edges(Edges::TOP, 2.0),
                    Group::new(views![tag])
                        .frame(FrameSpec::new().width(27.0).alignment(Alignment::LEADING))
                        .padding_edges(Edges::TOP, 2.0),
                    Text::new(seg.text.clone()).font(EmberType::regular(14.5)).line_spacing(8.0).foreground(EmberColor::TEXT),
                    Spacer::min_length(0.0),
                ])
                .alignment(VAlign::Top)
                .spacing(6.0)
                .padding_edges(Edges::BOTTOM, 18.0)
            },
        )
        .into_view()
    };
    VStack::new(views![
        pane_label(c.t("meeting.transcript")).padding_edges(Edges::HORIZONTAL, 30.0).padding_edges(Edges::TOP, 24.0),
        ScrollView::vertical(
            LazyVStack::new(views![rows])
                .alignment(HAlign::Leading)
                .spacing(0.0)
                .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
                .padding_edges(Edges::HORIZONTAL, 30.0)
                .padding_edges(Edges::BOTTOM, 24.0),
        )
        .shows_indicators(false),
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)
    .into_view()
}

/// `Spinner` — 3/4 ring, linear 0.8 s rotation forever.
pub fn spinner() -> View {
    stateful(|scope| {
        let spin = scope.state(|| false);
        let s = spin.clone();
        Circle::new()
            .trim(0.0, 0.75)
            .stroke(EmberColor::accent(), StrokeStyle { line_cap: LineCap::Round, ..StrokeStyle::width(2.5) })
            .frame(FrameSpec::fixed(22.0, 22.0))
            .rotation_effect(Angle::degrees(if spin.get() { 360.0 } else { 0.0 }))
            .animation(Animation::linear(0.8).repeat_forever(false), spin.get())
            .on_appear(move || s.set(true))
    })
}

/// Staged processing indicator: spinner + "step N of M" + current stage, cross-fading upward.
fn processing_state(c: &Ctx) -> View {
    let content: View = match c.p.progress {
        Some(progress) => {
            let step_line = (progress.total > 1).then(|| {
                let key = if progress.stage == ProcessingStage::Queued { "processing.queuePosition" } else { "processing.step" };
                let (n, t) = (progress.step.to_string(), progress.total.to_string());
                Text::new(interpolate(c.t(key), &[("n", &n), ("t", &t)]))
                    .font(EmberType::mono(10.5))
                    .tracking(1.2)
                    .foreground(EmberColor::TEXT3)
                    .text_case(Some(TextCase::Uppercase))
            });
            let block = VStack::new(views![
                step_line,
                Text::new(c.t(&progress.stage.title_key())).font(EmberType::medium(13.5)).foreground(EmberColor::TEXT2),
            ])
            .spacing(9.0)
            .id(progress.step)
            .transition(Transition::asymmetric(
                Transition::move_edge(Edge::Bottom).combined(Transition::opacity()),
                Transition::move_edge(Edge::Top).combined(Transition::opacity()),
            ));
            let dots = (progress.total > 1)
                .then(|| onboarding_dots((progress.step - 1).max(0) as usize, progress.total.max(0) as usize, None));
            Group::new(views![block, dots]).into_view()
        }
        None => Text::new(c.t("meeting.generating")).font(EmberType::regular(13.5)).foreground(EmberColor::TEXT2).into_view(),
    };
    VStack::new(views![spinner(), content])
        .spacing(18.0)
        .animation(Animation::spring(0.45, 0.85), c.p.progress.map(|p| p.step).unwrap_or(0))
}

fn template_chip(c: &Ctx) -> View {
    let open = c.s.template_open.clone();
    let pc = c.clone();
    Button::new(
        move || open.set(!open.get()),
        HStack::new(views![
            EmberIcon::with(Glyph::File, 12.0, 1.7, EmberColor::TEXT3),
            Text::new(c.current_template_name()).font(EmberType::medium(12.0)).foreground(EmberColor::TEXT2).line_limit(Some(1)),
            EmberIcon::with(Glyph::ChevronRight, 11.0, 2.0, EmberColor::TEXT3).into_view().rotation_effect(Angle::degrees(90.0)),
        ])
        .spacing(5.0)
        .padding_edges(Edges::HORIZONTAL, 10.0)
        .height(26.0)
        .overlay(RoundedRectangle::new(8.0).stroke_border(EmberColor::BORDER, 1.0))
        .content_shape(Rectangle::new()),
    )
    .button_style(ButtonStyle::Plain)
    .hover_cursor()
    .popover(c.s.template_open.binding(), Edge::Bottom, move || template_list(&pc))
}

fn template_list(c: &Ctx) -> View {
    let current = c.current_template_id();
    let rows = c.p.templates.iter().map(|t| {
        let (rc, id) = (c.clone(), t.id.clone());
        let desc = (!t.description.is_empty()).then(|| {
            Text::new(t.description.clone()).font(EmberType::regular(11.5)).foreground(EmberColor::TEXT3).line_limit(Some(2))
        });
        let check = (t.id == current)
            .then(|| EmberIcon::with(Glyph::Check, 13.0, 2.0, EmberColor::accent()).into_view().padding_edges(Edges::TOP, 2.0));
        Button::new(
            move || {
                rc.change_template(&id);
                rc.s.template_open.set(false);
            },
            HStack::new(views![
                VStack::new(views![
                    Text::new(t.name.clone()).font(EmberType::medium(13.0)).foreground(EmberColor::TEXT).line_limit(Some(1)),
                    desc,
                ])
                .alignment(HAlign::Leading)
                .spacing(2.0),
                Spacer::min_length(8.0),
                check,
            ])
            .alignment(VAlign::Top)
            .spacing(8.0)
            .padding_edges(Edges::HORIZONTAL, 10.0)
            .padding_edges(Edges::VERTICAL, 7.0)
            .max_width_infinity()
            .content_shape(Rectangle::new()),
        )
        .button_style(ButtonStyle::Plain)
        .hover_cursor()
    });
    ScrollView::vertical(VStack::new(rows.collect()).alignment(HAlign::Leading).spacing(0.0).padding(6.0))
        .into_view()
        .width(300.0)
        .frame(FrameSpec::new().max_height(340.0))
}

fn summary_label(c: &Ctx) -> View {
    HStack::new(views![
        EmberIcon::with(Glyph::Sparkle, 13.0, 1.7, EmberColor::accent_text()).into_view().soft_pulse(),
        Text::new(c.t("meeting.summary"))
            .font(EmberType::mono(10.5))
            .tracking(1.26)
            .text_case(Some(TextCase::Uppercase))
            .foreground(EmberColor::TEXT3),
        Spacer::min_length(12.0),
        template_chip(c),
    ])
    .spacing(7.0)
    .into_view()
}

fn summary_pane(c: &Ctx) -> View {
    if c.p.is_processing {
        return processing_state(c).max_width_infinity().max_height_infinity();
    }
    if c.has_summary() {
        return ready_pane(c);
    }
    let regen = c.p.on_regenerate.clone();
    VStack::new(views![
        EmberIcon::with(Glyph::Sparkle, 26.0, 1.7, EmberColor::accent_text())
            .into_view()
            .frame(FrameSpec::fixed(54.0, 54.0))
            .background(EmberColor::SURFACE)
            .clip_shape(RoundedRectangle::new(16.0)),
        Text::new(c.t("meeting.noSummary")).font(EmberType::semibold(17.0)).foreground(EmberColor::TEXT),
        Text::new(c.t("meeting.noSummaryDesc"))
            .font(EmberType::regular(13.5))
            .line_spacing(3.0)
            .foreground(EmberColor::TEXT2)
            .multiline_text_alignment(TextAlignment::Center)
            .frame(FrameSpec::new().max_width(300.0)),
        EmberButton::new(c.t("meeting.generate"), move || regen())
            .kind(EmberButtonKind::Primary)
            .height(46.0)
            .into_view()
            .frame(FrameSpec::new().max_width(320.0))
            .padding_edges(Edges::TOP, 2.0),
        template_chip(c).padding_edges(Edges::TOP, 2.0),
    ])
    .spacing(14.0)
    .into_view()
    .max_width_infinity()
    .max_height_infinity()
    .padding(40.0)
}

fn ready_pane(c: &Ctx) -> View {
    let visible = c.editor_visible();
    let editor = c.p.editor.clone();
    let ready = c.s.editor_ready.clone();
    let web = env_reader(move |env: &Env| {
        let ready = ready.clone();
        summary_web_editor(
            editor.clone(),
            EditorParent {
                theme_json: theme_json(env.color_scheme() == ColorScheme::Dark),
                on_open_link: Rc::new(open_external_link),
                on_ready: Rc::new(move || ready.set(true)),
            },
        )
    })
    .opacity(if visible { 1.0 } else { 0.0 });
    let skeleton = (!visible).then(|| summary_skeleton().padding_edges(Edges::HORIZONTAL, 16.0));
    let tc = c.clone();
    // Swift `.task(id: meeting.id)` on the editor area: the settle timer belongs to this scope,
    // so it is cancelled (dropped) together with the area (processing state, meeting switch).
    let editor_area = stateful(move |scope| {
        let settle: Rc<RefCell<Option<Timer>>> = scope.retained(|| RefCell::new(None));
        let c = tc.clone();
        ZStack::new(views![web.clone(), skeleton.clone()]).padding_edges(Edges::HORIZONTAL, 14.0).task(
            c.p.meeting.id.clone(),
            move || {
                c.s.editor_ready.set(c.p.editor.controller().is_ready());
                let id = c.p.meeting.id.clone();
                // Hold the shimmer for a fixed settle window on EVERY open — a warm webview still
                // repaints the fresh document (~0.5 s of black + layout jumps).
                if c.p.editor.settled_id().as_deref() == Some(id.as_str()) {
                    return;
                }
                let editor = c.p.editor.clone();
                *settle.borrow_mut() = Some(Timer::once(0.55, move || editor.set_settled_id(Some(id.clone()))));
            },
        )
    })
    .id(c.p.meeting.id.clone());
    let md_ctx = c.clone();
    let open_button: View = if c.p.sage_installed {
        sage_glow_button(&c.t("meeting.openSage"), move || md_ctx.open_in_sage(&md_ctx.current_markdown())).layout_priority(1.0)
    } else {
        Button::new(
            move || md_ctx.open_in_obsidian(&md_ctx.current_markdown()),
            Text::new(c.t("meeting.openObsidian"))
                .font(EmberType::medium(12.5))
                .foreground(EmberColor::accent_text())
                .content_shape(Rectangle::new()),
        )
        .button_style(press_style(None))
        .hover_cursor()
    };
    VStack::new(views![
        summary_label(c)
            .padding_edges(Edges::HORIZONTAL, 30.0)
            .padding_edges(Edges::TOP, 24.0)
            .padding_edges(Edges::BOTTOM, 18.0),
        editor_area,
        Rectangle::new().fill(EmberColor::BORDER).height(1.0),
        HStack::new(views![
            Text::new(c.t("meeting.savedMd")).font(EmberType::regular(12.0)).foreground(EmberColor::TEXT3).line_limit(Some(1)),
            Spacer::new(),
            open_button,
        ])
        .spacing(14.0)
        .padding_edges(Edges::HORIZONTAL, 30.0)
        .padding_edges(Edges::VERTICAL, 16.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(0.0)
    .into_view()
}

#[cfg(test)]
mod tests {
    use super::is_external_link;

    #[test]
    fn link_filter_matches_swift() {
        assert!(is_external_link("https://example.com"));
        assert!(is_external_link("HTTP://x"));
        assert!(is_external_link("mailto:a@b.c"));
        assert!(!is_external_link("file:///etc/passwd"));
        assert!(!is_external_link("obsidian://open"));
        assert!(!is_external_link("#heading"));
        assert!(!is_external_link("javascript:alert(1)"));
    }
}
