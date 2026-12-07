//! Trilingual strings for the Library / Queue / Offline features. Same pattern as
//! `crate::i18n` (static English + Vietnamese tables), kept in its own module so the
//! shared `i18n.rs` table does not grow merge conflicts.

use crate::i18n::Language;

pub struct LibStrings {
    pub nav_history: &'static str,
    pub history_recent: &'static str,
    pub history_offline: &'static str,
    pub history_empty_title: &'static str,
    pub history_empty_sub: &'static str,
    pub clear_history: &'static str,
    pub offline_empty_title: &'static str,
    pub offline_empty_sub: &'static str,
    pub remove_all_downloads: &'static str,
    pub remove_download: &'static str,
    pub remove_from_history: &'static str,
    pub download_offline: &'static str,
    pub download_btn: &'static str,
    pub downloaded_tip: &'static str,
    pub downloading_tip: &'static str,
    pub queued_tip: &'static str,
    pub play_next: &'static str,
    pub add_to_queue: &'static str,
    pub add_to_playlist: &'static str,
    pub remove_from_playlist: &'static str,
    pub move_to_top: &'static str,
    pub move_to_bottom: &'static str,
    pub move_up: &'static str,
    pub move_down: &'static str,
    pub queue_drag_hint: &'static str,
    pub new_playlist: &'static str,
    pub rename: &'static str,
    pub delete: &'static str,
    pub like_playlist: &'static str,
    pub liked_playlist: &'static str,
    pub like_playlist_tip: &'static str,
    pub unlike_playlist_tip: &'static str,
    pub dialog_add_title: &'static str,
    pub dialog_create_title: &'static str,
    pub dialog_rename_title: &'static str,
    pub dialog_delete_title: &'static str,
    pub dialog_delete_body: &'static str,
    pub playlist_name_hint: &'static str,
    pub private_playlist: &'static str,
    pub create_btn: &'static str,
    pub create_and_add_btn: &'static str,
    pub save_btn: &'static str,
    pub cancel_btn: &'static str,
    pub no_own_playlists: &'static str,
    pub toast_signin_playlists: &'static str,
    pub toast_history_cleared: &'static str,
    pub toast_download_removed: &'static str,
    pub toast_already_offline: &'static str,
    pub toast_preview_only: &'static str,
    pub toast_nothing_to_download: &'static str,
    pub offline_storage_title: &'static str,
    pub offline_storage_sub: &'static str,
    pub manage_offline: &'static str,
    pub add_current_to_playlist_tip: &'static str,
    pub download_current_tip: &'static str,
    pub session_mode_hint: &'static str,
}

static ENGLISH: LibStrings = LibStrings {
    nav_history: "History",
    history_recent: "Recently played",
    history_offline: "Offline",
    history_empty_title: "No listening history yet",
    history_empty_sub: "Tracks you play will show up here.",
    clear_history: "Clear history",
    offline_empty_title: "No offline tracks yet",
    offline_empty_sub: "Right-click any track and choose \"Download for offline\".",
    remove_all_downloads: "Remove all",
    remove_download: "Remove download",
    remove_from_history: "Remove from history",
    download_offline: "Download for offline",
    download_btn: "Download",
    downloaded_tip: "Available offline",
    downloading_tip: "Downloading for offline…",
    queued_tip: "Waiting to download",
    play_next: "Play next",
    add_to_queue: "Add to queue",
    add_to_playlist: "Add to playlist…",
    remove_from_playlist: "Remove from this playlist",
    move_to_top: "Move to top",
    move_to_bottom: "Move to bottom",
    move_up: "Move up",
    move_down: "Move down",
    queue_drag_hint: "Drag tracks to reorder · right-click for more actions",
    new_playlist: "New playlist",
    rename: "Rename",
    delete: "Delete",
    like_playlist: "Like",
    liked_playlist: "Liked",
    like_playlist_tip: "Like this playlist",
    unlike_playlist_tip: "Unlike this playlist",
    dialog_add_title: "Add to playlist",
    dialog_create_title: "Create playlist",
    dialog_rename_title: "Rename playlist",
    dialog_delete_title: "Delete playlist?",
    dialog_delete_body: "This permanently deletes the playlist from your SoundCloud account.",
    playlist_name_hint: "Playlist name",
    private_playlist: "Private",
    create_btn: "Create",
    create_and_add_btn: "Create & add",
    save_btn: "Save",
    cancel_btn: "Cancel",
    no_own_playlists: "You have no playlists yet — create one below.",
    toast_signin_playlists: "Sign in to manage playlists",
    toast_history_cleared: "Listening history cleared",
    toast_download_removed: "Removed offline download",
    toast_already_offline: "Already available offline",
    toast_preview_only: "Only a 30-second preview is available for this track",
    toast_nothing_to_download: "Nothing to download",
    offline_storage_title: "Offline downloads",
    offline_storage_sub: "Pinned tracks are stored separately and are never removed by the cache limit.",
    manage_offline: "Manage",
    add_current_to_playlist_tip: "Add this track to a playlist",
    download_current_tip: "Download this track for offline",
    session_mode_hint: "this may be unsupported with one-click sign-in; sign in with an oauth_token for full playlist editing",
};

