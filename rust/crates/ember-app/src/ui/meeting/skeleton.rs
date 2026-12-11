//! `SummarySkeleton.swift` — animated shimmer skeleton shaped like a summary (title, callout,
//! sections, text lines); covers the web editor's cold start and the 550 ms settle window.

use ember_design::prelude::*;
use ember_ui::prelude::*;

pub fn summary_skeleton() -> View {
    shapes().foreground(EmberColor::SURFACE).shimmer_sweep()
}

fn shapes() -> View {
    VStack::new(views![
        bar(0.52, 19.0),
        RoundedRectangle::new(11.0).into_view().height(86.0).padding_edges(Edges::TOP, 6.0),
        bar(0.34, 14.0).padding_edges(Edges::TOP, 12.0),
        bar(1.0, 10.0),
        bar(0.93, 10.0),
        bar(0.97, 10.0),
        bar(0.58, 10.0),
        bar(0.28, 14.0).padding_edges(Edges::TOP, 12.0),
        bar(0.88, 10.0),
        bar(0.72, 10.0),
        Spacer::min_length(0.0),
    ])
    .alignment(HAlign::Leading)
    .spacing(13.0)
    .into_view()
}

fn bar(width: f64, height: f64) -> View {
    GeometryReader::new(move |geo: &GeometryProxy| {
        RoundedRectangle::new(height / 2.0).into_view().frame(FrameSpec::fixed(geo.size().width * width, height))
    })
    .height(height)
}
