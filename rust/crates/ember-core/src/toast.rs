//! `Toast/ToastInfo.swift`.

/// Tone of a toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToastTone {
    Info,
    Good,
    Warn,
    Error,
}

/// A transient in-app toast message. Equality is by `id` only (a fresh UUID per toast).
#[derive(Clone, Debug)]
pub struct ToastInfo {
    pub id: uuid::Uuid,
    pub text: String,
    pub tone: ToastTone,
}

impl ToastInfo {
    pub fn new(text: impl Into<String>, tone: ToastTone) -> ToastInfo {
        ToastInfo { id: uuid::Uuid::new_v4(), text: text.into(), tone }
    }

    /// `ToastInfo(text)` (tone `.info`).
    pub fn info(text: impl Into<String>) -> ToastInfo {
        Self::new(text, ToastTone::Info)
    }
}

impl PartialEq for ToastInfo {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ToastInfo {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equality_is_identity() {
        let a = ToastInfo::info("x");
        assert_eq!(a, a.clone());
        assert_ne!(a, ToastInfo::info("x"));
        assert_eq!(a.tone, ToastTone::Info);
    }
}