static VIETNAMESE: LibStrings = LibStrings {
    nav_history: "Lịch sử",
    history_recent: "Nghe gần đây",
    history_offline: "Ngoại tuyến",
    history_empty_title: "Chưa có lịch sử nghe",
    history_empty_sub: "Các bài bạn phát sẽ xuất hiện ở đây.",
    clear_history: "Xóa lịch sử",
    offline_empty_title: "Chưa có bài hát ngoại tuyến",
    offline_empty_sub: "Nhấp chuột phải vào bài hát bất kỳ và chọn \"Tải về nghe ngoại tuyến\".",
    remove_all_downloads: "Xóa tất cả",
    remove_download: "Xóa bản tải về",
    remove_from_history: "Xóa khỏi lịch sử",
    download_offline: "Tải về nghe ngoại tuyến",
    download_btn: "Tải về",
    downloaded_tip: "Có thể nghe ngoại tuyến",
    downloading_tip: "Đang tải để nghe ngoại tuyến…",
    queued_tip: "Đang chờ tải",
    play_next: "Phát tiếp theo",
    add_to_queue: "Thêm vào hàng đợi",
    add_to_playlist: "Thêm vào playlist…",
    remove_from_playlist: "Xóa khỏi playlist này",
    move_to_top: "Chuyển lên đầu",
    move_to_bottom: "Chuyển xuống cuối",
    move_up: "Chuyển lên",
    move_down: "Chuyển xuống",
    queue_drag_hint: "Kéo bài hát để sắp xếp lại · nhấp chuột phải để xem thêm",
    new_playlist: "Playlist mới",
    rename: "Đổi tên",
    delete: "Xóa",
    like_playlist: "Thích",
    liked_playlist: "Đã thích",
    like_playlist_tip: "Thích playlist này",
    unlike_playlist_tip: "Bỏ thích playlist này",
    dialog_add_title: "Thêm vào playlist",
    dialog_create_title: "Tạo playlist",
    dialog_rename_title: "Đổi tên playlist",
    dialog_delete_title: "Xóa playlist?",
    dialog_delete_body: "Thao tác này sẽ xóa vĩnh viễn playlist khỏi tài khoản SoundCloud của bạn.",
    playlist_name_hint: "Tên playlist",
    private_playlist: "Riêng tư",
    create_btn: "Tạo",
    create_and_add_btn: "Tạo & thêm",
    save_btn: "Lưu",
    cancel_btn: "Hủy",
    no_own_playlists: "Bạn chưa có playlist nào — hãy tạo mới bên dưới.",
    toast_signin_playlists: "Hãy đăng nhập để quản lý playlist",
    toast_history_cleared: "Đã xóa lịch sử nghe",
    toast_download_removed: "Đã xóa bản tải về ngoại tuyến",
    toast_already_offline: "Đã có sẵn để nghe ngoại tuyến",
    toast_preview_only: "Bài này chỉ có bản nghe thử 30 giây",
    toast_nothing_to_download: "Không có gì để tải",
    offline_storage_title: "Bản tải về ngoại tuyến",
    offline_storage_sub: "Bài đã ghim được lưu riêng và không bao giờ bị xóa bởi giới hạn bộ nhớ đệm.",
    manage_offline: "Quản lý",
    add_current_to_playlist_tip: "Thêm bài này vào playlist",
    download_current_tip: "Tải bài này để nghe ngoại tuyến",
    session_mode_hint: "có thể không được hỗ trợ khi đăng nhập 1-Click; hãy đăng nhập bằng oauth_token để chỉnh sửa playlist đầy đủ",
};

