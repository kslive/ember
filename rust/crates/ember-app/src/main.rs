//! Ember (Rust port of Ember 1.7.1). Entry point.

mod app;
#[cfg(not(feature = "prod"))]
mod dev;

fn main() {
    app::run()
}
