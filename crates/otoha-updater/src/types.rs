//! 复用 `otoha-protocol` 的统一更新目录、遥测、进度与状态快照数据结构。
//!
//! 许可证：GPL-3.0-or-later

pub use otoha_protocol::types::{
    AnnouncementEntry, AppReleaseEntry, AppsCatalog, BinaryAsset, CatalogPayload,
    ConsentSubmission, DEFAULT_UPDATE_POLL_INTERVAL_SECS, HeartbeatPayload, LexiconReleaseEntry,
    LexiconsCatalog, MirrorUrl, ModelReleaseEntry, ModelsCatalog, RuleReleaseEntry, RulesCatalog,
    SignedCatalogEnvelope, StagedAppUpdate, UpdateProgressEvent, UpdaterSettingsPatch,
    UpdaterSettingsView, UpdaterStateSnapshot,
};