static CHINESE: LibStrings = LibStrings {
    nav_history: "播放历史",
    history_recent: "最近播放",
    history_offline: "离线歌曲",
    history_empty_title: "暂无播放历史",
    history_empty_sub: "你播放过的歌曲会显示在这里。",
    clear_history: "清空历史记录",
    offline_empty_title: "暂无离线歌曲",
    offline_empty_sub: "右键点击任意歌曲，然后选择“下载以供离线播放”。",
    remove_all_downloads: "全部移除",
    remove_download: "移除下载",
    remove_from_history: "从历史记录中移除",
    download_offline: "下载以供离线播放",
    download_btn: "下载",
    downloaded_tip: "可离线播放",
    downloading_tip: "正在下载以供离线播放……",
    queued_tip: "等待下载",
    play_next: "下一首播放",
    add_to_queue: "加入播放队列",
    add_to_playlist: "添加到播放列表……",
    remove_from_playlist: "从此播放列表中移除",
    move_to_top: "移到顶部",
    move_to_bottom: "移到底部",
    move_up: "上移",
    move_down: "下移",
    queue_drag_hint: "拖动歌曲可调整顺序 · 右键查看更多操作",
    new_playlist: "新建播放列表",
    rename: "重命名",
    delete: "删除",
    like_playlist: "喜欢",
    liked_playlist: "已喜欢",
    like_playlist_tip: "喜欢此播放列表",
    unlike_playlist_tip: "取消喜欢此播放列表",
    dialog_add_title: "添加到播放列表",
    dialog_create_title: "创建播放列表",
    dialog_rename_title: "重命名播放列表",
    dialog_delete_title: "删除播放列表？",
    dialog_delete_body: "此操作会从你的 SoundCloud 账户中永久删除该播放列表。",
    playlist_name_hint: "播放列表名称",
    private_playlist: "私密",
    create_btn: "创建",
    create_and_add_btn: "创建并添加",
    save_btn: "保存",
    cancel_btn: "取消",
    no_own_playlists: "你还没有播放列表，请在下方创建一个。",
    toast_signin_playlists: "登录后即可管理播放列表",
    toast_history_cleared: "已清空播放历史",
    toast_download_removed: "已移除离线下载",
    toast_already_offline: "已可离线播放",
    toast_preview_only: "这首歌曲仅提供 30 秒试听",
    toast_nothing_to_download: "没有可下载的内容",
    offline_storage_title: "离线下载",
    offline_storage_sub: "已固定的离线歌曲单独存储，不会受到缓存容量限制的影响。",
    manage_offline: "管理",
    add_current_to_playlist_tip: "将当前歌曲添加到播放列表",
    download_current_tip: "下载当前歌曲以供离线播放",
    session_mode_hint: "一键登录模式可能不支持此操作；请使用 oauth_token 登录以获得完整的播放列表编辑功能",
};

pub const fn lib_tr(lang: Language) -> &'static LibStrings {
    match lang {
        Language::English => &ENGLISH,
        Language::Vietnamese => &VIETNAMESE,
        Language::Chinese => &CHINESE,
    }
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

pub fn offline_stats_label(lang: Language, count: usize, bytes: u64) -> String {
    let size = mb(bytes);
    match lang {
        Language::English => format!("{count} tracks · {size:.1} MB"),
        Language::Vietnamese => format!("{count} bài · {size:.1} MB"),
        Language::Chinese => format!("{count} 首歌曲 · {size:.1} MB"),
    }
}

pub fn downloading_status(lang: Language, waiting: usize) -> String {
    match lang {
        Language::English => format!("Downloading… {waiting} waiting"),
        Language::Vietnamese => format!("Đang tải… còn {waiting} bài chờ"),
        Language::Chinese => format!("正在下载……还有 {waiting} 首歌曲等待处理"),
    }
}

pub fn play_next_toast(lang: Language, title: &str) -> String {
    match lang {
        Language::English => format!("Playing next: {title}"),
        Language::Vietnamese => format!("Phát tiếp theo: {title}"),
        Language::Chinese => format!("下一首播放：{title}"),
    }
}

pub fn enqueued_many_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("Added {count} tracks to queue"),
        Language::Vietnamese => format!("Đã thêm {count} bài vào hàng đợi"),
        Language::Chinese => format!("已将 {count} 首歌曲加入播放队列"),
    }
}

pub fn pin_queued_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("Downloading {count} tracks for offline…"),
        Language::Vietnamese => format!("Đang tải {count} bài để nghe ngoại tuyến…"),
        Language::Chinese => format!("正在下载 {count} 首歌曲以供离线播放……"),
    }
}

pub fn pin_done_toast(lang: Language, ok: usize, failed: usize) -> String {
    match (lang, failed) {
        (Language::English, 0) => format!("{ok} tracks available offline"),
        (Language::English, f) => format!("{ok} tracks available offline · {f} failed"),
        (Language::Vietnamese, 0) => format!("{ok} bài đã sẵn sàng ngoại tuyến"),
        (Language::Vietnamese, f) => format!("{ok} bài đã sẵn sàng ngoại tuyến · {f} lỗi"),
        (Language::Chinese, 0) => format!("{ok} 首歌曲已可离线播放"),
        (Language::Chinese, f) => format!("{ok} 首歌曲已可离线播放 · {f} 首失败"),
    }
}

pub fn pin_failed_toast(lang: Language, title: &str, err: &str) -> String {
    match lang {
        Language::English => format!("Offline download failed for '{title}': {err}"),
        Language::Vietnamese => format!("Tải ngoại tuyến '{title}' thất bại: {err}"),
        Language::Chinese => format!("“{title}”离线下载失败：{err}"),
    }
}

