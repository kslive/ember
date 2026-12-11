//! `@Published` storage = ember-ui's `State<T>` (`Rc<RefCell<T>>`; `set`/`update` invalidate
//! every UI host, a no-op flag when no host exists — headless runs).

pub use ember_ui::state::{Binding, State, invalidate};
