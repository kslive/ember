//! `Sidebar` (`App/Sources/Sidebar.swift`): logo, search (⌘F / Esc), Home/Settings nav, recording
//! badge, meetings grouped by date with rename/delete context menu, empty states.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::SystemTime;

use ember_core::{AppLanguage, LocaleManager, Meeting, MeetingSearch, swift_str};
use ember_design::prelude::*;
use ember_platform::format::{self, DateGroup};
use ember_ui::prelude::*;

use crate::model::AppRoute;

/// Sidebar inputs (Swift init parameters).
#[derive(Clone)]
pub struct SidebarProps {
    pub route: Binding<AppRoute>,
    pub selected_meeting_id: Binding<Option<String>>,
    pub meetings: Vec<Meeting>,
    pub width: f64,
    pub is_recording: bool,
    pub recording_elapsed: f64,
    pub on_tap_recording: Rc<dyn Fn()>,
    pub on_rename: Rc<dyn Fn(Meeting)>,
    pub on_delete: Rc<dyn Fn(Meeting)>,
    /// Initial search query (visual-diff fixtures; the app passes "").
    pub initial_query: String,
}

pub fn sidebar(locale: &State<LocaleManager>, props: &SidebarProps) -> View {
    let locale = locale.clone();
    let props = props.clone();
    stateful(move |scope| {
        let init = props.initial_query.clone();
        let query = scope.state(move || init);
        let focused = scope.state(|| false);
        let route = props.route.get();
        let mut items: Vec<View> = vec![logo(), search_field(&locale, &query, &focused), nav(&locale, &props.route)];
        if props.is_recording && route != AppRoute::Home {
            items.push(recording_indicator(&locale, &props));
        }
        items.push(
            ScrollView::vertical(meetings_section(&locale, &props, &query.get()).padding_edges(Edges::BOTTOM, 8.0))
                .shows_indicators(false)
                .frame(FrameSpec::new().max_width(f64::INFINITY).max_height(f64::INFINITY).alignment(Alignment::TOP)),
        );
        let f = focused.clone();
        let focus_shortcut = Button::new(move || f.set(true), Text::new(""))
            .keyboard_shortcut(KeyEquivalent::Char('f'), Modifiers::COMMAND)
            .opacity(0.0)
            .frame(FrameSpec::fixed(0.0, 0.0))
            .accessibility_hidden(true);
        VStack::new(items)
            .alignment(HAlign::Leading)
            .spacing(18.0)
            .padding_edges(Edges::HORIZONTAL, 16.0)
            .padding_edges(Edges::TOP, 44.0)
            .padding_edges(Edges::BOTTOM, 16.0)
            .width(props.width)
            .frame(FrameSpec::new().max_height(f64::INFINITY).alignment(Alignment::TOP))
            .background(EmberColor::BG)
            .background(focus_shortcut)
    })
}

fn logo() -> View {
    HStack::new(views![
        Circle::new()
            .fill(EmberColor::accent())
            .frame(FrameSpec::fixed(9.0, 9.0))
            .halo_pulse(EmberColor::accent(), 2.6)
            .shadow(EmberColor::accent().opacity(0.7), 5.0, 0.0, 0.0),
        Text::new("ember").font(EmberType::medium(17.0)).tracking(-0.17).foreground(EmberColor::TEXT),
    ])
    .spacing(9.0)
    .padding_edges(Edges::HORIZONTAL, 8.0)
}

fn search_field(locale: &State<LocaleManager>, query: &State<String>, focused: &State<bool>) -> View {
    let (q_esc, f_esc) = (query.clone(), focused.clone());
    let clear = (!query.get().is_empty()).then(|| {
        let q = query.clone();
        Button::new(
            move || q.set(String::new()),
            EmberIcon::with(Glyph::Close, 13.0, 2.0, EmberColor::TEXT3).into_view().content_shape(Rectangle::new()),
        )
        .button_style(ButtonStyle::Plain)
        .hover_cursor()
    });
    HStack::new(views![
        EmberIcon::with(Glyph::Search, 15.0, 2.0, EmberColor::TEXT3),
        TextField::new(&locale.with(|l| l.t("sidebar.search")), query.binding())
            .font(EmberType::regular(13.5))
            .foreground(EmberColor::TEXT)
            .focused(focused.binding())
            .on_key_press(Key::Escape, move || {
                q_esc.set(String::new());
                f_esc.set(false);
                KeyPressResult::Handled
            }),
        clear,
    ])
    .spacing(10.0)
    .padding_edges(Edges::HORIZONTAL, 12.0)
    .height(40.0)
    .background(EmberColor::SURFACE)
    .clip_shape(RoundedRectangle::new(11.0))
}

