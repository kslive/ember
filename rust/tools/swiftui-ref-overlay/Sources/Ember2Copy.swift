// Ember 2.0 deliberate copy change (CloudLLM): the degraded overlay note no longer names DeepSeek
// (GLM is a second cloud provider). build.sh points LiveOverlay.swift's `overlay.unavailable` lookup
// here; the text must equal RUST_ONLY_STRINGS `overlay2.unavailable` in ember-core/src/localization.rs.
import Core

func ember2OverlayUnavailable() -> String {
    AppLanguage.current == .ru
        ? "ИИ недоступен — проверьте ключ облака, сеть или локальную модель. Пробую снова…"
        : "AI unavailable — check the cloud key, connection or local model. Retrying…"
}