pub fn removed_downloads_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("Removed {count} offline downloads"),
        Language::Vietnamese => format!("Đã xóa {count} bản tải về ngoại tuyến"),
        Language::Chinese => format!("已移除 {count} 个离线下载项目"),
    }
}

pub fn playlist_created_toast(lang: Language, title: &str, added: usize) -> String {
    match (lang, added) {
        (Language::English, 0) => format!("Created playlist '{title}'"),
        (Language::English, n) => format!("Created playlist '{title}' with {n} tracks"),
        (Language::Vietnamese, 0) => format!("Đã tạo playlist '{title}'"),
        (Language::Vietnamese, n) => format!("Đã tạo playlist '{title}' với {n} bài"),
        (Language::Chinese, 0) => format!("已创建播放列表“{title}”"),
        (Language::Chinese, n) => format!("已创建播放列表“{title}”，包含 {n} 首歌曲"),
    }
}

pub fn playlist_renamed_toast(lang: Language, title: &str) -> String {
    match lang {
        Language::English => format!("Renamed playlist to '{title}'"),
        Language::Vietnamese => format!("Đã đổi tên playlist thành '{title}'"),
        Language::Chinese => format!("播放列表已重命名为“{title}”"),
    }
}

pub fn playlist_deleted_toast(lang: Language, title: &str) -> String {
    match lang {
        Language::English => format!("Deleted playlist '{title}'"),
        Language::Vietnamese => format!("Đã xóa playlist '{title}'"),
        Language::Chinese => format!("已删除播放列表“{title}”"),
    }
}

pub fn added_to_playlist_toast(lang: Language, playlist: &str, count: usize) -> String {
    match lang {
        Language::English => format!("Added {count} tracks to '{playlist}'"),
        Language::Vietnamese => format!("Đã thêm {count} bài vào '{playlist}'"),
        Language::Chinese => format!("已向“{playlist}”添加 {count} 首歌曲"),
    }
}

pub fn removed_from_playlist_toast(lang: Language, playlist: &str) -> String {
    match lang {
        Language::English => format!("Removed track from '{playlist}'"),
        Language::Vietnamese => format!("Đã xóa bài khỏi '{playlist}'"),
        Language::Chinese => format!("已从“{playlist}”中移除歌曲"),
    }
}

pub fn playlist_liked_toast(lang: Language, title: &str, liked: bool) -> String {
    match (lang, liked) {
        (Language::English, true) => format!("Liked playlist '{title}'"),
        (Language::English, false) => format!("Unliked playlist '{title}'"),
        (Language::Vietnamese, true) => format!("Đã thích playlist '{title}'"),
        (Language::Vietnamese, false) => format!("Đã bỏ thích playlist '{title}'"),
        (Language::Chinese, true) => format!("已喜欢播放列表“{title}”"),
        (Language::Chinese, false) => format!("已取消喜欢播放列表“{title}”"),
    }
}

pub fn playlist_op_failed_toast(lang: Language, err: &str, session_mode: bool) -> String {
    let base = match lang {
        Language::English => format!("Playlist update failed: {err}"),
        Language::Vietnamese => format!("Cập nhật playlist thất bại: {err}"),
        Language::Chinese => format!("更新播放列表失败：{err}"),
    };
    if session_mode {
        format!("{base} — {}", lib_tr(lang).session_mode_hint)
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_vietnamese_and_chinese_tables_differ_and_helpers_format() {
        let en = lib_tr(Language::English);
        let vi = lib_tr(Language::Vietnamese);
        let zh = lib_tr(Language::Chinese);
        assert_ne!(en.nav_history, vi.nav_history);
        assert_ne!(en.play_next, vi.play_next);
        assert_ne!(en.move_up, vi.move_up);
        assert_ne!(en.move_down, vi.move_down);
        assert_ne!(en.download_offline, vi.download_offline);
        assert_ne!(en.nav_history, zh.nav_history);
        assert_ne!(en.download_offline, zh.download_offline);
        assert_eq!(offline_stats_label(Language::English, 2, 3 * 1024 * 1024), "2 tracks · 3.0 MB");
        assert_eq!(offline_stats_label(Language::Chinese, 2, 3 * 1024 * 1024), "2 首歌曲 · 3.0 MB");
        assert!(pin_done_toast(Language::Vietnamese, 3, 1).contains("1 lỗi"));
        assert!(pin_done_toast(Language::Chinese, 3, 1).contains("1 首失败"));
        assert!(playlist_op_failed_toast(Language::English, "HTTP 404", true).contains("oauth_token"));
        assert!(!playlist_op_failed_toast(Language::English, "HTTP 404", false).contains("oauth_token"));
    }
}