fn recording_indicator(locale: &State<LocaleManager>, props: &SidebarProps) -> View {
    let on_tap = props.on_tap_recording.clone();
    Button::new(
        move || on_tap(),
        recording_badge(&locale.with(|l| l.t("recording.status")), &format::timecode(props.recording_elapsed))
            .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
            .content_shape(Rectangle::new()),
    )
    .button_style(ButtonStyle::Plain)
    .hover_cursor()
    .padding_edges(Edges::HORIZONTAL, 4.0)
}

fn nav(locale: &State<LocaleManager>, route: &Binding<AppRoute>) -> View {
    VStack::new(views![
        nav_item(route, AppRoute::Home, Glyph::Home, &locale.with(|l| l.t("nav.home"))),
        nav_item(route, AppRoute::Settings, Glyph::Settings, &locale.with(|l| l.t("nav.settings"))),
    ])
    .spacing(3.0)
    .into_view()
}

fn nav_item(route: &Binding<AppRoute>, target: AppRoute, glyph: Glyph, title: &str) -> View {
    let active = route.get() == target;
    let fg = if active { EmberColor::accent_text() } else { EmberColor::TEXT2 };
    let r = route.clone();
    Button::new(
        move || r.set(target),
        HStack::new(views![
            EmberIcon::with(glyph, 17.0, 1.8, fg),
            Text::new(title).font(if active { EmberType::medium(14.0) } else { EmberType::regular(14.0) }).foreground(fg),
            Spacer::min_length(0.0),
        ])
        .spacing(11.0)
        .padding_edges(Edges::HORIZONTAL, 12.0)
        .height(38.0)
        .background(if active { EmberColor::accent_weak() } else { Color::CLEAR })
        .clip_shape(RoundedRectangle::new(10.0))
        .content_shape(Rectangle::new()),
    )
    .button_style(ButtonStyle::Plain)
    .ember_hover(10.0, 0.06)
}

/// A date group of the meetings list.
pub struct Group {
    pub label: String,
    pub count: usize,
    pub items: Vec<Meeting>,
}

/// `groups`: filter → sort by `createdAt` desc → group by `DateGroup` preserving order.
pub fn groups(meetings: &[Meeting], query: &str, language: AppLanguage) -> Vec<Group> {
    let mut sorted = MeetingSearch::filter(meetings, query, language);
    // Swift `sorted(by: >)` is not stable; ties keep store order in practice.
    sorted.sort_by_key(|m| std::cmp::Reverse(m.created_at));
    let mut order: Vec<(DateGroup, Vec<Meeting>)> = Vec::new();
    for m in sorted {
        let g = DateGroup::of(m.created_at);
        match order.iter_mut().find(|(k, _)| *k == g) {
            Some((_, v)) => v.push(m),
            None => order.push((g, vec![m])),
        }
    }
    order
        .into_iter()
        .map(|(g, items)| Group { label: group_label(g, language), count: items.len(), items })
        .collect()
}

/// [`groups`] memo for the sidebar, which re-renders on every app state change: classifying each
/// meeting through `NSCalendar` (`isDateInToday`/`isDateInYesterday`/`startOfDay`) cost ~1.5 ms
/// per render with 160 meetings. Valid while meetings, query and language are unchanged, and until
/// the next local midnight (Today/Yesterday labels and the current year move then).
fn cached_groups(meetings: &[Meeting], query: &str, language: AppLanguage) -> Rc<Vec<Group>> {
    struct Memo {
        meetings: Vec<Meeting>,
        query: String,
        language: AppLanguage,
        until: SystemTime,
        groups: Rc<Vec<Group>>,
    }
    thread_local! {
        static MEMO: RefCell<Option<Memo>> = const { RefCell::new(None) };
    }
    let now = SystemTime::now();
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(m) = memo.as_ref()
            && now < m.until
            && m.language == language
            && m.query == query
            && m.meetings == meetings
        {
            return m.groups.clone();
        }
        let groups = Rc::new(groups(meetings, query, language));
        *memo = Some(Memo { meetings: meetings.to_vec(), query: query.to_string(), language, until: format::start_of_next_day(now), groups: groups.clone() });
        groups
    })
}

fn group_label(g: DateGroup, language: AppLanguage) -> String {
    match g {
        DateGroup::Today => ember_core::LocalizedStrings::lookup(language, "sidebar.today"),
        DateGroup::Yesterday => ember_core::LocalizedStrings::lookup(language, "sidebar.yesterday"),
        DateGroup::Day(d) => {
            let year = |t: SystemTime| format::date_current_locale(t, "yyyy");
            let same_year = year(d) == year(SystemTime::now());
            let fmt = if same_year { "d MMM" } else { "d MMM yyyy" };
            format::date(d, fmt, language.bcp47())
        }
    }
}

