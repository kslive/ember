//! Snapshot of a native TextField (engine check).
use ember_ui::prelude::*;
fn main() {
    register_ember_fonts().unwrap();
    let s = State::new("zzz текст".to_string());
    let v = VStack::new(views![
        ember_ui::appkit::TextField::new("Поиск", s.binding()).font(Font::custom("Geist-Regular", 13.5)).foreground(Color::WHITE),
        ember_ui::appkit::TextField::new("Поиск по встречам", State::new(String::new()).binding()).font(Font::custom("Geist-Regular", 13.5)),
    ]).frame(FrameSpec::fixed(240.0, 80.0)).background(Color::hex("#161618"));
    let img = ember_ui::snapshot::snapshot(v, &ember_ui::snapshot::SnapshotOptions { proposal: None, scale: 2.0, color_scheme: ColorScheme::Dark, time: None }).unwrap();
    img.write_png(std::path::Path::new("/Users/kslff/ember-rs-lab/UIEngine/out/field.png")).unwrap();
}