fn section_header(text: &str) -> View {
    Text::new(text).font(EmberType::mono(10.5)).tracking(1.05).text_case(Some(TextCase::Uppercase))
}

fn meetings_section(locale: &State<LocaleManager>, props: &SidebarProps, query: &str) -> View {
    let language = locale.with(|l| l.language);
    let t = |k: &str| locale.with(|l| l.t(k));
    let groups = cached_groups(&props.meetings, query, language);
    if groups.is_empty() {
        let searching = !swift_str::trim_ws(query).is_empty();
        let lines: Vec<View> = if searching {
            views![Text::new(t("sidebar.noResults"))]
        } else {
            views![Text::new(t("sidebar.empty1")), Text::new(t("sidebar.empty2"))]
        };
        let dash = StrokeStyle { dash: vec![4.0], ..StrokeStyle::width(1.0) };
        return VStack::new(views![
            section_header(&t("sidebar.meetings")).foreground(EmberColor::TEXT3),
            VStack::new(lines)
                .spacing(2.0)
                .font(EmberType::regular(13.0))
                .foreground(EmberColor::TEXT3)
                .max_width_infinity()
                .multiline_text_alignment(TextAlignment::Center)
                .padding_edges(Edges::VERTICAL, 22.0)
                .padding_edges(Edges::HORIZONTAL, 16.0)
                .overlay(RoundedRectangle::new(11.0).stroke_border_style(EmberColor::BORDER_STRONG, dash)),
        ])
        .alignment(HAlign::Leading)
        .spacing(14.0)
        .padding_edges(Edges::HORIZONTAL, 12.0);
    }
    let mut rows: Vec<View> = Vec::new();
    for g in groups.iter() {
        rows.push(
            HStack::new(views![
                section_header(&g.label),
                Spacer::new(),
                Text::new(g.count.to_string()).font(EmberType::mono(10.5)),
            ])
            .foreground(EmberColor::TEXT3)
            .padding_edges(Edges::HORIZONTAL, 12.0)
            .padding_edges(Edges::TOP, 12.0)
            .padding_edges(Edges::BOTTOM, 6.0)
            .id(("group", g.label.as_str())),
        );
        for m in &g.items {
            rows.push(meeting_row(locale, props, m).id(m.id.as_str()));
        }
    }
    LazyVStack::new(rows).alignment(HAlign::Leading).spacing(1.0).into_view()
}

fn meeting_row(locale: &State<LocaleManager>, props: &SidebarProps, m: &Meeting) -> View {
    let language = locale.with(|l| l.language);
    let sel = props.selected_meeting_id.get().as_deref() == Some(m.id.as_str()) && props.route.get() == AppRoute::Meetings;
    let duration = m.duration_seconds.filter(|d| *d > 0.0).map(|d| {
        Text::new(format::duration(d, language.raw_value())).font(EmberType::mono(11.0)).foreground(EmberColor::TEXT3)
    });
    let (sel_b, route_b, id) = (props.selected_meeting_id.clone(), props.route.clone(), m.id.clone());
    let (rename_l, delete_l) = locale.with(|l| (l.t("ctx.rename"), l.t("ctx.delete")));
    let (on_rename, on_delete, mm) = (props.on_rename.clone(), props.on_delete.clone(), m.clone());
    Button::new(
        move || {
            sel_b.set(Some(id.clone()));
            route_b.set(AppRoute::Meetings);
        },
        VStack::new(views![
            Text::new(format!("{} — {}", format::clock(m.created_at, language.bcp47()), m.title))
                .font(if sel { EmberType::medium(13.5) } else { EmberType::regular(13.5) })
                .foreground(if sel { EmberColor::accent_text() } else { EmberColor::TEXT })
                .line_limit(Some(1)),
            duration,
        ])
        .alignment(HAlign::Leading)
        .spacing(3.0)
        .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
        .padding_edges(Edges::HORIZONTAL, 12.0)
        .padding_edges(Edges::VERTICAL, 9.0)
        .background(if sel { EmberColor::accent_weak() } else { Color::CLEAR })
        .clip_shape(RoundedRectangle::new(9.0))
        .content_shape(Rectangle::new()),
    )
    .button_style(ButtonStyle::Plain)
    .ember_hover(9.0, 0.06)
    .context_menu(move || {
        let (r, d, a, b) = (on_rename.clone(), on_delete.clone(), mm.clone(), mm.clone());
        vec![MenuItem::action(&rename_l, move || r(a.clone())), MenuItem::destructive(&delete_l, move || d(b.clone()))]
    })
}
